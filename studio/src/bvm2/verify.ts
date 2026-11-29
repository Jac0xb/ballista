/**
 * Full static `BVM2` verifier & `CapabilityManifest` builder.
 *
 * A faithful port of `common/src/template/verify.rs` + `common/src/kernel.rs`:
 * header limits, account/input validation, pure-`match` canonical instruction checks, typed
 * register banks with `IF/ELSE/ENDIF` joins (depth ≤ 4), non-nested `FOREACH`/`REPEAT` with
 * `carry_limit_*` partitioning and the bounded (≤ 3 pass) clock-taint fixpoint, complete
 * 5-table `verify_references`, exact static worst-case VM CU (§6.6 / §13.2) and the 48-byte
 * manifest (§3.3 / §3.4 / §13.5).
 *
 * In addition to the manifest, the verifier records PC-addressed security findings (clock-tainted
 * branches, unscanned group forwards, unpinned reads, …) consumed by the natural-language explainer.
 */

import {
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_EXECUTABLE,
  ACCOUNT_FLAGS_MASK,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABILITY_MASK,
  ACCOUNT_WRITABLE,
  ALU128_ABS_I128,
  ALU128_ADD_I128,
  ALU128_BIT_AND_U128,
  ALU128_BIT_XOR_U128,
  ALU128_CAST_U64_TO_U128,
  ALU128_MAX_I128,
  ALU128_MAX_U128,
  ALU128_SHL_U128,
  ALU128_SHR_U128,
  ALU64_ABS_I64,
  ALU64_ADD_I64,
  ALU64_BIT_XOR_U64,
  ALU64_BOOL_AND,
  ALU64_BOOL_NOT,
  ALU64_BOOL_OR,
  ALU64_CAST_I64_TO_U64,
  ALU64_CAST_U64_TO_I64,
  ALU64_MAX_I64,
  ALU64_NEG_I64,
  ALU_FLAG_IMM_RHS,
  ALU_SUB_MASK,
  BANK_BYTES,
  BANK_PK,
  BANK_W128,
  BANK_W64,
  type Bank,
  CALLEE_SET_HASH_DOMAIN,
  CAP_ALL_PROGRAMS_PINNED,
  CAP_ALL_READS_DISCRIMINATED,
  CAP_ALL_READS_PINNED,
  CAP_DELEGATES_SIGNER_TO_CPI,
  CAP_FORWARDS_UNSCANNED_GROUP,
  CAP_HAS_BATCH,
  CAP_HAS_GROUPS,
  CAP_IMMUTABLE,
  CAP_NO_CLOCK,
  CAP_NO_CLOCK_BRANCH,
  CAP_NO_DYNAMIC_WRITABLE,
  CAP_NO_SELF_REENTRY,
  CAP_NO_SIGNER_DELEGATION,
  CAP_NO_UNSCANNED_GROUPS,
  CAP_STRICT_READONLY_COMPLETE,
  CAP_USES_CLOCK,
  CAP_USES_DUTCH_BOUNTY,
  CAP_USES_EMIT,
  CAP_USES_GRANT_STATE,
  CAP_USES_INTROSPECTION,
  CAP_USES_RETURN_DATA,
  CAP_USES_VAULT_SIGNING,
  CAP_VAULT_ELIGIBLE,
  CAP_VAULT_ELIGIBLE_REQUIREMENTS,
  CAP_VAULT_FEATURE_MASK,
  CAP_ZERO_CPI,
  CLOCK_EPOCH,
  CLOCK_SLOT,
  CLOCK_UNIX_TIMESTAMP,
  CMP_CC_MASK,
  CMP_FLAG_BOOL,
  CMP_FLAG_IMM_RHS,
  CMP_FLAG_SIGNED,
  CMP_GTE,
  CMP_NE,
  CONST_BOOL,
  CONST_BYTES,
  CONST_I128,
  CONST_I64,
  CONST_PUBKEY,
  CONST_U128,
  CONST_U64,
  CPI_ACCOUNT_FLAGS_MASK,
  DATA_LITERAL,
  DATA_REG_BYTES,
  DELTA_I64_TO_I128,
  DELTA_U128_TO_I128,
  DELTA_U64_TO_I128,
  DELTA_U64_TO_I64,
  dataSegmentRegSpec,
  DUTCH_FLAG_EXPLICIT_READY_SLOT,
  DUTCH_FLAGS_MASK,
  EQ_FIXED_FLAG_BYTES,
  GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
  GUARD_FLAGS_MASK,
  INPUT_BYTES,
  INSTRUCTIONS_SYSVAR_ID,
  inputTypeRegType,
  ITERATION_ACCOUNT_BIT,
  IX_META_ACCT_COUNT,
  IX_META_ACCT_FLAGS,
  IX_META_ACCT_KEY,
  IX_META_COUNT,
  IX_META_CURRENT_IDX,
  IX_META_DATA_LEN,
  IX_META_PROGRAM,
  MAX_ACCOUNT_GROUPS,
  MAX_BATCH_STRIDE,
  MAX_BOUND_PARAMS_BYTES,
  MAX_CODE_WORDS,
  MAX_CONSTS_U64,
  MAX_CPI_ACCOUNTS,
  MAX_CPI_DATA_LEN,
  MAX_CPI_DESCRIPTORS,
  MAX_DISC_LEN,
  MAX_EXPANDED_CPIS,
  MAX_GRANT_STATE_LEN,
  MAX_IF_DEPTH,
  MAX_INPUT_BYTES,
  MAX_INPUT_VALUES,
  MAX_INPUTS,
  MAX_LOOPS,
  MAX_OUTPUT_SEGMENTS,
  MAX_PDA_SEED_LEN,
  MAX_PDA_SEEDS,
  MAX_PUBKEYS,
  MAX_REGS_BYTES,
  MAX_REGS_PK,
  MAX_REGS_W128,
  MAX_REGS_W64,
  MAX_RETURN_DATA_LEN,
  MAX_ROW_INPUTS,
  MAX_RUNTIME_ACCOUNTS,
  MAX_SHA256_SEGMENTS,
  MAX_VM_INSTRUCTIONS,
  MAX_WORST_CASE_VM_CU,
  MERKLE_FLAGS_MASK,
  META_DATA_LEN,
  META_GRANT_CALLER,
  META_GRANT_DELEGATE,
  META_GRANT_EXPIRY_TS,
  META_GRANT_MAX_RUNS,
  META_GRANT_OWNER,
  META_GRANT_READY_SLOT,
  META_GRANT_RUNS_USED,
  META_GROUP_LEN,
  META_IS_EMPTY,
  META_IS_WRITABLE,
  META_KEY,
  META_LAMPORTS,
  META_LOOP_INDEX,
  META_OWNER,
  MIN_EMIT_TAG_LEN,
  MUL_DIV_FLAG_IS_U128,
  MUL_DIV_FLAGS_MASK,
  NO_INDEX,
  OP_ACCOUNT_META,
  OP_ALU_128,
  OP_ALU_64,
  OP_BREAK_IF,
  OP_BYTES_LEN,
  OP_CAPTURE_RETURN_DATA,
  OP_CLOCK,
  OP_CMP_128,
  OP_CMP_64,
  OP_CONST,
  OP_CREATE_PDA,
  OP_DERIVE_PDA,
  OP_DUTCH_BOUNTY,
  OP_ELSE,
  OP_EMIT,
  OP_ENDIF,
  OP_EQ_FIXED,
  OP_FOREACH,
  OP_GUARD_SIGNER_GROUP,
  OP_IF,
  OP_INVOKE,
  OP_INVOKE_VAULT_SIGNED,
  OP_IX_META,
  OP_IX_READ,
  OP_LOAD_INPUT,
  OP_MOVE,
  OP_MUL_DIV,
  OP_POW10,
  OP_READ_ACCOUNT,
  OP_READ_BOUND_PARAM,
  OP_READ_BYTES,
  OP_READ_GRANT_STATE,
  OP_REPEAT,
  OP_REQUIRE,
  OP_REVALIDATE_ACCOUNT,
  OP_SELECT,
  OP_SET_RETURN_DATA,
  OP_SHA256,
  OP_SIGNED_DELTA,
  OP_SLICE_BYTES,
  OP_VERIFY_MERKLE,
  OP_WRITE_GRANT_STATE,
  POW10_FLAG_U64,
  READ_BYTES,
  READ_FLAG_DYN_LEN,
  READ_FLAG_DYN_OFFSET,
  READ_KIND_MASK,
  readScalarSpec,
  type RegType,
  regTypeBank,
  RUN_EVENT_TAG_FAMILY,
  SLICE_FLAG_DYN_LEN,
  SLICE_FLAG_DYN_OFFSET,
  SLICE_FLAGS_MASK,
  TEMPLATE_FLAG_IMMUTABLE,
  TEMPLATE_FLAGS_MASK,
  BALLISTA_PROGRAM_ID,
} from './constants.js';
import { bytesEqual, compareBytes, decodeAddress, sha256v, utf8Encode } from './crypto.js';
import {
  type AccountConstraint,
  Bvm2Error,
  type CapabilityManifest,
  type DataSegment,
  type InputDescriptor,
  instructionWordLen,
  type ParsedProgram,
  parseProgram,
  unpackB4,
  unpackR3,
} from './wire.js';

// --- kernel.rs ports ------------------------------------------------------------------------------

/** `kernel::authorize_cpi_account_flags_static_ex`. */
export function authorizeCpiAccountFlagsStaticEx(constraintFlags: number, recordFlags: number, allowVaultSigner: boolean): boolean {
  if ((recordFlags & ~CPI_ACCOUNT_FLAGS_MASK) !== 0) return false;
  const hasS = (recordFlags & ACCOUNT_SIGNER) !== 0;
  const hasVs = (recordFlags & ACCOUNT_VAULT_SIGNER) !== 0;
  if (hasS && hasVs) return false;
  const hasW = (recordFlags & ACCOUNT_WRITABLE) !== 0;
  const hasDw = (recordFlags & ACCOUNT_DYNAMIC_WRITABLE) !== 0;
  if (hasW && hasDw) return false;
  if (hasS && (constraintFlags & ACCOUNT_SIGNER) === 0) return false;
  if (hasVs && (!allowVaultSigner || (constraintFlags & ACCOUNT_VAULT_SIGNER) === 0)) return false;
  if (hasW && (constraintFlags & ACCOUNT_WRITABLE) === 0) return false;
  if (hasDw && (constraintFlags & ACCOUNT_DYNAMIC_WRITABLE) === 0) return false;
  return true;
}

/** `kernel::authorize_cpi_account_flags_static`. */
export function authorizeCpiAccountFlagsStatic(constraintFlags: number, recordFlags: number): boolean {
  return authorizeCpiAccountFlagsStaticEx(constraintFlags, recordFlags, false);
}

/** `kernel::is_vault_eligible`. */
export function isVaultEligible(capFlags: number): boolean {
  const req = CAP_VAULT_ELIGIBLE | CAP_VAULT_ELIGIBLE_REQUIREMENTS;
  return ((capFlags & req) >>> 0) === (req >>> 0);
}

/** `kernel::check_strict_vault_gate` — returns missing capability bitmask (0 if eligible). */
export function checkStrictVaultGate(capFlags: number): number {
  return (CAP_VAULT_ELIGIBLE_REQUIREMENTS & ~capFlags) & 0xffff;
}

