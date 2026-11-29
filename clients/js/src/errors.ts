import type { CompiledTemplate, SourceMapEntry } from './compiler.js';
import { BALLISTA_PROGRAM_ADDRESS } from './instructions.js';
import { capabilityFlag } from './wire.js';

/** First runtime error code; kinds follow `RUNTIME_ERROR_NAMES` in order (`6000..=6057`). */
export const RUNTIME_ERROR_BASE = 6000;
/** First verifier error code; kinds follow `VERIFIER_ERROR_NAMES` in order (`6100..=6138`). */
export const VERIFIER_ERROR_BASE = 6100;

/** Runtime failures raised by the program, in code order (`6000..=6057`). Shared with Rust via `fixtures/`. */
export const RUNTIME_ERROR_NAMES = [
  'InvalidInstructionData',
  'InvalidTemplateAccount',
  'InvalidTemplateProgram',
  'TemplateNotUploading',
  'TemplateNotFinalized',
  'TemplateImmutable',
  'InvalidCreator',
  'InvalidChunkOffset',
  'HashMismatch',
  'CapabilityMismatch',
  'InvalidRunInputs',
  'InvalidRuntimeAccount',
  'InvalidAccountRange',
  'InvalidRegister',
  'TypeMismatch',
  'InvalidBoolData',
  'ArithmeticOverflow',
  'DivisionByZero',
  'RequirementFailed',
  'CpiDataTooLarge',
  'InvalidPdaDerivation',
  'MissingReturnData',
  'ReturnDataMismatch',
  'AccountConstraintFailed',
  'CpiAccountLimitExceeded',
  'LoopCountExceeded',
  'InstructionOutOfRange',
  'BytesOutOfRange',
  'WritableAccountBytesRead',
  'StrictReadonlyViolation',
  'SignerGroupViolation',
  'InvalidPostCondition',
  'PostConditionFailed',
  'AccountNotWritable',
  'InvalidGrantAccount',
  'InvalidGrantOwner',
  'InvalidGrantDelegate',
  'GrantRevoked',
  'GrantExpired',
  'GrantNotReady',
  'GrantExhausted',
  'GrantNotExpired',
  'InvalidRentRecipient',
  'BoundParamsHashMismatch',
  'TemplateNotVaultEligible',
  'GrantRequired',
  'InvalidVaultAccount',
  'SelfReentryForbidden',
  'BoundParamsOutOfRange',
  'GrantStateOutOfBounds',
  'InvalidDutchBounty',
  'GrantTemplateMismatch',
  'InvalidFeeConfig',
  'FeeConfigAlreadyInitialized',
  'InvalidFeeAuthority',
  'FeeConfigFrozen',
  'FeeExceedsCap',
  'InvalidFeeTreasury',
] as const;

/** Verifier failures raised at create, finalize, and runInline, in code order (`6100..=6138`). */
export const VERIFIER_ERROR_NAMES = [
  'Truncated',
  'PayloadTooLarge',
  'InvalidMagic',
  'UnsupportedVersion',
  'InvalidReservedBytes',
  'SectionLengthMismatch',
  'CountOverflow',
  'TooManyAccounts',
  'TooManyInputs',
  'TooManyRegisters',
  'TooManyInstructions',
  'InvalidBatch',
  'InvalidAccountConstraint',
  'InvalidInput',
  'InvalidInstruction',
  'InvalidCpi',
  'InvalidCpiAccount',
  'InvalidDataSegment',
  'InvalidConst',
  'InvalidPubkey',
  'InvalidRegister',
  'RegisterNotInitialized',
  'TypeMismatch',
  'InvalidBlobRange',
  'ExcessiveCpiExpansion',
  'ExcessiveComputeUnits',
  'InvalidFlags',
  'InvalidCarry',
  'ReadOutOfBounds',
  'TooManyCpiAccounts',
  'InvalidReturnData',
  'InvalidMinIterations',
  'TooManyAccountGroups',
  'InvalidLoop',
  'InvalidBranch',
  'InvalidOutput',
  'InvalidIntrospection',
  'InvalidAccountGroup',
  'VaultPolicyNotEligible',
] as const;