/** `kernel::verify_instruction_canonical` — returns word length or throws `Bvm2Error`. */
export function verifyInstructionCanonical(w0: number, w1: number, pc: number): number {
  const wordLen = instructionWordLen(w0);
  if (wordLen === undefined) throw new Bvm2Error('InvalidInstruction', pc);
  const [op, f1, f2, f3] = unpackB4(w0);
  const { b: bR3, sub: subR3 } = unpackR3(w0);
  const [w10, w11, w12, w13] = unpackB4(w1);
  const bad = () => new Bvm2Error('InvalidInstruction', pc);
  const badFlags = () => new Bvm2Error('InvalidFlags', pc);
  switch (op) {
    case OP_LOAD_INPUT:
      if (f3 !== 0) throw bad();
      break;
    case OP_CONST:
      if (f1 === CONST_BOOL) {
        if (f3 > 1) throw bad();
      } else if (f1 === CONST_U64 || f1 === CONST_I64 || f1 === CONST_PUBKEY) {
        // any arg
      } else if (f1 === CONST_U128 || f1 === CONST_I128 || f1 === CONST_BYTES) {
        if (f3 !== 0) throw bad();
      } else throw bad();
      break;
    case OP_MOVE:
      if (f1 > BANK_BYTES) throw bad();
      break;
    case OP_ALU_64: {
      const imm = (subR3 & ALU_FLAG_IMM_RHS) !== 0;
      const aluOp = subR3 & ALU_SUB_MASK;
      if (aluOp > ALU64_ABS_I64) throw bad();
      const isUnary = aluOp >= ALU64_BOOL_NOT;
      const isBoolBin = aluOp === ALU64_BOOL_AND || aluOp === ALU64_BOOL_OR;
      if ((isUnary || isBoolBin) && imm) throw bad();
      if ((isUnary || imm) && bR3 !== 0) throw bad();
      break;
    }
    case OP_ALU_128: {
      const imm = (subR3 & ALU_FLAG_IMM_RHS) !== 0;
      const aluOp = subR3 & ALU_SUB_MASK;
      if (aluOp > ALU128_ABS_I128) throw bad();
      const isUnary = aluOp >= ALU128_CAST_U64_TO_U128;
      if (isUnary && imm) throw bad();
      if ((isUnary || imm) && bR3 !== 0) throw bad();
      break;
    }
    case OP_MUL_DIV:
      if ((f1 & ~MUL_DIV_FLAGS_MASK) !== 0) throw badFlags();
      if (w12 !== 0 || w13 !== 0) throw bad();
      break;
    case OP_POW10:
      if (f1 > POW10_FLAG_U64) throw badFlags();
      break;
    case OP_SIGNED_DELTA:
      if (subR3 > DELTA_U128_TO_I128) throw bad();
      break;
    case OP_CMP_64: {
      const cc = subR3 & CMP_CC_MASK;
      const signed = (subR3 & CMP_FLAG_SIGNED) !== 0;
      const isBool = (subR3 & CMP_FLAG_BOOL) !== 0;
      const imm = (subR3 & CMP_FLAG_IMM_RHS) !== 0;
      if (cc > CMP_GTE) throw bad();
      if (isBool && (cc > CMP_NE || signed || imm)) throw bad();
      if (imm && bR3 !== 0) throw bad();
      break;
    }
    case OP_CMP_128: {
      const cc = subR3 & CMP_CC_MASK;
      const isBool = (subR3 & CMP_FLAG_BOOL) !== 0;
      const imm = (subR3 & CMP_FLAG_IMM_RHS) !== 0;
      if (cc > CMP_GTE || isBool) throw bad();
      if (imm && bR3 !== 0) throw bad();
      break;
    }
    case OP_EQ_FIXED:
      if (subR3 > 3) throw bad();
      break;
    case OP_SELECT:
      if (f1 > BANK_BYTES || w12 !== 0 || w13 !== 0) throw bad();
      break;
    case OP_REQUIRE:
      if (f2 !== 0 || f3 !== 0) throw bad();
      break;
    case OP_IF: {
      const skip = f2 | (f3 << 8);
      if (skip < 3) throw new Bvm2Error('InvalidBranch', pc);
      break;
    }
    case OP_ELSE: {
      if (f1 !== 0) throw bad();
      const skip = f2 | (f3 << 8);
      if (skip < 3) throw new Bvm2Error('InvalidBranch', pc);
      break;
    }
    case OP_ENDIF:
      if (f1 !== 0 || f2 !== 0 || f3 !== 0) throw bad();
      break;
    case OP_FOREACH: {
      if (f1 !== 0) throw bad();
      if ((f2 | (f3 << 8)) === 0) throw new Bvm2Error('InvalidBatch');
      break;
    }
    case OP_REPEAT: {
      if (f3 !== 0 || w12 !== 0 || w13 !== 0) throw bad();
      const body = w10 | (w11 << 8);
      if (f2 === 0 || body === 0) throw new Bvm2Error('InvalidLoop', pc);
      break;
    }
    case OP_BREAK_IF:
      if (f2 !== 0 || f3 !== 0) throw bad();
      break;
    case OP_ACCOUNT_META:
      if (f1 > META_GRANT_MAX_RUNS) throw bad();
      if ((f1 === META_LOOP_INDEX || f1 >= META_GRANT_OWNER) && f3 !== 0) throw bad();
      break;
    case OP_READ_ACCOUNT: {
      if ((f1 & 0x30) !== 0) throw badFlags();
      const kind = f1 & READ_KIND_MASK;
      if (kind > READ_BYTES) throw bad();
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      if (kind !== READ_BYTES && dynLen) throw badFlags();
      if (dynOff && w11 !== 0) throw bad();
      if (kind !== READ_BYTES) {
        if (w12 !== 0 || w13 !== 0) throw bad();
      } else if (dynLen && w13 !== 0) throw bad();
      break;
    }
    case OP_REVALIDATE_ACCOUNT:
      if (f2 !== 0 || f3 !== 0) throw bad();
      break;
    case OP_READ_BYTES: {
      if ((f1 & 0x70) !== 0) throw badFlags();
      const kind = f1 & READ_KIND_MASK;
      if (kind >= READ_BYTES) throw bad();
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      if ((dynOff && w11 !== 0) || w12 !== 0 || w13 !== 0) throw bad();
      break;
    }
    case OP_SLICE_BYTES: {
      if ((f1 & ~SLICE_FLAGS_MASK) !== 0) throw badFlags();
      const dynOff = (f1 & SLICE_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & SLICE_FLAG_DYN_LEN) !== 0;
      if ((dynOff && w11 !== 0) || (dynLen && w13 !== 0)) throw bad();
      break;
    }
    case OP_BYTES_LEN:
    case OP_CAPTURE_RETURN_DATA:
      if (f3 !== 0) throw bad();
      break;
    case OP_SHA256:
      if (f3 !== 0 || w12 !== 0 || w13 !== 0) throw bad();
      break;
    case OP_VERIFY_MERKLE:
      if ((f1 & ~MERKLE_FLAGS_MASK) !== 0) throw badFlags();
      if (w12 !== 0 || w13 !== 0) throw bad();
      break;
    case OP_DERIVE_PDA:
      if (f1 !== 0 || w13 !== 0) throw bad();
      break;
    case OP_CREATE_PDA:
      if (f1 !== 0) throw bad();
      break;
    case OP_CLOCK:
      if (f1 > CLOCK_EPOCH || f3 !== 0) throw bad();
      break;
    case OP_IX_META:
      if (w12 !== 0 || w13 !== 0) throw bad();
      if (f1 === IX_META_COUNT || f1 === IX_META_CURRENT_IDX) {
        if (w10 !== 0 || w11 !== 0) throw bad();
      } else if (f1 === IX_META_PROGRAM || f1 === IX_META_ACCT_COUNT || f1 === IX_META_DATA_LEN) {
        if (w11 !== 0) throw bad();
      } else if (f1 === IX_META_ACCT_KEY || f1 === IX_META_ACCT_FLAGS) {
        // both registers used
      } else throw bad();
      break;
    case OP_IX_READ: {
      if ((f1 & 0xb0) !== 0) throw badFlags();
      const kind = f1 & READ_KIND_MASK;
      if (kind > READ_BYTES) throw bad();
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      if (kind !== READ_BYTES) {
        if (dynLen) throw badFlags();
        if (w12 !== 0 || w13 !== 0) throw bad();
      } else if (dynLen && w13 !== 0) throw bad();
      break;
    }
    case OP_INVOKE:
    case OP_INVOKE_VAULT_SIGNED:
      if (f3 !== 0) throw bad();
      break;
    case OP_GUARD_SIGNER_GROUP:
      if ((f1 & ~GUARD_FLAGS_MASK) !== 0) throw badFlags();
      break;
    case OP_EMIT:
    case OP_SET_RETURN_DATA:
      if (f1 !== 0 || f3 !== 0 || w12 !== 0 || w13 !== 0) throw bad();
      break;
    case OP_READ_BOUND_PARAM: {
      if (f3 !== 0) throw bad();
      if ((f1 & 0x30) !== 0) throw badFlags();
      const kind = f1 & READ_KIND_MASK;
      if (kind > READ_BYTES) throw bad();
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      if (kind !== READ_BYTES && dynLen) throw badFlags();
      if (dynOff && w11 !== 0) throw bad();
      if (kind !== READ_BYTES) {
        if (w12 !== 0 || w13 !== 0) throw bad();
      } else if (dynLen && w13 !== 0) throw bad();
      break;
    }
    case OP_READ_GRANT_STATE:
    case OP_WRITE_GRANT_STATE:
      if (f1 >= READ_BYTES || f3 !== 0 || w12 !== 0 || w13 !== 0) throw bad();
      break;
    case OP_DUTCH_BOUNTY:
      if ((f1 & ~DUTCH_FLAGS_MASK) !== 0) throw badFlags();
      if (w13 !== 0) throw bad();
      if ((f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) === 0 && w12 !== 0) throw bad();
      break;
    default:
      throw bad();
  }
  return wordLen;
}

/** `kernel::static_base_cu`. */
export function staticBaseCu(fixedAccounts: number, batchStride: number, batchMaxIterations: number): number {
  return 600 + 40 * (fixedAccounts + batchStride * batchMaxIterations);
}

/** `kernel::static_instruction_cu` (§6.6). */
export function staticInstructionCu(w0: number, extraLen: number): number {
  const [op, f1] = unpackB4(w0);
  const { sub } = unpackR3(w0);
  switch (op) {
    case OP_LOAD_INPUT:
    case OP_CONST:
    case OP_MOVE:
    case OP_ENDIF:
    case OP_BYTES_LEN:
    case OP_REQUIRE:
    case OP_IF:
    case OP_ELSE:
    case OP_BREAK_IF:
    case OP_SELECT:
      return 30;
    case OP_ALU_64:
    case OP_CMP_64:
    case OP_SIGNED_DELTA:
      return 40;
    case OP_EQ_FIXED:
      return (sub & EQ_FIXED_FLAG_BYTES) !== 0 ? 40 + Math.floor(extraLen / 4) : 40;
    case OP_POW10:
      return f1 === POW10_FLAG_U64 ? 40 : 120;
    case OP_ALU_128:
    case OP_CMP_128:
      return 120;
    case OP_MUL_DIV:
      return (f1 & MUL_DIV_FLAG_IS_U128) !== 0 ? 800 : 180;
    case OP_ACCOUNT_META:
    case OP_CLOCK:
    case OP_REVALIDATE_ACCOUNT:
      return 80;
    case OP_READ_ACCOUNT:
      return (f1 & READ_KIND_MASK) === READ_BYTES ? 120 : 90;
    case OP_READ_BYTES:
    case OP_SLICE_BYTES:
      return 60;
    case OP_CAPTURE_RETURN_DATA:
      return 250;
    case OP_IX_META:
    case OP_IX_READ:
      return 150;
    case OP_SHA256:
      return 200 + extraLen;
    case OP_VERIFY_MERKLE: {
      const levels = (f1 & MERKLE_FLAGS_MASK) !== 0 ? Math.min(31, Math.floor(extraLen / 33)) : Math.min(32, Math.floor(extraLen / 32));
      return 150 + 280 * levels;
    }
    case OP_CREATE_PDA:
      return 600;
    case OP_DERIVE_PDA:
      return 5_000;
    case OP_INVOKE:
      return 1_500;
    case OP_INVOKE_VAULT_SIGNED:
      return 1_800;
    case OP_READ_BOUND_PARAM:
    case OP_READ_GRANT_STATE:
      return 60;
    case OP_WRITE_GRANT_STATE:
      return 70;
    case OP_DUTCH_BOUNTY:
      return 260;
    case OP_GUARD_SIGNER_GROUP:
      return 5_270;
    case OP_EMIT:
    case OP_SET_RETURN_DATA:
      return 300 + extraLen;
    default:
      return 0;
  }
}

/** `kernel::compute_callee_set_hash` (§3.4). */
export function computeCalleeSetHash(
  program: Pick<ParsedProgram, 'cpis' | 'accounts' | 'pubkeys' | 'header'>,
  hash = true,
): { pinnedCalleeCount: number; calleeSetHash: Uint8Array; callees: Uint8Array[] } {
  if (program.cpis.length === 0) return { pinnedCalleeCount: 0, calleeSetHash: new Uint8Array(32), callees: [] };
  const keys: Uint8Array[] = [];
  for (const cpi of program.cpis) {
    const c = resolveConstraintAny(program, cpi.programAccount);
    if (!c || c.addressIndex === NO_INDEX) return { pinnedCalleeCount: 0, calleeSetHash: new Uint8Array(32).fill(0xff), callees: [] };
    const pk = program.pubkeys[c.addressIndex];
    if (!pk) return { pinnedCalleeCount: 0, calleeSetHash: new Uint8Array(32).fill(0xff), callees: [] };
    keys.push(pk);
  }
  keys.sort(compareBytes);
  const unique: Uint8Array[] = [];
  for (const k of keys) if (unique.length === 0 || !bytesEqual(unique[unique.length - 1]!, k)) unique.push(k);
  const calleeSetHash = hash ? sha256v([utf8Encode(CALLEE_SET_HASH_DOMAIN), ...unique]) : new Uint8Array(32);
  return { pinnedCalleeCount: unique.length, calleeSetHash, callees: unique };
}

function resolveConstraintAny(
  program: Pick<ParsedProgram, 'accounts' | 'header'>,
  ref: number,
): AccountConstraint | undefined {
  const fixed = program.header.fixedAccountCount;
  if ((ref & ITERATION_ACCOUNT_BIT) === 0) return ref < fixed ? program.accounts[ref] : undefined;
  const off = ref & ~ITERATION_ACCOUNT_BIT;
  return off < program.header.batchStride ? program.accounts[fixed + off] : undefined;
}

// --- Verifier environment -------------------------------------------------------------------------

type LoopScope = 'root' | 'rows' | 'count';
const inLoop = (s: LoopScope) => s !== 'root';
const inRowLoop = (s: LoopScope) => s === 'rows';

interface Slot {
  t: RegType;
  len: number;
  taint: boolean;
}

class Env {
  w64: (Slot | undefined)[] = new Array(MAX_REGS_W64).fill(undefined);
  w128: (Slot | undefined)[] = new Array(MAX_REGS_W128).fill(undefined);
  pk: (Slot | undefined)[] = new Array(MAX_REGS_PK).fill(undefined);
  bytes: (Slot | undefined)[] = new Array(MAX_REGS_BYTES).fill(undefined);
  guarded = new Set<string>();
  /** `(group, signer)` pairs guarded only with `GUARD_FLAG_ALLOW_SIGNER_WRITABLE` (not a full scan). */
  guardedLoose = new Set<string>();
  hasInvoked = false;
  hasSetReturnData = false;
  grantStateClockTainted = false;

  clone(): Env {
    const e = new Env();
    e.w64 = this.w64.map((s) => (s ? { ...s } : undefined));
    e.w128 = this.w128.map((s) => (s ? { ...s } : undefined));
    e.pk = this.pk.map((s) => (s ? { ...s } : undefined));
    e.bytes = this.bytes.map((s) => (s ? { ...s } : undefined));
    e.guarded = new Set(this.guarded);
    e.guardedLoose = new Set(this.guardedLoose);
    e.hasInvoked = this.hasInvoked;
    e.hasSetReturnData = this.hasSetReturnData;
    e.grantStateClockTainted = this.grantStateClockTainted;
    return e;
  }

  bankArr(bank: number): (Slot | undefined)[] | undefined {
    if (bank === BANK_W64) return this.w64;
    if (bank === BANK_W128) return this.w128;
    if (bank === BANK_PK) return this.pk;
    if (bank === BANK_BYTES) return this.bytes;
    return undefined;
  }

  get(bank: number, reg: number): Slot | undefined {
    return this.bankArr(bank)?.[reg];
  }

  set(reg: number, slot: Slot): void {
    this.bankArr(regTypeBank(slot.t))![reg] = { ...slot };
  }

  clearScratch(c: CarryLimits): void {
    for (let r = c.w64; r < MAX_REGS_W64; r += 1) this.w64[r] = undefined;
    for (let r = c.w128; r < MAX_REGS_W128; r += 1) this.w128[r] = undefined;
    for (let r = c.pk; r < MAX_REGS_PK; r += 1) this.pk[r] = undefined;
    for (let r = c.bytes; r < MAX_REGS_BYTES; r += 1) this.bytes[r] = undefined;
  }

  carriedTaint(c: CarryLimits): Set<string> {
    const m = new Set<string>();
    const scan = (arr: (Slot | undefined)[], bank: number, limit: number) => {
      for (let r = 0; r < limit; r += 1) if (arr[r]?.taint) m.add(`${bank}:${r}`);
    };
    scan(this.w64, BANK_W64, c.w64);
    scan(this.w128, BANK_W128, c.w128);
    scan(this.pk, BANK_PK, c.pk);
    scan(this.bytes, BANK_BYTES, c.bytes);
    return m;
  }

  applyCarriedTaint(c: CarryLimits, masks: Set<string>): void {
    const apply = (arr: (Slot | undefined)[], bank: number, limit: number) => {
      for (let r = 0; r < limit; r += 1) if (arr[r] && masks.has(`${bank}:${r}`)) arr[r]!.taint = true;
    };
    apply(this.w64, BANK_W64, c.w64);
    apply(this.w128, BANK_W128, c.w128);
    apply(this.pk, BANK_PK, c.pk);
    apply(this.bytes, BANK_BYTES, c.bytes);
  }

  /** Joins this branch exit with the sibling branch exit at `OP_ENDIF`. */
  join(other: Env): void {
    const joinArr = (a: (Slot | undefined)[], b: (Slot | undefined)[]) => {
      for (let r = 0; r < a.length; r += 1) {
        const x = a[r];
        const y = b[r];
        if (x && y && x.t === y.t) a[r] = { t: x.t, len: Math.max(x.len, y.len), taint: x.taint || y.taint };
        else a[r] = undefined;
      }
    };
    joinArr(this.w64, other.w64);
    joinArr(this.w128, other.w128);
    joinArr(this.pk, other.pk);
    joinArr(this.bytes, other.bytes);
    const anyA = new Set([...this.guarded, ...this.guardedLoose]);
    const anyB = new Set([...other.guarded, ...other.guardedLoose]);
    this.guarded = new Set([...this.guarded].filter((k) => other.guarded.has(k)));
    this.guardedLoose = new Set([...anyA].filter((k) => anyB.has(k) && !this.guarded.has(k)));
    this.hasInvoked = this.hasInvoked && other.hasInvoked;
    this.hasSetReturnData = this.hasSetReturnData || other.hasSetReturnData;
    this.grantStateClockTainted = this.grantStateClockTainted || other.grantStateClockTainted;
  }
}

interface CarryLimits {
  w64: number;
  w128: number;
  pk: number;
  bytes: number;
}

interface LoopContext {
  preLoopEnv: Env;
  writtenCarried: Set<string>;
  taintedCarried: Set<string>;
}

interface IfFrame {
  ifPc: number;
  targetPc: number;
  inElse: boolean;
  savedEnv: Env;
  outerCpis: number;
  outerCu: number;
  thenCpis: number;
  thenCu: number;
}

/** PC-addressed facts recorded for the explainer and the canvas red-flag overlay. */
export interface VerifierFindings {
  /** `IF` / `BREAK_IF` / `REPEAT` / guarded `INVOKE` whose condition is clock-tainted. */
  clockTaintedPcs: number[];
  /** `OP_CLOCK` instruction pcs. */
  clockPcs: number[];
  /** `INVOKE` pcs forwarding an account group with a signer slot not dominated by ANY guard. */
  unscannedInvokePcs: number[];
  /**
   * `INVOKE` pcs whose group/signer pair is dominated only by a guard with
   * `GUARD_FLAG_ALLOW_SIGNER_WRITABLE`. On-chain this still clears `CAP_NO_UNSCANNED_GROUPS`
   * (exactly as `verify.rs`), but token accounts / mints controlled by the signer ARE scanned.
   */
  allowSignerWritableInvokePcs: number[];
  /** `INVOKE` pcs whose program account is not address-pinned. */
  unpinnedCpiPcs: number[];
  /** `INVOKE` pcs whose callee is Ballista itself. */
  selfCpiPcs: number[];
  /** `INVOKE` pcs that pass a signer privilege into the CPI. */
  signerDelegationPcs: number[];
  /** `INVOKE` pcs that forward an account group. */
  groupForwardPcs: number[];
  /** `READ_ACCOUNT` pcs whose target is neither address- nor owner-pinned. */
  unpinnedReadPcs: number[];
  /** `READ_ACCOUNT` pcs whose target is neither address-pinned nor discriminated. */
  undiscriminatedReadPcs: number[];
  /** `DERIVE_PDA` / `CREATE_PDA` pcs on unpinned programs. */
  unpinnedPdaPcs: number[];
  /** `GUARD_SIGNER_GROUP` pcs. */
  guardPcs: number[];
  /** All `INVOKE` / `INVOKE_VAULT_SIGNED` pcs in code order. */
  invokePcs: number[];
  /** `INVOKE_VAULT_SIGNED` pcs in code order. */
  vaultInvokePcs: number[];
  /** `READ_BOUND_PARAM` pcs. */
  boundParamPcs: number[];
  /** `READ_GRANT_STATE` / `WRITE_GRANT_STATE` / `META_GRANT_*` pcs. */
  grantStatePcs: number[];
  /** `DUTCH_BOUNTY` pcs. */
  dutchBountyPcs: number[];
  /** Static CU weight per instruction pc (structural ops include their base 30/60). */
  instructionCu: Record<number, number>;
  /** pcs located inside a loop body. */
  loopBodyPcs: number[];
}

export interface VerifyOptions {
  /** Ballista program ID (base58 or bytes) for `CAP_NO_SELF_REENTRY`; defaults to the devnet ID. */
  selfProgramId?: Uint8Array | string;
  /** Template creation flags (`TEMPLATE_FLAG_IMMUTABLE` mirrors into `CAP_IMMUTABLE`). */
  templateFlags?: number;
  /** When `false`, mirrors `RunInline` (`callee_hasher = None` → zero callee hash). Default `true`. */
  hashCallees?: boolean;
}

export interface VerifyErrorInfo {
  name: string;
  code: number;
  context?: number;
  pc?: number;
  message: string;
}

export interface VerifyResult {
  ok: boolean;
  manifest?: CapabilityManifest;
  error?: VerifyErrorInfo;
  parsed?: ParsedProgram;
  findings: VerifierFindings;
  /** Sorted unique pinned callee addresses (32B each). */
  callees: Uint8Array[];
  instructionCount: number;
}

const PC_CONTEXT_ERRORS = new Set([
  'InvalidInstruction', 'InvalidBranch', 'InvalidLoop', 'ReadOutOfBounds', 'InvalidReturnData',
  'InvalidAccountGroup', 'InvalidOutput', 'InvalidIntrospection', 'InvalidFlags',
]);

function emptyFindings(): VerifierFindings {
  return {
    clockTaintedPcs: [],
    clockPcs: [],
    unscannedInvokePcs: [],
    allowSignerWritableInvokePcs: [],
    unpinnedCpiPcs: [],
    selfCpiPcs: [],
    signerDelegationPcs: [],
    groupForwardPcs: [],
    unpinnedReadPcs: [],
    undiscriminatedReadPcs: [],
    unpinnedPdaPcs: [],
    guardPcs: [],
    invokePcs: [],
    vaultInvokePcs: [],
    boundParamPcs: [],
    grantStatePcs: [],
    dutchBountyPcs: [],
    instructionCu: {},
    loopBodyPcs: [],
  };
}

class Tracker {
  totalInstructions = 0;
  totalLoops = 0;
  rowLoops = 0;
  maxCpiDataLen = 0;
  allProgramsPinned = true;
  allReadsPinned = true;
  allReadsDiscriminated = true;
  anyCpiIsSelf = false;
  noClockBranch = true;
  noClock = true;
  noUnscannedGroups = true;
  usesIntrospection = false;
  usesReturnData = false;
  usesVaultSigning = false;
  usesGrantState = false;
  usesDutchBounty = false;
  readonly sets: Record<keyof Omit<VerifierFindings, 'instructionCu'>, Set<number>> = {
    clockTaintedPcs: new Set(),
    clockPcs: new Set(),
    unscannedInvokePcs: new Set(),
    allowSignerWritableInvokePcs: new Set(),
    unpinnedCpiPcs: new Set(),
    selfCpiPcs: new Set(),
    signerDelegationPcs: new Set(),
    groupForwardPcs: new Set(),
    unpinnedReadPcs: new Set(),
    undiscriminatedReadPcs: new Set(),
    unpinnedPdaPcs: new Set(),
    guardPcs: new Set(),
    invokePcs: new Set(),
    vaultInvokePcs: new Set(),
    boundParamPcs: new Set(),
    grantStatePcs: new Set(),
    dutchBountyPcs: new Set(),
    loopBodyPcs: new Set(),
  };
  readonly cu: Record<number, number> = {};
  constructor(public usesEmit: boolean) {}

  findings(): VerifierFindings {
    const f = emptyFindings();
    for (const key of Object.keys(this.sets) as (keyof typeof this.sets)[]) f[key] = [...this.sets[key]].sort((a, b) => a - b);
    f.instructionCu = { ...this.cu };
    return f;
  }
}

class Verifier {
  readonly h: ParsedProgram['header'];
  readonly carry: CarryLimits;
  readonly code: Uint32Array;
  currentPc = -1;

  constructor(
    readonly p: ParsedProgram,
    readonly selfId: Uint8Array,
    readonly tracker: Tracker,
  ) {
    this.h = p.header;
    this.code = p.code;
    this.carry = { w64: this.h.carryLimitW64, w128: this.h.carryLimitW128, pk: this.h.carryLimitPk, bytes: this.h.carryLimitBytes };
  }

  word(pc: number): number | undefined {
    return pc >= 0 && pc < this.code.length ? this.code[pc] : undefined;
  }

  regsForBank(bank: number): number {
    if (bank === BANK_W64) return this.h.regsW64;
    if (bank === BANK_W128) return this.h.regsW128;
    if (bank === BANK_PK) return this.h.regsPk;
    if (bank === BANK_BYTES) return this.h.regsBytes;
    return 0;
  }

  carryForBank(bank: number): number {
    if (bank === BANK_W64) return this.carry.w64;
    if (bank === BANK_W128) return this.carry.w128;
    if (bank === BANK_PK) return this.carry.pk;
    return this.carry.bytes;
  }