const VAULT_ELIGIBILITY_CAP_LABELS: readonly (readonly [number, string])[] = [
  [capabilityFlag.allProgramsPinned, 'CAP_ALL_PROGRAMS_PINNED'],
  [capabilityFlag.allReadsPinned, 'CAP_ALL_READS_PINNED'],
  [capabilityFlag.noSelfReentry, 'CAP_NO_SELF_REENTRY'],
  [capabilityFlag.noClockBranch, 'CAP_NO_CLOCK_BRANCH'],
  [capabilityFlag.noUnscannedGroups, 'CAP_NO_UNSCANNED_GROUPS'],
  [capabilityFlag.immutable, 'CAP_IMMUTABLE'],
];

/** Decodes the 16-bit `missing_mask` context of `VaultPolicyNotEligible` (`6138`) into human-readable capability names. */
export function decodeMissingVaultCapabilities(missingMask: number): string[] {
  const names: string[] = [];
  let knownBits = 0;
  for (const [bit, label] of VAULT_ELIGIBILITY_CAP_LABELS) {
    knownBits |= bit;
    if ((missingMask & bit) !== 0) names.push(label);
  }
  const unknown = missingMask & ~knownBits & 0xffff;
  if (unknown !== 0) names.push(`0x${unknown.toString(16)}`);
  return names;
}

export type RuntimeErrorName = (typeof RUNTIME_ERROR_NAMES)[number];
export type VerifierErrorName = (typeof VERIFIER_ERROR_NAMES)[number];

export interface DecodedBallistaError {
  /** The raw custom error code. */
  code: number;
  /** The low 16 bits: the error kind. */
  kind: number;
  name: RuntimeErrorName | VerifierErrorName;
  /** The high 16 bits: word PC, account index, input index, CPI account count, post-condition index, or verifier context. */
  context: number;
  source: 'runtime' | 'verifier';
}

export interface FailedInvocation {
  program: string;
  height: number;
  invocation: number;
}

/**
 * Splits a Ballista custom error code into kind and context. Accepts a `bigint`, as Kit's RPC
 * returns a simulation's `Custom` code. Returns `undefined` for codes outside Ballista's ranges.
 */
export function decodeBallistaError(code: number | bigint): DecodedBallistaError | undefined {
  const value = typeof code === 'bigint' ? (code >= 0n && code <= 0xffff_ffffn ? Number(code) : -1) : code;
  if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) return undefined;
  const kind = value & 0xffff;
  const context = value >>> 16;
  if (kind >= RUNTIME_ERROR_BASE && kind < RUNTIME_ERROR_BASE + RUNTIME_ERROR_NAMES.length) {
    return { code: value, kind, name: RUNTIME_ERROR_NAMES[kind - RUNTIME_ERROR_BASE]!, context, source: 'runtime' };
  }
  if (kind >= VERIFIER_ERROR_BASE && kind < VERIFIER_ERROR_BASE + VERIFIER_ERROR_NAMES.length) {
    return { code: value, kind, name: VERIFIER_ERROR_NAMES[kind - VERIFIER_ERROR_BASE]!, context, source: 'verifier' };
  }
  return undefined;
}

const INVOKE_LINE = /^Program ([1-9A-HJ-NP-Za-km-z]{32,44}) invoke \[(\d+)\]$/;
const SUCCESS_LINE = /^Program ([1-9A-HJ-NP-Za-km-z]{32,44}) success$/;
const FAILED_LINE = /^Program ([1-9A-HJ-NP-Za-km-z]{32,44}) failed: /;

/**
 * The invocation whose failure ended a transaction, tracking stack `height` and `invocation` number
 * so nested Ballista calls can be distinguished from top-level calls (`F9`).
 */
export function failedInvocation(logs: readonly string[]): FailedInvocation | undefined {
  const stack: { program: string; height: number; invocation: number }[] = [];
  let invocations = 0;
  for (const line of logs) {
    const invoke = INVOKE_LINE.exec(line);
    if (invoke) {
      stack.push({ program: invoke[1]!, height: Number(invoke[2]), invocation: invocations });
      invocations += 1;
      continue;
    }
    const success = SUCCESS_LINE.exec(line);
    if (success) {
      if (stack.at(-1)?.program === success[1]) stack.pop();
      continue;
    }
    const failed = FAILED_LINE.exec(line);
    if (failed) {
      const top = stack.at(-1);
      if (top && top.program === failed[1]) {
        return { program: top.program, height: top.height, invocation: top.invocation };
      }
      return { program: failed[1]!, height: Math.max(1, stack.length), invocation: Math.max(0, invocations - 1) };
    }
  }
  return undefined;
}