  accountConstraint(ref: number, rowLoop: boolean): AccountConstraint | undefined {
    if ((ref & ITERATION_ACCOUNT_BIT) === 0) return ref < this.h.fixedAccountCount ? this.p.accounts[ref] : undefined;
    if (!rowLoop) return undefined;
    const off = ref & ~ITERATION_ACCOUNT_BIT;
    return off < this.h.batchStride ? this.p.accounts[this.h.fixedAccountCount + off] : undefined;
  }

  inputDescriptor(ref: number, rowLoop: boolean): InputDescriptor | undefined {
    if ((ref & ITERATION_ACCOUNT_BIT) === 0) return ref < this.h.fixedInputCount ? this.p.inputs[ref] : undefined;
    if (!rowLoop) return undefined;
    const off = ref & ~ITERATION_ACCOUNT_BIT;
    return off < this.h.rowInputCount ? this.p.inputs[this.h.fixedInputCount + off] : undefined;
  }

  // --- header / accounts / inputs ---

  verifyHeaderLimits(): void {
    const h = this.h;
    if (h.regsW64 > MAX_REGS_W64 || h.regsW128 > MAX_REGS_W128 || h.regsPk > MAX_REGS_PK || h.regsBytes > MAX_REGS_BYTES) {
      throw new Bvm2Error('TooManyRegisters');
    }
    if (h.carryLimitW64 > h.regsW64) throw new Bvm2Error('InvalidCarry', h.carryLimitW64);
    if (h.carryLimitW128 > h.regsW128) throw new Bvm2Error('InvalidCarry', h.carryLimitW128);
    if (h.carryLimitPk > h.regsPk) throw new Bvm2Error('InvalidCarry', h.carryLimitPk);
    if (h.carryLimitBytes > h.regsBytes) throw new Bvm2Error('InvalidCarry', h.carryLimitBytes);
    if (h.constU64Count > MAX_CONSTS_U64) throw new Bvm2Error('InvalidConst', MAX_CONSTS_U64);
    if (h.pubkeyCount > MAX_PUBKEYS) throw new Bvm2Error('InvalidPubkey', MAX_PUBKEYS);
    if (h.cpiCount > MAX_CPI_DESCRIPTORS) throw new Bvm2Error('InvalidCpi', MAX_CPI_DESCRIPTORS);
    if (h.codeWordCount === 0 || h.codeWordCount > MAX_CODE_WORDS) throw new Bvm2Error('TooManyInstructions');
    if (h.batchStride > MAX_BATCH_STRIDE || (h.batchStride === 0) !== (h.batchMaxIterations === 0)) {
      throw new Bvm2Error('InvalidBatch');
    }
    if (h.batchMinIterations > h.batchMaxIterations) throw new Bvm2Error('InvalidMinIterations');
    if (h.fixedAccountCount + h.batchStride * h.batchMaxIterations > MAX_RUNTIME_ACCOUNTS) throw new Bvm2Error('TooManyAccounts');
    if (h.rowInputCount > MAX_ROW_INPUTS || h.fixedInputCount + h.rowInputCount > MAX_INPUTS) throw new Bvm2Error('TooManyInputs');
    if (h.rowInputCount !== 0 && h.batchStride === 0) throw new Bvm2Error('InvalidBatch');
    if (h.fixedInputCount + h.rowInputCount * h.batchMaxIterations > MAX_INPUT_VALUES) throw new Bvm2Error('TooManyInputs');
    if (h.accountGroupCount > MAX_ACCOUNT_GROUPS) throw new Bvm2Error('TooManyAccountGroups');
  }

  verifyAccounts(): void {
    const pkLen = this.p.pubkeys.length;
    const blobLen = this.p.blob.length;
    const reservedBad = new Set(this.p.reservedViolations.filter((v) => v.section === 'account').map((v) => v.index));
    this.p.accounts.forEach((c, idx) => {
      const bits = c.flags & ACCOUNT_WRITABILITY_MASK;
      const popcount = ((bits >> 1) & 1) + ((bits >> 3) & 1) + ((bits >> 4) & 1);
      if ((c.flags & ~ACCOUNT_FLAGS_MASK) !== 0 || popcount > 1 || reservedBad.has(idx)) throw new Bvm2Error('InvalidAccountConstraint', idx);
      if ((c.flags & ACCOUNT_VAULT_SIGNER) !== 0) {
        if (idx >= this.h.fixedAccountCount || (c.flags & (ACCOUNT_SIGNER | ACCOUNT_EXECUTABLE)) !== 0) {
          throw new Bvm2Error('InvalidAccountConstraint', idx);
        }
      }
      if (c.addressIndex !== NO_INDEX && c.addressIndex >= pkLen) throw new Bvm2Error('InvalidAccountConstraint', idx);
      if (c.ownerAIndex !== NO_INDEX && c.ownerAIndex >= pkLen) throw new Bvm2Error('InvalidAccountConstraint', idx);
      if (c.ownerBIndex !== NO_INDEX) {
        if (c.ownerAIndex === NO_INDEX || c.ownerBIndex >= pkLen || c.ownerBIndex === c.ownerAIndex) {
          throw new Bvm2Error('InvalidAccountConstraint', idx);
        }
      }
      if (c.discLen === 0) {
        if (c.discOffset !== 0 || c.discBlobOffset !== 0) throw new Bvm2Error('InvalidAccountConstraint', idx);
      } else {
        if (c.discLen > MAX_DISC_LEN) throw new Bvm2Error('InvalidAccountConstraint', idx);
        if (c.discBlobOffset + c.discLen > blobLen || c.discOffset + c.discLen > c.minDataLen) {
          throw new Bvm2Error('InvalidAccountConstraint', idx);
        }
      }
    });
  }

  verifyInputs(): void {
    const reservedBad = new Set(this.p.reservedViolations.filter((v) => v.section === 'input').map((v) => v.index));
    this.p.inputs.forEach((inp, idx) => {
      if (reservedBad.has(idx) || inputTypeRegType(inp.inputType) === undefined) throw new Bvm2Error('InvalidInput', idx);
      if (inp.inputType === INPUT_BYTES) {
        if (inp.maxLen === 0 || inp.maxLen > MAX_INPUT_BYTES) throw new Bvm2Error('InvalidInput', idx);
      } else if (inp.maxLen !== 0) throw new Bvm2Error('InvalidInput', idx);
    });
  }

  // --- register helpers ---

  requireAny(env: Env, bank: number, reg: number): Slot {
    if (reg >= this.regsForBank(bank)) throw new Bvm2Error('InvalidRegister', reg);
    const s = env.get(bank, reg);
    if (!s) throw new Bvm2Error('RegisterNotInitialized', reg);
    return s;
  }

  requireReg(env: Env, bank: number, reg: number, expected: RegType): Slot {
    const s = this.requireAny(env, bank, reg);
    if (s.t !== expected) throw new Bvm2Error('TypeMismatch', undefined, `register ${reg} is ${s.t}, expected ${expected}`);
    return s;
  }

  writeReg(env: Env, dst: number, slot: Slot, ctx: LoopContext | undefined): void {
    const bank = regTypeBank(slot.t);
    if (dst >= this.regsForBank(bank)) throw new Bvm2Error('InvalidRegister', dst);
    if (ctx) {
      const limit = this.carryForBank(bank);
      if (dst < limit) {
        const pre = ctx.preLoopEnv.get(bank, dst);
        if (!pre || pre.t !== slot.t) throw new Bvm2Error('InvalidCarry', dst);
        if (bank === BANK_BYTES && slot.len > pre.len) throw new Bvm2Error('InvalidCarry', dst);
        ctx.writtenCarried.add(`${bank}:${dst}`);
        if (slot.taint) ctx.taintedCarried.add(`${bank}:${dst}`);
      }
    }
    env.set(dst, slot);
  }

  resolveAccountInScope(ref: number, scope: LoopScope, pc: number): AccountConstraint {
    if (scope === 'count' && (ref & ITERATION_ACCOUNT_BIT) !== 0) throw new Bvm2Error('InvalidLoop', pc);
    const c = this.accountConstraint(ref, inRowLoop(scope));
    if (!c) throw new Bvm2Error('InvalidAccountConstraint', ref);
    return c;
  }

  requireInstructionsSysvar(ref: number, pc: number): void {
    const c = this.accountConstraint(ref, false);
    const pk = c && c.addressIndex !== NO_INDEX ? this.p.pubkeys[c.addressIndex] : undefined;
    if (!pk || !bytesEqual(pk, decodeAddress(INSTRUCTIONS_SYSVAR_ID))) throw new Bvm2Error('InvalidIntrospection', pc);
  }

  verifySegment(segIdx: number, seg: DataSegment, env: Env): [number, boolean] {
    if (seg.kind === DATA_LITERAL) {
      if (seg.register !== NO_INDEX || seg.len === 0) throw new Bvm2Error('InvalidDataSegment', segIdx);
      if (seg.offset + seg.len > this.p.blob.length) throw new Bvm2Error('InvalidBlobRange');
      return [seg.len, false];
    }
    if (seg.offset !== 0 || seg.len !== 0) throw new Bvm2Error('InvalidDataSegment', segIdx);
    const spec = dataSegmentRegSpec(seg.kind);
    if (!spec) throw new Bvm2Error('InvalidDataSegment', segIdx);
    const [ty, width] = spec;
    const slot = this.requireReg(env, regTypeBank(ty), seg.register, ty);
    return [seg.kind === DATA_REG_BYTES ? slot.len : width, slot.taint];
  }

  verifySegmentRun(start: number, len: number, env: Env, maxTotal: number, pc: number, isOutput: boolean): [number, boolean] {
    if (start + len > this.p.segments.length) {
      throw isOutput ? new Bvm2Error('InvalidOutput', pc) : new Bvm2Error('InvalidDataSegment', start);
    }
    let total = 0;
    let taint = false;
    for (let i = 0; i < len; i += 1) {
      const [l, t] = this.verifySegment(start + i, this.p.segments[start + i]!, env);
      total += l;
      taint ||= t;
    }
    if (total > maxTotal) throw isOutput ? new Bvm2Error('InvalidOutput', pc) : new Bvm2Error('InvalidInstruction', pc);
    return [total, taint];
  }

  // --- structured block walk ---

  verifyBlock(
    startPc: number,
    endPc: number,
    scope: LoopScope,
    baseIfDepth: number,
    env: Env,
    loopCtx: LoopContext | undefined,
    countInstructions: boolean,
  ): { cpis: number; cu: number; env: Env } {
    const stack: IfFrame[] = [];
    let pc = startPc;
    let curCpis = 0;
    let curCu = 0;
    const t = this.tracker;
    const count = () => {
      if (countInstructions) {
        t.totalInstructions += 1;
        if (t.totalInstructions > MAX_VM_INSTRUCTIONS) throw new Bvm2Error('TooManyInstructions');
      }
    };

    while (pc < endPc) {
      this.currentPc = pc;
      if (scope !== 'root') t.sets.loopBodyPcs.add(pc);
      const curLimit = stack.length > 0 ? stack[stack.length - 1]!.targetPc : endPc;
      const w0 = this.word(pc);
      if (w0 === undefined) throw new Bvm2Error('InvalidInstruction', pc);
      const wordLen = instructionWordLen(w0);
      if (wordLen === undefined) throw new Bvm2Error('InvalidInstruction', pc);
      const nextPc = pc + wordLen;
      if (nextPc > endPc) throw new Bvm2Error('InvalidInstruction', pc);
      const w1 = wordLen >= 2 ? this.word(pc + 1)! : 0;
      const w2 = wordLen >= 3 ? this.word(pc + 2)! : 0;
      verifyInstructionCanonical(w0, w1, pc);
      const [op, f1, f2, f3] = unpackB4(w0);

      if (stack.length > 0 && pc === curLimit) {
        const parentLimit = stack.length >= 2 ? stack[stack.length - 2]!.targetPc : endPc;
        const top = stack[stack.length - 1]!;
        if (op === OP_ELSE) {
          if (top.inElse) throw new Bvm2Error('InvalidBranch', pc);
          count();
          const skip = f2 | (f3 << 8);
          const endifPc = pc + skip - 1;
          if (endifPc >= parentLimit) throw new Bvm2Error('InvalidBranch', pc);
          const endW0 = this.word(endifPc);
          if (endW0 === undefined || (endW0 & 0xff) !== OP_ENDIF) throw new Bvm2Error('InvalidBranch', pc);
          const thenEnv = env;
          env = top.savedEnv;
          top.savedEnv = thenEnv;
          top.thenCpis = curCpis;
          top.thenCu = curCu;
          top.inElse = true;
          top.targetPc = endifPc;
          curCpis = 0;
          curCu = 0;
          t.cu[pc] = 30;
          pc = nextPc;
          continue;
        }
        if (op === OP_ENDIF) {
          count();
          const frame = stack.pop()!;
          env.join(frame.savedEnv);
          const branchCpis = Math.max(frame.thenCpis, curCpis);
          const branchCu = 30 + Math.max(frame.thenCu, curCu);
          curCpis = frame.outerCpis + branchCpis;
          curCu = frame.outerCu + branchCu;
          t.cu[pc] = 30;
          pc = nextPc;
          continue;
        }
        throw new Bvm2Error('InvalidBranch', top.ifPc);
      }

      if (stack.length > 0 && nextPc > curLimit) throw new Bvm2Error('InvalidBranch', stack[stack.length - 1]!.ifPc);
      count();

      if (op === OP_IF) {
        if (baseIfDepth + stack.length >= MAX_IF_DEPTH) throw new Bvm2Error('InvalidBranch', pc);
        const cond = this.requireReg(env, BANK_W64, f1, 'bool');
        if (cond.taint) {
          t.noClockBranch = false;
          t.sets.clockTaintedPcs.add(pc);
        }
        const skip = f2 | (f3 << 8);
        const targetPc = pc + skip - 1;
        if (targetPc >= curLimit) throw new Bvm2Error('InvalidBranch', pc);
        const targetW0 = this.word(targetPc);
        const targetOp = targetW0 === undefined ? -1 : targetW0 & 0xff;
        if (targetOp !== OP_ELSE && targetOp !== OP_ENDIF) throw new Bvm2Error('InvalidBranch', pc);
        stack.push({ ifPc: pc, targetPc, inElse: false, savedEnv: env.clone(), outerCpis: curCpis, outerCu: curCu, thenCpis: 0, thenCu: 0 });
        curCpis = 0;
        curCu = 0;
        t.cu[pc] = 30;
        pc = nextPc;
        continue;
      }
      if (op === OP_ELSE || op === OP_ENDIF) throw new Bvm2Error('InvalidBranch', pc);

      if (op === OP_FOREACH || op === OP_REPEAT) {
        if (inLoop(scope)) throw new Bvm2Error('InvalidLoop', pc);
        t.totalLoops += 1;
        if (t.totalLoops > MAX_LOOPS) throw new Bvm2Error('InvalidLoop', pc);
        let loopScope: LoopScope;
        let maxPasses: number;
        let bodyWords: number;
        if (op === OP_FOREACH) {
          if (this.h.batchStride === 0) throw new Bvm2Error('InvalidBatch');
          t.rowLoops += 1;
          bodyWords = f2 | (f3 << 8);
          loopScope = 'rows';
          maxPasses = this.h.batchMaxIterations;
        } else {
          const countSlot = this.requireReg(env, BANK_W64, f1, 'u64');
          if (countSlot.taint) {
            t.noClockBranch = false;
            t.sets.clockTaintedPcs.add(pc);
          }
          bodyWords = (w1 & 0xff) | (((w1 >>> 8) & 0xff) << 8);
          loopScope = 'count';
          maxPasses = f2;
        }
        const bodyStart = nextPc;
        const bodyEnd = bodyStart + bodyWords;
        if (bodyEnd > curLimit) throw op === OP_FOREACH ? new Bvm2Error('InvalidBatch') : new Bvm2Error('InvalidLoop', pc);
        const loopPc = pc;
        const res = this.verifyLoop(bodyStart, bodyEnd, loopScope, maxPasses, baseIfDepth + stack.length, env);
        env = res.env;
        curCpis += res.cpis;
        curCu += res.cu;
        t.cu[loopPc] = 60;
        pc = bodyEnd;
        continue;
      }

      const inst = this.verifyInstruction(w0, w1, w2, pc, scope, env, loopCtx);
      t.cu[pc] = inst.cu;
      curCpis += inst.cpis;
      curCu += inst.cu;
      pc = nextPc;
    }

    if (stack.length > 0) throw new Bvm2Error('InvalidBranch', stack[stack.length - 1]!.ifPc);
    return { cpis: curCpis, cu: curCu, env };
  }

  verifyLoop(bodyStart: number, bodyEnd: number, scope: LoopScope, maxPasses: number, baseIfDepth: number, env: Env): { cpis: number; cu: number; env: Env } {
    const preLoopEnv = env.clone();
    const preTaint = preLoopEnv.carriedTaint(this.carry);
    const preGrantTaint = preLoopEnv.grantStateClockTainted;
    const t = this.tracker;

    let bodyEnv = preLoopEnv.clone();
    bodyEnv.clearScratch(this.carry);
    const ctx: LoopContext = { preLoopEnv, writtenCarried: new Set(), taintedCarried: new Set() };
    const pass1 = this.verifyBlock(bodyStart, bodyEnd, scope, baseIfDepth, bodyEnv, ctx, true);
    bodyEnv = pass1.env;

    let totalTaint = new Set([...preTaint, ...ctx.taintedCarried]);
    let totalGrantTaint = preGrantTaint || bodyEnv.grantStateClockTainted;
    const isSubset = (a: Set<string>, b: Set<string>) => [...a].every((k) => b.has(k));

    if (t.noClockBranch && (!isSubset(totalTaint, preTaint) || (totalGrantTaint && !preGrantTaint))) {
      const pass2Env = preLoopEnv.clone();
      pass2Env.clearScratch(this.carry);
      pass2Env.applyCarriedTaint(this.carry, totalTaint);
      pass2Env.grantStateClockTainted = totalGrantTaint;
      const ctx2: LoopContext = { preLoopEnv, writtenCarried: new Set(), taintedCarried: new Set() };
      const pass2 = this.verifyBlock(bodyStart, bodyEnd, scope, baseIfDepth, pass2Env, ctx2, false);
      const after2 = new Set([...totalTaint, ...ctx2.taintedCarried]);
      const grantAfter2 = totalGrantTaint || pass2.env.grantStateClockTainted;
      if (t.noClockBranch && (!isSubset(after2, totalTaint) || (grantAfter2 && !totalGrantTaint))) {
        const conservative = new Set([...after2, ...ctx.writtenCarried]);
        const pass3Env = preLoopEnv.clone();
        pass3Env.clearScratch(this.carry);
        pass3Env.applyCarriedTaint(this.carry, conservative);
        pass3Env.grantStateClockTainted = grantAfter2;
        const ctx3: LoopContext = { preLoopEnv, writtenCarried: new Set(), taintedCarried: new Set() };
        const pass3 = this.verifyBlock(bodyStart, bodyEnd, scope, baseIfDepth, pass3Env, ctx3, false);
        totalTaint = conservative;
        totalGrantTaint = grantAfter2 || pass3.env.grantStateClockTainted;
      } else {
        totalTaint = after2;
        totalGrantTaint = grantAfter2;
      }
    }

    const out = preLoopEnv.clone();
    out.applyCarriedTaint(this.carry, totalTaint);
    out.grantStateClockTainted = totalGrantTaint;
    out.clearScratch(this.carry);
    return { cpis: pass1.cpis * maxPasses, cu: 60 + (30 + pass1.cu) * maxPasses, env: out };
  }