/** The program whose failure ended a transaction, named by its first `Program <address> failed:` log line. */
export function failedProgram(logs: readonly string[]): string | undefined {
  return failedInvocation(logs)?.program;
}

/** Decodes `code` as Ballista's only when the logs show that Ballista is the program that failed. */
export function decodeBallistaFailure(
  code: number | bigint,
  logs: readonly string[],
  programAddress: string = BALLISTA_PROGRAM_ADDRESS,
): DecodedBallistaError | undefined {
  return failedProgram(logs) === programAddress ? decodeBallistaError(code) : undefined;
}

export interface RunErrorExplanation {
  error: DecodedBallistaError;
  /** The authoring step that emitted the failing instruction, when the context is a word PC. */
  step?: SourceMapEntry;
  /** The runtime account that failed validation, when the context is an account index. */
  account?: { index: number; name: string; row?: number };
  /** The input that failed to decode, when the context is an input index. */
  input?: string;
  /** Batch row index when a row input failed to decode. */
  row?: number;
  /** Post-condition index (`0..15`), when a caller-attached post-condition failed or was invalid. */
  postCondition?: number;
  /** Human-readable missing capabilities when `error.name === 'VaultPolicyNotEligible'`. */
  missingCapabilities?: string[];
  /** Set when the failure originated in a deeper nested Ballista invocation (`height > expectedHeight`). */
  nestedHeight?: number;
  message: string;
}

/** Options controlling log attribution in `explainRunError`. */
export interface ExplainRunErrorOptions {
  /** The failed transaction's logs. With them, a code is explained only if Ballista failed. */
  logs?: readonly string[];
  /** The Ballista deployment to expect in the logs. Defaults to `BALLISTA_PROGRAM_ADDRESS`. */
  programAddress?: string;
  /** Expected invocation height for this compiled template (default `1`). Deeper Ballista failures are not attributed to this template's source map. */
  expectedHeight?: number;
}

const NON_PC_RUNTIME_ERRORS = new Set<RuntimeErrorName>([
  'InvalidInstructionData',
  'InvalidTemplateAccount',
  'TemplateNotUploading',
  'TemplateNotFinalized',
  'TemplateImmutable',
  'InvalidCreator',
  'InvalidChunkOffset',
  'HashMismatch',
  'CapabilityMismatch',
  'AccountNotWritable',
  'InvalidGrantAccount',
  'InvalidGrantOwner',
  'InvalidGrantDelegate',
  'GrantRevoked',
  'GrantExpired',
  'GrantNotReady',
  'GrantExhausted',
  'GrantNotExpired',
  'InvalidRentRecipient',
  'BoundParamsHashMismatch',
  'TemplateNotVaultEligible',
  'InvalidVaultAccount',
  'SelfReentryForbidden',
  'GrantTemplateMismatch',
  'InvalidFeeConfig',
  'FeeConfigAlreadyInitialized',
  'InvalidFeeAuthority',
  'FeeConfigFrozen',
  'FeeExceedsCap',
  'InvalidFeeTreasury',
]);

/**
 * Maps a failed run's custom error code back to the template that produced it: the step for VM
 * failures, the account for constraint failures, the fixed/row input for decoding failures, the CPI
 * account total for `CpiAccountLimitExceeded`, or the post-condition index for trailer failures.
 *
 * When `options.logs` is supplied and a deeper nested Ballista invocation failed (`height >
 * expectedHeight`), the error is NOT attributed to this outer template's `sourceMap`.
 */