  verifyInstruction(w0: number, w1: number, w2: number, pc: number, scope: LoopScope, env: Env, ctx: LoopContext | undefined): { cpis: number; cu: number } {
    const [op, f1, f2, f3] = unpackB4(w0);
    const { dst: dstR3, a: aR3, b: bR3, sub: subR3 } = unpackR3(w0);
    const [w10, w11, w12, w13] = unpackB4(w1);
    const t = this.tracker;
    let cpis = 0;
    let extra = 0;
    const slot = (ty: RegType, taint = false, len = 0): Slot => ({ t: ty, taint, len });

    switch (op) {
      case OP_LOAD_INPUT: {
        if (scope === 'count' && (f2 & ITERATION_ACCOUNT_BIT) !== 0) throw new Bvm2Error('InvalidLoop', pc);
        const desc = this.inputDescriptor(f2, inRowLoop(scope));
        if (!desc) throw new Bvm2Error('InvalidInput', f2);
        const ty = inputTypeRegType(desc.inputType);
        if (!ty) throw new Bvm2Error('InvalidInput', f2);
        this.writeReg(env, f1, slot(ty, false, desc.inputType === INPUT_BYTES ? desc.maxLen : 0), ctx);
        break;
      }
      case OP_CONST: {
        if (f1 === CONST_BOOL) this.writeReg(env, f2, slot('bool'), ctx);
        else if (f1 === CONST_U64 || f1 === CONST_I64) {
          if (f3 >= this.p.constsU64.length) throw new Bvm2Error('InvalidConst', f3);
          this.writeReg(env, f2, slot(f1 === CONST_U64 ? 'u64' : 'i64'), ctx);
        } else if (f1 === CONST_PUBKEY) {
          if (f3 >= this.p.pubkeys.length) throw new Bvm2Error('InvalidPubkey', f3);
          this.writeReg(env, f2, slot('pubkey'), ctx);
        } else if (f1 === CONST_U128 || f1 === CONST_I128) {
          const off = w10 | (w11 << 8);
          const len = w12 | (w13 << 8);
          if (len !== 16 || off + len > this.p.blob.length) throw new Bvm2Error('InvalidBlobRange');
          this.writeReg(env, f2, slot(f1 === CONST_U128 ? 'u128' : 'i128'), ctx);
        } else if (f1 === CONST_BYTES) {
          const off = w10 | (w11 << 8);
          const len = w12 | (w13 << 8);
          if (len > MAX_RETURN_DATA_LEN || off + len > this.p.blob.length) throw new Bvm2Error('InvalidBlobRange');
          this.writeReg(env, f2, slot('bytes', false, len), ctx);
        } else throw new Bvm2Error('InvalidInstruction', pc);
        break;
      }
      case OP_MOVE: {
        const src = this.requireAny(env, f1, f3);
        this.writeReg(env, f2, { ...src }, ctx);
        break;
      }
      case OP_ALU_64: {
        const imm = (subR3 & ALU_FLAG_IMM_RHS) !== 0;
        const aluOp = subR3 & ALU_SUB_MASK;
        let inA: RegType;
        let inB: RegType | undefined;
        let out: RegType;
        if (aluOp <= ALU64_BIT_XOR_U64) [inA, inB, out] = ['u64', 'u64', 'u64'];
        else if (aluOp >= ALU64_ADD_I64 && aluOp <= ALU64_MAX_I64) [inA, inB, out] = ['i64', 'i64', 'i64'];
        else if (aluOp === ALU64_BOOL_AND || aluOp === ALU64_BOOL_OR) [inA, inB, out] = ['bool', 'bool', 'bool'];
        else if (aluOp === ALU64_BOOL_NOT) [inA, inB, out] = ['bool', undefined, 'bool'];
        else if (aluOp === ALU64_CAST_U64_TO_I64) [inA, inB, out] = ['u64', undefined, 'i64'];
        else if (aluOp === ALU64_CAST_I64_TO_U64) [inA, inB, out] = ['i64', undefined, 'u64'];
        else if (aluOp === ALU64_NEG_I64) [inA, inB, out] = ['i64', undefined, 'i64'];
        else if (aluOp === ALU64_ABS_I64) [inA, inB, out] = ['i64', undefined, 'u64'];
        else throw new Bvm2Error('InvalidInstruction', pc);
        const sa = this.requireReg(env, BANK_W64, aR3, inA);
        let taint = sa.taint;
        if (inB && !imm) taint ||= this.requireReg(env, BANK_W64, bR3, inB).taint;
        this.writeReg(env, dstR3, slot(out, taint), ctx);
        break;
      }
      case OP_ALU_128: {
        const imm = (subR3 & ALU_FLAG_IMM_RHS) !== 0;
        const aluOp = subR3 & ALU_SUB_MASK;
        const table: Record<number, [RegType, RegType | undefined, RegType]> = {
          19: ['u64', undefined, 'u128'],
          20: ['i64', undefined, 'u128'],
          21: ['u64', undefined, 'i128'],
          22: ['i64', undefined, 'i128'],
          23: ['u128', undefined, 'u64'],
          24: ['u128', undefined, 'i64'],
          25: ['i128', undefined, 'i64'],
          26: ['i128', undefined, 'u64'],
          27: ['u128', undefined, 'i128'],
          28: ['i128', undefined, 'u128'],
          29: ['i128', undefined, 'i128'],
          30: ['i128', undefined, 'u128'],
        };
        let spec: [RegType, RegType | undefined, RegType];
        if (aluOp <= ALU128_MAX_U128 || (aluOp >= ALU128_BIT_AND_U128 && aluOp <= ALU128_BIT_XOR_U128)) spec = ['u128', 'u128', 'u128'];
        else if (aluOp === ALU128_SHL_U128 || aluOp === ALU128_SHR_U128) spec = ['u128', 'u64', 'u128'];
        else if (aluOp >= ALU128_ADD_I128 && aluOp <= ALU128_MAX_I128) spec = ['i128', 'i128', 'i128'];
        else if (table[aluOp]) spec = table[aluOp]!;
        else throw new Bvm2Error('InvalidInstruction', pc);
        const [inA, inB, out] = spec;
        const sa = this.requireReg(env, regTypeBank(inA), aR3, inA);
        let taint = sa.taint;
        if (inB && !imm) taint ||= this.requireReg(env, regTypeBank(inB), bR3, inB).taint;
        this.writeReg(env, dstR3, slot(out, taint), ctx);
        break;
      }
      case OP_MUL_DIV: {
        const is128 = (f1 & MUL_DIV_FLAG_IS_U128) !== 0;
        const [bank, ty]: [Bank, RegType] = is128 ? [BANK_W128, 'u128'] : [BANK_W64, 'u64'];
        const sa = this.requireReg(env, bank, f3, ty);
        const sb = this.requireReg(env, bank, w10, ty);
        const sc = this.requireReg(env, bank, w11, ty);
        this.writeReg(env, f2, slot(ty, sa.taint || sb.taint || sc.taint), ctx);
        break;
      }
      case OP_POW10: {
        const exp = this.requireReg(env, BANK_W64, f3, 'u64');
        this.writeReg(env, f2, slot(f1 === POW10_FLAG_U64 ? 'u64' : 'u128', exp.taint), ctx);
        break;
      }
      case OP_SIGNED_DELTA: {
        let spec: [RegType, RegType];
        if (subR3 === DELTA_U64_TO_I64) spec = ['u64', 'i64'];
        else if (subR3 === DELTA_U64_TO_I128) spec = ['u64', 'i128'];
        else if (subR3 === DELTA_I64_TO_I128) spec = ['i64', 'i128'];
        else if (subR3 === DELTA_U128_TO_I128) spec = ['u128', 'i128'];
        else throw new Bvm2Error('InvalidInstruction', pc);
        const sa = this.requireReg(env, regTypeBank(spec[0]), aR3, spec[0]);
        const sb = this.requireReg(env, regTypeBank(spec[0]), bR3, spec[0]);
        this.writeReg(env, dstR3, slot(spec[1], sa.taint || sb.taint), ctx);
        break;
      }
      case OP_CMP_64: {
        const signed = (subR3 & CMP_FLAG_SIGNED) !== 0;
        const isBool = (subR3 & CMP_FLAG_BOOL) !== 0;
        const imm = (subR3 & CMP_FLAG_IMM_RHS) !== 0;
        const inTy: RegType = isBool ? 'bool' : signed ? 'i64' : 'u64';
        let taint = this.requireReg(env, BANK_W64, aR3, inTy).taint;
        if (!imm) taint ||= this.requireReg(env, BANK_W64, bR3, inTy).taint;
        this.writeReg(env, dstR3, slot('bool', taint), ctx);
        break;
      }
      case OP_CMP_128: {
        const signed = (subR3 & CMP_FLAG_SIGNED) !== 0;
        const imm = (subR3 & CMP_FLAG_IMM_RHS) !== 0;
        const inTy: RegType = signed ? 'i128' : 'u128';
        let taint = this.requireReg(env, BANK_W128, aR3, inTy).taint;
        if (!imm) taint ||= this.requireReg(env, BANK_W128, bR3, inTy).taint;
        this.writeReg(env, dstR3, slot('bool', taint), ctx);
        break;
      }
      case OP_EQ_FIXED: {
        const isBytes = (subR3 & EQ_FIXED_FLAG_BYTES) !== 0;
        const [bank, ty]: [Bank, RegType] = isBytes ? [BANK_BYTES, 'bytes'] : [BANK_PK, 'pubkey'];
        const sa = this.requireReg(env, bank, aR3, ty);
        const sb = this.requireReg(env, bank, bR3, ty);
        if (isBytes) extra = Math.max(sa.len, sb.len);
        this.writeReg(env, dstR3, slot('bool', sa.taint || sb.taint), ctx);
        break;
      }
      case OP_SELECT: {
        const cond = this.requireReg(env, BANK_W64, f3, 'bool');
        const st = this.requireAny(env, f1, w10);
        const sf = this.requireAny(env, f1, w11);
        if (st.t !== sf.t) throw new Bvm2Error('TypeMismatch', undefined, 'SELECT arms differ');
        this.writeReg(env, f2, { t: st.t, len: Math.max(st.len, sf.len), taint: cond.taint || st.taint || sf.taint }, ctx);
        break;
      }
      case OP_REQUIRE:
        this.requireReg(env, BANK_W64, f1, 'bool');
        break;
      case OP_BREAK_IF: {
        if (!inLoop(scope)) throw new Bvm2Error('InvalidLoop', pc);
        const cond = this.requireReg(env, BANK_W64, f1, 'bool');
        if (cond.taint) {
          t.noClockBranch = false;
          t.sets.clockTaintedPcs.add(pc);
        }
        break;
      }
      case OP_ACCOUNT_META: {
        if (f1 <= META_IS_WRITABLE) {
          this.resolveAccountInScope(f3, scope, pc);
          const ty: RegType = f1 === META_KEY || f1 === META_OWNER ? 'pubkey' : f1 === META_LAMPORTS || f1 === META_DATA_LEN ? 'u64' : 'bool';
          this.writeReg(env, f2, slot(ty), ctx);
        } else if (f1 === META_LOOP_INDEX) {
          if (!inLoop(scope)) throw new Bvm2Error('InvalidLoop', pc);
          this.writeReg(env, f2, slot('u64'), ctx);
        } else if (f1 === META_GROUP_LEN) {
          if (f3 >= this.h.accountGroupCount) throw new Bvm2Error('InvalidAccountGroup', pc);
          this.writeReg(env, f2, slot('u64'), ctx);
        } else if (f1 >= META_GRANT_OWNER && f1 <= META_GRANT_MAX_RUNS) {
          t.usesGrantState = true;
          t.sets.grantStatePcs.add(pc);
          const ty: RegType =
            f1 === META_GRANT_OWNER || f1 === META_GRANT_DELEGATE || f1 === META_GRANT_CALLER
              ? 'pubkey'
              : f1 === META_GRANT_EXPIRY_TS
                ? 'i64'
                : 'u64';
          this.writeReg(env, f2, slot(ty), ctx);
        } else throw new Bvm2Error('InvalidInstruction', pc);
        break;
      }
      case OP_READ_ACCOUNT: {
        const c = this.resolveAccountInScope(f3, scope, pc);
        if (c.addressIndex === NO_INDEX && c.ownerAIndex === NO_INDEX) {
          t.allReadsPinned = false;
          t.sets.unpinnedReadPcs.add(pc);
        }
        if (c.addressIndex === NO_INDEX && c.discLen === 0) {
          t.allReadsDiscriminated = false;
          t.sets.undiscriminatedReadPcs.add(pc);
        }
        const kind = f1 & READ_KIND_MASK;
        const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
        const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
        let taint = false;
        if (dynOff) taint ||= this.requireReg(env, BANK_W64, w10, 'u64').taint;
        if (kind === READ_BYTES) {
          const safe =
            (c.flags & ACCOUNT_STRICT_READONLY) !== 0 ||
            (this.p.cpis.length === 0 && (c.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) === 0);
          if (!safe) throw new Bvm2Error('InvalidInstruction', pc, 'READ_ACCOUNT(BYTES) requires STRICT_READONLY (or zero-CPI read-only)');
          let maxLen: number;
          if (dynLen) {
            taint ||= this.requireReg(env, BANK_W64, w12, 'u64').taint;
            maxLen = MAX_RETURN_DATA_LEN;
          } else {
            const staticLen = w12 | (w13 << 8);
            if (staticLen === 0 || staticLen > MAX_RETURN_DATA_LEN) throw new Bvm2Error('InvalidInstruction', pc);
            if (!dynOff) {
              const off = w10 | (w11 << 8);
              if (off + staticLen > c.minDataLen) throw new Bvm2Error('ReadOutOfBounds', pc);
            }
            maxLen = staticLen;
          }
          this.writeReg(env, f2, slot('bytes', taint, maxLen), ctx);
        } else {
          const spec = readScalarSpec(kind);
          if (!spec) throw new Bvm2Error('InvalidInstruction', pc);
          if (!dynOff) {
            const off = w10 | (w11 << 8);
            if (off + spec[1] > c.minDataLen) throw new Bvm2Error('ReadOutOfBounds', pc);
          }
          this.writeReg(env, f2, slot(spec[0], taint), ctx);
        }
        break;
      }
      case OP_REVALIDATE_ACCOUNT:
        this.resolveAccountInScope(f1, scope, pc);
        break;
      case OP_READ_BYTES: {
        const src = this.requireReg(env, BANK_BYTES, f3, 'bytes');
        const spec = readScalarSpec(f1 & READ_KIND_MASK);
        if (!spec) throw new Bvm2Error('InvalidInstruction', pc);
        let taint = src.taint;
        if ((f1 & READ_FLAG_DYN_OFFSET) !== 0) taint ||= this.requireReg(env, BANK_W64, w10, 'u64').taint;
        this.writeReg(env, f2, slot(spec[0], taint), ctx);
        break;
      }
      case OP_SLICE_BYTES: {
        const src = this.requireReg(env, BANK_BYTES, f3, 'bytes');
        let taint = src.taint;
        if ((f1 & SLICE_FLAG_DYN_OFFSET) !== 0) taint ||= this.requireReg(env, BANK_W64, w10, 'u64').taint;
        let maxLen: number;
        if ((f1 & SLICE_FLAG_DYN_LEN) !== 0) {
          taint ||= this.requireReg(env, BANK_W64, w12, 'u64').taint;
          maxLen = src.len;
        } else {
          const staticLen = w12 | (w13 << 8);
          if (staticLen > MAX_RETURN_DATA_LEN) throw new Bvm2Error('InvalidInstruction', pc);
          maxLen = Math.min(src.len, staticLen);
        }
        this.writeReg(env, f2, slot('bytes', taint, maxLen), ctx);
        break;
      }
      case OP_BYTES_LEN: {
        const src = this.requireReg(env, BANK_BYTES, f2, 'bytes');
        this.writeReg(env, f1, slot('u64', src.taint), ctx);
        break;
      }
      case OP_CAPTURE_RETURN_DATA: {
        t.usesReturnData = true;
        if (f2 === NO_INDEX) {
          if (!env.hasInvoked) throw new Bvm2Error('InvalidReturnData', pc);
        } else {
          if (scope === 'count' && (f2 & ITERATION_ACCOUNT_BIT) !== 0) throw new Bvm2Error('InvalidLoop', pc);
          const prog = this.accountConstraint(f2, inRowLoop(scope));
          if (!prog || (prog.flags & ACCOUNT_EXECUTABLE) === 0) throw new Bvm2Error('InvalidReturnData', pc);
        }
        this.writeReg(env, f1, slot('bytes', false, MAX_RETURN_DATA_LEN), ctx);
        break;
      }
      case OP_SHA256: {
        const segLen = f2;
        const segStart = w10 | (w11 << 8);
        if (segLen === 0 || segLen > MAX_SHA256_SEGMENTS) throw new Bvm2Error('InvalidInstruction', pc);
        const [maxBytes, taint] = this.verifySegmentRun(segStart, segLen, env, MAX_RETURN_DATA_LEN, pc, false);
        extra = maxBytes;
        this.writeReg(env, f1, slot('pubkey', taint), ctx);
        break;
      }
      case OP_VERIFY_MERKLE: {
        const leaf = this.requireReg(env, BANK_PK, f3, 'pubkey');
        const root = this.requireReg(env, BANK_PK, w10, 'pubkey');
        const proof = this.requireReg(env, BANK_BYTES, w11, 'bytes');
        extra = proof.len;
        this.writeReg(env, f2, slot('bool', leaf.taint || root.taint || proof.taint), ctx);
        break;
      }
      case OP_DERIVE_PDA:
      case OP_CREATE_PDA: {
        if (scope === 'count' && (f3 & ITERATION_ACCOUNT_BIT) !== 0) throw new Bvm2Error('InvalidLoop', pc);
        const prog = this.accountConstraint(f3, inRowLoop(scope));
        if (!prog || (prog.flags & ACCOUNT_EXECUTABLE) === 0) throw new Bvm2Error('InvalidInstruction', pc);
        if (prog.addressIndex === NO_INDEX) {
          t.allProgramsPinned = false;
          t.sets.unpinnedPdaPcs.add(pc);
        }
        const segStart = w10 | (w11 << 8);
        const segLen = w12;
        if (segLen === 0 || segLen > MAX_PDA_SEEDS || segStart + segLen > this.p.segments.length) throw new Bvm2Error('InvalidInstruction', pc);
        let taint = false;
        if (op === OP_CREATE_PDA) taint ||= this.requireReg(env, BANK_W64, w13, 'u64').taint;
        for (let i = 0; i < segLen; i += 1) {
          const [seedLen, segTaint] = this.verifySegment(segStart + i, this.p.segments[segStart + i]!, env);
          if (seedLen > MAX_PDA_SEED_LEN) throw new Bvm2Error('InvalidDataSegment', segStart + i);
          taint ||= segTaint;
        }
        this.writeReg(env, f2, slot('pubkey', taint), ctx);
        break;
      }
      case OP_CLOCK: {
        t.noClock = false;
        t.sets.clockPcs.add(pc);
        let ty: RegType;
        if (f1 === CLOCK_SLOT || f1 === CLOCK_EPOCH) ty = 'u64';
        else if (f1 === CLOCK_UNIX_TIMESTAMP) ty = 'i64';
        else throw new Bvm2Error('InvalidInstruction', pc);
        this.writeReg(env, f2, slot(ty, true), ctx);
        break;
      }
      case OP_IX_META: {
        this.requireInstructionsSysvar(f3, pc);
        t.usesIntrospection = true;
        let out: RegType;
        let taint = false;
        if (f1 === IX_META_COUNT || f1 === IX_META_CURRENT_IDX) out = 'u64';
        else if (f1 === IX_META_PROGRAM) {
          taint = this.requireReg(env, BANK_W64, w10, 'u64').taint;
          out = 'pubkey';
        } else if (f1 === IX_META_ACCT_COUNT || f1 === IX_META_DATA_LEN) {
          taint = this.requireReg(env, BANK_W64, w10, 'u64').taint;
          out = 'u64';
        } else if (f1 === IX_META_ACCT_KEY || f1 === IX_META_ACCT_FLAGS) {
          const s0 = this.requireReg(env, BANK_W64, w10, 'u64');
          const s1 = this.requireReg(env, BANK_W64, w11, 'u64');
          taint = s0.taint || s1.taint;
          out = f1 === IX_META_ACCT_KEY ? 'pubkey' : 'u64';
        } else throw new Bvm2Error('InvalidInstruction', pc);
        this.writeReg(env, f2, slot(out, taint), ctx);
        break;
      }
      case OP_IX_READ: {
        this.requireInstructionsSysvar(f3, pc);
        t.usesIntrospection = true;
        const sIx = this.requireReg(env, BANK_W64, w10, 'u64');
        const sOff = this.requireReg(env, BANK_W64, w11, 'u64');
        let taint = sIx.taint || sOff.taint;
        const kind = f1 & READ_KIND_MASK;
        if (kind === READ_BYTES) {
          let maxLen: number;
          if ((f1 & READ_FLAG_DYN_LEN) !== 0) {
            taint ||= this.requireReg(env, BANK_W64, w12, 'u64').taint;
            maxLen = MAX_RETURN_DATA_LEN;
          } else {
            const staticLen = w12 | (w13 << 8);
            if (staticLen === 0 || staticLen > MAX_RETURN_DATA_LEN) throw new Bvm2Error('InvalidInstruction', pc);
            maxLen = staticLen;
          }
          this.writeReg(env, f2, slot('bytes', taint, maxLen), ctx);
        } else {
          const spec = readScalarSpec(kind);
          if (!spec) throw new Bvm2Error('InvalidInstruction', pc);
          this.writeReg(env, f2, slot(spec[0], taint), ctx);
        }
        break;
      }
      case OP_INVOKE:
      case OP_INVOKE_VAULT_SIGNED: {
        const isVault = op === OP_INVOKE_VAULT_SIGNED;
        t.sets.invokePcs.add(pc);
        if (isVault) {
          t.usesVaultSigning = true;
          t.sets.vaultInvokePcs.add(pc);
        }
        if (env.hasSetReturnData) throw new Bvm2Error('InvalidOutput', pc);
        if (f2 !== NO_INDEX) {
          const cond = this.requireReg(env, BANK_W64, f2, 'bool');
          if (cond.taint) {
            t.noClockBranch = false;
            t.sets.clockTaintedPcs.add(pc);
          }
        }
        const dataLen = this.verifyCpiInvoke(f1, pc, scope, env, isVault);
        if (dataLen > t.maxCpiDataLen) t.maxCpiDataLen = dataLen;
        env.hasInvoked = true;
        cpis = 1;
        break;
      }
      case OP_READ_BOUND_PARAM: {
        t.usesGrantState = true;
        t.sets.boundParamPcs.add(pc);
        const kind = f1 & READ_KIND_MASK;
        const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
        const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
        let taint = false;
        if (dynOff) taint ||= this.requireReg(env, BANK_W64, w10, 'u64').taint;
        if (kind === READ_BYTES) {
          let maxLen: number;
          if (dynLen) {
            taint ||= this.requireReg(env, BANK_W64, w12, 'u64').taint;
            maxLen = MAX_BOUND_PARAMS_BYTES;
          } else {
            const staticLen = w12 | (w13 << 8);
            if (staticLen === 0 || staticLen > MAX_BOUND_PARAMS_BYTES) throw new Bvm2Error('InvalidInstruction', pc);
            if (!dynOff) {
              const off = w10 | (w11 << 8);
              if (off + staticLen > MAX_BOUND_PARAMS_BYTES) throw new Bvm2Error('ReadOutOfBounds', pc);
            }
            maxLen = staticLen;
          }
          this.writeReg(env, f2, slot('bytes', taint, maxLen), ctx);
        } else {
          const spec = readScalarSpec(kind);
          if (!spec) throw new Bvm2Error('InvalidInstruction', pc);
          if (!dynOff) {
            const off = w10 | (w11 << 8);
            if (off + spec[1] > MAX_BOUND_PARAMS_BYTES) throw new Bvm2Error('ReadOutOfBounds', pc);
          }
          this.writeReg(env, f2, slot(spec[0], taint), ctx);
        }
        break;
      }
      case OP_READ_GRANT_STATE: {
        t.usesGrantState = true;
        t.sets.grantStatePcs.add(pc);
        const spec = readScalarSpec(f1);
        if (!spec) throw new Bvm2Error('InvalidInstruction', pc);
        const off = w10 | (w11 << 8);
        if (off + spec[1] > MAX_GRANT_STATE_LEN) throw new Bvm2Error('ReadOutOfBounds', pc);
        this.writeReg(env, f2, slot(spec[0], env.grantStateClockTainted), ctx);
        break;
      }
      case OP_WRITE_GRANT_STATE: {
        t.usesGrantState = true;
        t.sets.grantStatePcs.add(pc);
        const spec = readScalarSpec(f1);
        if (!spec) throw new Bvm2Error('InvalidInstruction', pc);
        const off = w10 | (w11 << 8);
        if (off + spec[1] > MAX_GRANT_STATE_LEN) throw new Bvm2Error('ReadOutOfBounds', pc);
        const src = this.requireReg(env, regTypeBank(spec[0]), f2, spec[0]);
        if (src.taint) env.grantStateClockTainted = true;
        break;
      }
      case OP_DUTCH_BOUNTY: {
        t.noClock = false;
        t.usesDutchBounty = true;
        t.sets.clockPcs.add(pc);
        t.sets.dutchBountyPcs.add(pc);
        this.requireReg(env, BANK_W64, f3, 'u64');
        this.requireReg(env, BANK_W64, w10, 'u64');
        this.requireReg(env, BANK_W64, w11, 'u64');
        if ((f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) !== 0) {
          this.requireReg(env, BANK_W64, w12, 'u64');
        } else {
          t.usesGrantState = true;
          t.sets.grantStatePcs.add(pc);
        }
        this.writeReg(env, f2, slot('u64', true), ctx);
        break;
      }
      case OP_GUARD_SIGNER_GROUP: {
        t.sets.guardPcs.add(pc);
        const group = f2;
        if (group >= this.h.accountGroupCount) throw new Bvm2Error('InvalidAccountGroup', pc);
        this.resolveAccountInScope(f3, scope, pc);
        const allowed = (BigInt(w2 >>> 0) << 32n) | BigInt(w1 >>> 0);
        const fixed = this.h.fixedAccountCount;
        const stride = this.h.batchStride;
        const validBits = inRowLoop(scope) ? fixed + stride : fixed;
        const validMask = validBits >= 64 ? (1n << 64n) - 1n : (1n << BigInt(validBits)) - 1n;
        const disallowed = allowed & ~validMask & ((1n << 64n) - 1n);
        if (disallowed !== 0n) {
          if (scope === 'count') {
            const rowBits = fixed + stride;
            const withRows = rowBits >= 64 ? (1n << 64n) - 1n : (1n << BigInt(rowBits)) - 1n;
            if ((disallowed & withRows) !== 0n) throw new Bvm2Error('InvalidLoop', pc);
          }
          throw new Bvm2Error('InvalidAccountGroup', pc);
        }
        const isRow = (f3 & ITERATION_ACCOUNT_BIT) !== 0;
        const idx = f3 & ~ITERATION_ACCOUNT_BIT;
        if ((!isRow && idx < MAX_RUNTIME_ACCOUNTS) || (isRow && idx < MAX_BATCH_STRIDE)) {
          if ((f1 & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) === 0) env.guarded.add(`${group}:${f3}`);
          else env.guardedLoose.add(`${group}:${f3}`);
        }
        break;
      }
      case OP_EMIT: {
        t.usesEmit = true;
        const segLen = f2;
        const segStart = w10 | (w11 << 8);
        if (segLen === 0 || segLen > MAX_OUTPUT_SEGMENTS) throw new Bvm2Error('InvalidOutput', pc);
        if (segStart + segLen > this.p.segments.length) throw new Bvm2Error('InvalidOutput', pc);
        const [maxBytes] = this.verifySegmentRun(segStart, segLen, env, MAX_RETURN_DATA_LEN, pc, true);
        const first = this.p.segments[segStart]!;
        if (first.kind !== DATA_LITERAL || first.len < MIN_EMIT_TAG_LEN) throw new Bvm2Error('InvalidOutput', pc);
        const tag = this.p.blob.subarray(first.offset, first.offset + first.len);
        if (tag[0] === RUN_EVENT_TAG_FAMILY[0] && tag[1] === RUN_EVENT_TAG_FAMILY[1] && tag[2] === RUN_EVENT_TAG_FAMILY[2]) {
          throw new Bvm2Error('InvalidOutput', pc, 'EMIT tag may not start with "BEV"');
        }
        extra = maxBytes;
        break;
      }
      case OP_SET_RETURN_DATA: {
        if (inLoop(scope) || env.hasSetReturnData) throw new Bvm2Error('InvalidOutput', pc);
        t.usesReturnData = true;
        const segLen = f2;
        const segStart = w10 | (w11 << 8);
        if (segLen === 0 || segLen > MAX_OUTPUT_SEGMENTS) throw new Bvm2Error('InvalidOutput', pc);
        const [maxBytes] = this.verifySegmentRun(segStart, segLen, env, MAX_RETURN_DATA_LEN, pc, true);
        extra = maxBytes;
        env.hasSetReturnData = true;
        break;
      }
      default:
        throw new Bvm2Error('InvalidInstruction', pc);
    }
    return { cpis, cu: staticInstructionCu(w0, extra) };
  }