export function explainRunError(
  code: number | bigint,
  compiled: CompiledTemplate,
  options: ExplainRunErrorOptions = {},
): RunErrorExplanation | undefined {
  const expectedProgram = options.programAddress ?? BALLISTA_PROGRAM_ADDRESS;
  const expectedHeight = options.expectedHeight ?? 1;

  let failed: FailedInvocation | undefined;
  if (options.logs) {
    failed = failedInvocation(options.logs);
    if (!failed || failed.program !== expectedProgram) return undefined;
  }

  const error = decodeBallistaError(code);
  if (!error) return undefined;

  if (failed && failed.height > expectedHeight) {
    return {
      error,
      nestedHeight: failed.height,
      message: `${error.name} in nested Ballista invocation at height ${failed.height} (context ${error.context})`,
    };
  }

  if (error.source === 'verifier') {
    if (error.name === 'VaultPolicyNotEligible') {
      const missingCapabilities = decodeMissingVaultCapabilities(error.context);
      const maskHex = `0x${error.context.toString(16).padStart(4, '0')}`;
      return {
        error,
        missingCapabilities,
        message:
          missingCapabilities.length > 0
            ? `${error.name}: missing ${missingCapabilities.join(', ')} (mask ${maskHex})`
            : `${error.name} (verifier context 0)`,
      };
    }
    return { error, message: `${error.name} (verifier context ${error.context})` };
  }

  switch (error.name) {
    case 'InvalidRunInputs': {
      if (error.context === 0xffff) {
        return { error, message: `${error.name}: malformed group prefix, trailing input bytes, or input overflow` };
      }
      if (error.context < compiled.inputOrder.length) {
        const input = compiled.inputOrder[error.context]!;
        return { error, input, message: `${error.name}: input ${input} could not be decoded` };
      }
      const rowCount = compiled.rowInputOrder.length;
      if (rowCount > 0) {
        const offset = error.context - compiled.inputOrder.length;
        const row = Math.floor(offset / rowCount);
        const input = compiled.rowInputOrder[offset % rowCount]!;
        return { error, input, row, message: `${error.name}: row input ${input} in row ${row} could not be decoded` };
      }
      return { error, message: `${error.name}: unexpected trailing input bytes` };
    }
    case 'InvalidAccountRange':
      return { error, message: `${error.name}: ${error.context} runtime accounts or iterations were supplied` };
    case 'AccountConstraintFailed': {
      const account = runtimeAccountName(compiled, error.context);
      const where = account.row === undefined ? account.name : `${account.name} in row ${account.row}`;
      return { error, account, message: `${error.name}: account ${where} does not satisfy its constraint` };
    }
    case 'CpiAccountLimitExceeded':
      return { error, message: `${error.name}: CPI attempted to pass ${error.context} accounts (maximum is 64)` };
    case 'InvalidPostCondition':
      if (error.context === 0xffff) {
        return { error, message: `${error.name}: malformed post-condition trailer` };
      }
      return {
        error,
        postCondition: error.context,
        message: `${error.name}: post-condition #${error.context} is invalid`,
      };
    case 'PostConditionFailed':
      return {
        error,
        postCondition: error.context,
        message: `${error.name}: post-condition #${error.context} failed`,
      };
    case 'GrantRequired': {
      if (error.context === 0) {
        return { error, message: `${error.name}: vault or grant template requires RunAsGrant` };
      }
      const step = compiled.sourceMap.find((entry) => entry.pc === error.context);
      const where = step ? ` at ${step.path}${step.label ? ` (${step.label})` : ''}` : ` at instruction ${error.context}`;
      return { error, ...(step ? { step } : {}), message: `${error.name}${where}` };
    }
    default: {
      if (NON_PC_RUNTIME_ERRORS.has(error.name as RuntimeErrorName)) {
        return { error, message: error.name };
      }
      const step = compiled.sourceMap.find((entry) => entry.pc === error.context);
      const where = step ? ` at ${step.path}${step.label ? ` (${step.label})` : ''}` : ` at instruction ${error.context}`;
      return { error, ...(step ? { step } : {}), message: `${error.name}${where}` };
    }
  }
}

function runtimeAccountName(compiled: CompiledTemplate, index: number): { index: number; name: string; row?: number } {
  const fixed = compiled.fixedAccountOrder;
  if (index < fixed.length) return { index, name: fixed[index]! };
  const stride = compiled.batchAccountOrder.length;
  if (stride === 0) return { index, name: `account[${index}]` };
  const offset = index - fixed.length;
  return { index, name: compiled.batchAccountOrder[offset % stride]!, row: Math.floor(offset / stride) };
}