  verifyCpiInvoke(cpiIdx: number, pc: number, scope: LoopScope, env: Env, allowVaultSigner = false): number {
    const t = this.tracker;
    const desc = this.p.cpis[cpiIdx];
    if (!desc) throw new Bvm2Error('InvalidCpi', cpiIdx);
    if (this.p.reservedViolations.some((v) => v.section === 'cpi' && v.index === cpiIdx)) throw new Bvm2Error('InvalidCpi', cpiIdx);
    const hasGroup = desc.accountGroup !== NO_INDEX;
    if (hasGroup && desc.accountGroup >= this.h.accountGroupCount) throw new Bvm2Error('InvalidCpi', cpiIdx);
    if (desc.accountLen > MAX_CPI_ACCOUNTS) throw new Bvm2Error('TooManyCpiAccounts', cpiIdx);
    if (desc.maxDataLen > MAX_CPI_DATA_LEN) throw new Bvm2Error('InvalidCpi', cpiIdx);
    const aStart = desc.accountStart;
    const aEnd = aStart + desc.accountLen;
    const sStart = desc.segmentStart;
    const sEnd = sStart + desc.segmentLen;
    if (aEnd > this.p.cpiAccounts.length || sEnd > this.p.segments.length) throw new Bvm2Error('InvalidCpi', cpiIdx);
    if (scope === 'count') {
      if ((desc.programAccount & ITERATION_ACCOUNT_BIT) !== 0 || this.p.cpiAccounts.slice(aStart, aEnd).some((r) => (r.account & ITERATION_ACCOUNT_BIT) !== 0)) {
        throw new Bvm2Error('InvalidLoop', pc);
      }
    }
    const program = this.accountConstraint(desc.programAccount, inRowLoop(scope));
    if (!program || (program.flags & ACCOUNT_EXECUTABLE) === 0) throw new Bvm2Error('InvalidCpi', cpiIdx);
    if (program.addressIndex === NO_INDEX) {
      t.allProgramsPinned = false;
      t.sets.unpinnedCpiPcs.add(pc);
    } else if (bytesEqual(this.p.pubkeys[program.addressIndex]!, this.selfId)) {
      t.anyCpiIsSelf = true;
      t.sets.selfCpiPcs.add(pc);
    }
    if (hasGroup) t.sets.groupForwardPcs.add(pc);
    let hasVaultSigner = false;
    for (let i = aStart; i < aEnd; i += 1) {
      const rec = this.p.cpiAccounts[i]!;
      const c = this.accountConstraint(rec.account, inRowLoop(scope));
      if (!c) throw new Bvm2Error('InvalidCpiAccount', i);
      if (!authorizeCpiAccountFlagsStaticEx(c.flags, rec.flags, allowVaultSigner)) throw new Bvm2Error('InvalidCpiAccount', i);
      if ((rec.flags & ACCOUNT_SIGNER) !== 0) t.sets.signerDelegationPcs.add(pc);
      if ((rec.flags & ACCOUNT_VAULT_SIGNER) !== 0) hasVaultSigner = true;
      const pair = `${desc.accountGroup}:${rec.account}`;
      if (hasGroup && (rec.flags & (ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER)) !== 0 && !env.guarded.has(pair)) {
        t.noUnscannedGroups = false; // identical to verify.rs: only a strict guard sets the bit
        if (env.guardedLoose.has(pair)) t.sets.allowSignerWritableInvokePcs.add(pc);
        else t.sets.unscannedInvokePcs.add(pc);
      }
    }
    if (allowVaultSigner && !hasVaultSigner) throw new Bvm2Error('InvalidCpi', cpiIdx, 'INVOKE_VAULT_SIGNED requires at least one ACCOUNT_VAULT_SIGNER');
    let maxLen = 0;
    for (let i = sStart; i < sEnd; i += 1) maxLen += this.verifySegment(i, this.p.segments[i]!, env)[0];
    if (maxLen > MAX_CPI_DATA_LEN || desc.maxDataLen !== maxLen) {
      throw new Bvm2Error('InvalidCpi', cpiIdx, `max_data_len ${desc.maxDataLen} != computed ${maxLen}`);
    }
    return maxLen;
  }

  verifyReferences(): void {
    const p = this.p;
    const cpisUsed = new Set<number>();
    const cpiAcctsUsed = new Set<number>();
    const segsUsed = new Set<number>();
    const constsUsed = new Set<number>();
    const pubkeysUsed = new Set<number>();
    for (const c of p.accounts) {
      if (c.addressIndex !== NO_INDEX) pubkeysUsed.add(c.addressIndex);
      if (c.ownerAIndex !== NO_INDEX) pubkeysUsed.add(c.ownerAIndex);
      if (c.ownerBIndex !== NO_INDEX) pubkeysUsed.add(c.ownerBIndex);
    }
    for (let pc = 0; pc < p.code.length; ) {
      const w0 = p.code[pc]!;
      const len = instructionWordLen(w0) ?? 1;
      const w1 = len >= 2 && pc + 1 < p.code.length ? p.code[pc + 1]! : 0;
      const [op, f1, f2, f3] = unpackB4(w0);
      const [w10, w11, w12] = unpackB4(w1);
      if (op === OP_CONST) {
        if (f1 === CONST_U64 || f1 === CONST_I64) constsUsed.add(f3);
        else if (f1 === CONST_PUBKEY) pubkeysUsed.add(f3);
      } else if (op === OP_INVOKE || op === OP_INVOKE_VAULT_SIGNED) {
        cpisUsed.add(f1);
        const d = p.cpis[f1];
        if (d) {
          for (let i = d.accountStart; i < d.accountStart + d.accountLen; i += 1) cpiAcctsUsed.add(i);
          for (let i = d.segmentStart; i < d.segmentStart + d.segmentLen; i += 1) segsUsed.add(i);
        }
      } else if (op === OP_SHA256 || op === OP_EMIT || op === OP_SET_RETURN_DATA) {
        const s = w10 | (w11 << 8);
        for (let i = s; i < s + f2; i += 1) segsUsed.add(i);
      } else if (op === OP_DERIVE_PDA || op === OP_CREATE_PDA) {
        const s = w10 | (w11 << 8);
        for (let i = s; i < s + w12; i += 1) segsUsed.add(i);
      }
      pc += len;
    }
    const firstUnused = (used: Set<number>, n: number) => {
      for (let i = 0; i < n; i += 1) if (!used.has(i)) return i;
      return undefined;
    };
    let i: number | undefined;
    if ((i = firstUnused(cpisUsed, p.cpis.length)) !== undefined) throw new Bvm2Error('InvalidCpi', i, 'CPI descriptor never invoked');
    if ((i = firstUnused(cpiAcctsUsed, p.cpiAccounts.length)) !== undefined) throw new Bvm2Error('InvalidCpiAccount', i, 'CPI account record not covered');
    if ((i = firstUnused(segsUsed, p.segments.length)) !== undefined) throw new Bvm2Error('InvalidDataSegment', i, 'data segment never referenced');
    if ((i = firstUnused(constsUsed, p.constsU64.length)) !== undefined) throw new Bvm2Error('InvalidConst', i, 'u64 constant never referenced');
    if ((i = firstUnused(pubkeysUsed, p.pubkeys.length)) !== undefined) throw new Bvm2Error('InvalidPubkey', i, 'pubkey never referenced');
  }

  run(templateFlags: number, hashCallees: boolean): CapabilityManifest {
    if ((templateFlags & ~TEMPLATE_FLAGS_MASK) !== 0) throw new Bvm2Error('InvalidFlags', 0);
    const h = this.h;
    this.verifyHeaderLimits();
    this.verifyAccounts();
    this.verifyInputs();
    const t = this.tracker;
    const body = this.verifyBlock(0, this.code.length, 'root', 0, new Env(), undefined, true);
    this.currentPc = -1;
    if (t.totalInstructions === 0 || t.totalInstructions > MAX_VM_INSTRUCTIONS) throw new Bvm2Error('TooManyInstructions');
    if ((h.batchStride === 0) !== (t.rowLoops === 0)) throw new Bvm2Error('InvalidBatch', undefined, h.batchStride > 0 ? 'batch declared but no FOREACH' : 'FOREACH without batch');
    if (body.cpis > MAX_EXPANDED_CPIS) throw new Bvm2Error('ExcessiveCpiExpansion', undefined, `${body.cpis} > ${MAX_EXPANDED_CPIS}`);
    const wcCu = staticBaseCu(h.fixedAccountCount, h.batchStride, h.batchMaxIterations) + body.cu;
    if (wcCu > MAX_WORST_CASE_VM_CU) throw new Bvm2Error('ExcessiveComputeUnits', undefined, `${wcCu} > ${MAX_WORST_CASE_VM_CU}`);
    this.verifyReferences();

    let maxCpiAccounts = 0;
    for (const c of this.p.cpis) maxCpiAccounts = Math.max(maxCpiAccounts, c.accountGroup !== NO_INDEX ? MAX_CPI_ACCOUNTS : c.accountLen);
    const fixed = this.p.accounts.slice(0, h.fixedAccountCount);
    const rows = this.p.accounts.slice(h.fixedAccountCount);
    const signers = (xs: AccountConstraint[]) => xs.filter((c) => (c.flags & ACCOUNT_SIGNER) !== 0).length;
    const writables = (xs: AccountConstraint[]) => xs.filter((c) => (c.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) !== 0).length;
    const maxSignerSlots = Math.min(MAX_RUNTIME_ACCOUNTS, signers(fixed) + h.batchMaxIterations * signers(rows));
    const maxWritableSlots = Math.min(MAX_RUNTIME_ACCOUNTS, writables(fixed) + h.batchMaxIterations * writables(rows));
    const callee = computeCalleeSetHash(this.p, hashCallees);
    this.callees = callee.callees;

    const noSignerDelegation = !this.p.cpiAccounts.some((r) => (r.flags & ACCOUNT_SIGNER) !== 0);
    const noDynamicWritable =
      !this.p.accounts.some((c) => (c.flags & ACCOUNT_DYNAMIC_WRITABLE) !== 0) && !this.p.cpis.some((c) => c.accountGroup !== NO_INDEX);
    const strictReadonlyComplete = this.p.accounts.every(
      (c) => (c.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) !== 0 || (c.flags & ACCOUNT_STRICT_READONLY) !== 0,
    );
    const zeroCpi = this.p.cpis.length === 0;
    const noSelfReentry = zeroCpi || (t.allProgramsPinned && !t.anyCpiIsSelf);
    const usesVaultSigning = t.usesVaultSigning || this.p.accounts.some((c) => (c.flags & ACCOUNT_VAULT_SIGNER) !== 0);

    let flags = 0;
    if (t.allProgramsPinned) flags |= CAP_ALL_PROGRAMS_PINNED;
    if (t.allReadsPinned) flags |= CAP_ALL_READS_PINNED;
    if (t.allReadsDiscriminated) flags |= CAP_ALL_READS_DISCRIMINATED;
    if (noSelfReentry) flags |= CAP_NO_SELF_REENTRY;
    if (t.noClockBranch) flags |= CAP_NO_CLOCK_BRANCH;
    if (t.noClock) flags |= CAP_NO_CLOCK;
    if (t.noUnscannedGroups) flags |= CAP_NO_UNSCANNED_GROUPS;
    if (noSignerDelegation) flags |= CAP_NO_SIGNER_DELEGATION;
    if (noDynamicWritable) flags |= CAP_NO_DYNAMIC_WRITABLE;
    if (strictReadonlyComplete) flags |= CAP_STRICT_READONLY_COMPLETE;
    if (zeroCpi) flags |= CAP_ZERO_CPI;
    if ((templateFlags & TEMPLATE_FLAG_IMMUTABLE) !== 0) flags |= CAP_IMMUTABLE;
    if ((flags & CAP_VAULT_ELIGIBLE_REQUIREMENTS) === CAP_VAULT_ELIGIBLE_REQUIREMENTS) flags |= CAP_VAULT_ELIGIBLE;
    if (!t.noUnscannedGroups) flags |= CAP_FORWARDS_UNSCANNED_GROUP;
    if (!noSignerDelegation) flags |= CAP_DELEGATES_SIGNER_TO_CPI;
    if (t.usesIntrospection) flags |= CAP_USES_INTROSPECTION;
    if (!t.noClock) flags |= CAP_USES_CLOCK;
    if (t.usesEmit) flags |= CAP_USES_EMIT;
    if (t.usesReturnData) flags |= CAP_USES_RETURN_DATA;
    if (h.batchStride > 0) flags |= CAP_HAS_BATCH;
    if (h.accountGroupCount > 0) flags |= CAP_HAS_GROUPS;
    if (usesVaultSigning) flags |= CAP_USES_VAULT_SIGNING;
    if (t.usesGrantState) flags |= CAP_USES_GRANT_STATE;
    if (t.usesDutchBounty) flags |= CAP_USES_DUTCH_BOUNTY;

    if ((flags & CAP_VAULT_FEATURE_MASK) !== 0) {
      const missing = checkStrictVaultGate(flags);
      if (missing !== 0) {
        throw new Bvm2Error('VaultPolicyNotEligible', missing, `missing vault eligibility mask 0x${missing.toString(16).padStart(4, '0')}`);
      }
    }

    return {
      capFlags: flags >>> 0,
      worstCaseVmCu: wcCu,
      maxExpandedCpis: body.cpis,
      maxCpiAccounts,
      maxSignerSlots,
      maxWritableSlots,
      pinnedCalleeCount: callee.pinnedCalleeCount,
      reserved: 0,
      maxCpiDataLen: t.maxCpiDataLen,
      calleeSetHash: callee.calleeSetHash,
    };
  }

  callees: Uint8Array[] = [];
}

function toSelfId(id: Uint8Array | string | undefined): Uint8Array {
  if (id === undefined) return decodeAddress(BALLISTA_PROGRAM_ID);
  return typeof id === 'string' ? decodeAddress(id) : id;
}

/**
 * Verifies `BVM2` bytes (or an already-parsed program) and returns the manifest or a structured
 * error. Never throws.
 */
export function verifyProgram(input: Uint8Array | ParsedProgram, options: VerifyOptions = {}): VerifyResult {
  const tracker = new Tracker(false);
  let parsed: ParsedProgram;
  try {
    parsed = input instanceof Uint8Array ? parseProgram(input) : input;
  } catch (e) {
    return { ok: false, error: toErrorInfo(e, undefined), findings: tracker.findings(), callees: [], instructionCount: 0 };
  }
  tracker.usesEmit = (parsed.header.flags & 1) !== 0;
  const v = new Verifier(parsed, toSelfId(options.selfProgramId), tracker);
  try {
    const manifest = v.run(options.templateFlags ?? 0, options.hashCallees ?? true);
    return { ok: true, manifest, parsed, findings: tracker.findings(), callees: v.callees, instructionCount: tracker.totalInstructions };
  } catch (e) {
    return {
      ok: false,
      error: toErrorInfo(e, v.currentPc >= 0 ? v.currentPc : undefined),
      parsed,
      findings: tracker.findings(),
      callees: [],
      instructionCount: tracker.totalInstructions,
    };
  }
}

/** Verifies and returns the manifest, throwing `Bvm2Error` on failure. */
export function verifyOrThrow(input: Uint8Array | ParsedProgram, options: VerifyOptions = {}): CapabilityManifest {
  const res = verifyProgram(input, options);
  if (!res.ok || !res.manifest) {
    const e = res.error!;
    throw new Bvm2Error(e.name as never, e.context, e.message);
  }
  return res.manifest;
}

function toErrorInfo(e: unknown, pc: number | undefined): VerifyErrorInfo {
  if (e instanceof Bvm2Error) {
    const pcCtx = PC_CONTEXT_ERRORS.has(e.errorName) && e.context !== undefined && !(e.errorName === 'InvalidFlags' && pc === undefined) ? e.context : undefined;
    return { name: e.errorName, code: e.code, context: e.context, pc: pcCtx ?? pc, message: e.message };
  }
  const message = e instanceof Error ? e.message : String(e);
  return { name: 'Truncated', code: 6100, pc, message };
}
