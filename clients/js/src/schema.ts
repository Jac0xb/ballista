import * as z from 'zod';

import {
  MAX_ACCOUNT_GROUPS,
  MAX_BATCH_STRIDE,
  MAX_BOUND_PARAMS_BYTES,
  MAX_DISC_LEN,
  MAX_GRANT_STATE_LENGTH,
  MAX_IF_DEPTH,
  MAX_INPUTS,
  MAX_INPUT_VALUES,
  MAX_LOOPS,
  MAX_PDA_SEEDS,
  MAX_RETURN_DATA_LENGTH,
  MAX_ROW_INPUTS,
  MAX_RUNTIME_ACCOUNTS,
} from './wire.js';

const identifier = z.string().regex(/^[A-Za-z_][A-Za-z0-9_]*$/);
const u16 = z.number().int().min(0).max(0xffff);
const u32 = z.number().int().min(0).max(0xffff_ffff);
const bytes32 = z.instanceof(Uint8Array).refine((value) => value.length === 32, {
  error: 'Expected 32 bytes',
});
const label = z.string().min(1).max(64).optional();
/** A byte read's length: 1 to 1,024, the limit on every `bytes` value. */
const byteReadLength = z.number().int().min(1).max(MAX_RETURN_DATA_LENGTH);
const sliceLength = z.number().int().min(0).max(MAX_RETURN_DATA_LENGTH);
const bigintLike = z
  .union([z.bigint(), z.number().int().safe()])
  .transform((value) => BigInt(value));
const rangedBigint = (minimum: bigint, maximum: bigint) =>
  bigintLike.refine((value) => value >= minimum && value <= maximum, {
    error: `Expected an integer from ${minimum} to ${maximum}`,
  });

export const ValueTypeSchema = z.enum(['bool', 'u64', 'i64', 'u128', 'i128', 'pubkey', 'bytes']);
export type ValueType = z.infer<typeof ValueTypeSchema>;

/** Scalar widths a template can read from account data, bytes slices, or instruction data. */
export const ReadTypeSchema = z.enum(['bool', 'u8', 'u16', 'u32', 'i32', 'u64', 'i64', 'u128', 'i128', 'pubkey']);
export type ReadType = z.infer<typeof ReadTypeSchema>;

/** Bytes each scalar read type occupies. Frozen, because bounds checks depend on these widths. */
export const readWidth: Readonly<Record<ReadType, number>> = Object.freeze({
  bool: 1,
  u8: 1,
  u16: 2,
  u32: 4,
  i32: 4,
  u64: 8,
  i64: 8,
  u128: 16,
  i128: 16,
  pubkey: 32,
});

export const InputSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('bool') }).strict(),
  z.object({ type: z.literal('u8') }).strict(),
  z.object({ type: z.literal('u16') }).strict(),
  z.object({ type: z.literal('u32') }).strict(),
  z.object({ type: z.literal('i32') }).strict(),
  z.object({ type: z.literal('u64') }).strict(),
  z.object({ type: z.literal('i64') }).strict(),
  z.object({ type: z.literal('u128') }).strict(),
  z.object({ type: z.literal('pubkey') }).strict(),
  z.object({ type: z.literal('bytes'), maxLength: z.number().int().min(1).max(MAX_RETURN_DATA_LENGTH) }).strict(),
]);
export type InputDefinition = z.infer<typeof InputSchema>;

export const LiteralSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('bool'), value: z.boolean() }).strict(),
  z.object({ type: z.literal('u64'), value: rangedBigint(0n, (1n << 64n) - 1n) }).strict(),
  z.object({ type: z.literal('i64'), value: rangedBigint(-(1n << 63n), (1n << 63n) - 1n) }).strict(),
  z.object({ type: z.literal('u128'), value: rangedBigint(0n, (1n << 128n) - 1n) }).strict(),
  z.object({ type: z.literal('i128'), value: rangedBigint(-(1n << 127n), (1n << 127n) - 1n) }).strict(),
  z.object({ type: z.literal('pubkey'), value: bytes32 }).strict(),
  z
    .object({
      type: z.literal('bytes'),
      value: z.instanceof(Uint8Array).refine((value) => value.length <= MAX_RETURN_DATA_LENGTH),
    })
    .strict(),
]);
export type Literal = z.infer<typeof LiteralSchema>;

export type AccountReference =
  | { kind: 'account'; name: string }
  | { kind: 'iterationAccount'; name: string };

export const AccountReferenceSchema: z.ZodType<AccountReference> = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('account'), name: identifier }).strict(),
  z.object({ kind: z.literal('iterationAccount'), name: identifier }).strict(),
]);

const DiscriminatorPinSchema = z.union([
  z
    .instanceof(Uint8Array)
    .refine((value) => value.length >= 1 && value.length <= MAX_DISC_LEN, {
      error: `Discriminator must be 1 to ${MAX_DISC_LEN} bytes`,
    })
    .transform((bytes) => ({ offset: 0, bytes })),
  z
    .object({
      offset: u16.default(0),
      bytes: z
        .instanceof(Uint8Array)
        .refine((value) => value.length >= 1 && value.length <= MAX_DISC_LEN, {
          error: `Discriminator must be 1 to ${MAX_DISC_LEN} bytes`,
        }),
    })
    .strict(),
]);

export const AccountConstraintSchema = z
  .object({
    signer: z.boolean().default(false),
    /** Fixed-only PolicyVault PDA authority slot (`ACCOUNT_VAULT_SIGNER = 1 << 5`), signed via `invokeVaultSigned`. */
    vaultSigner: z.boolean().default(false),
    writable: z.boolean().default(false),
    dynamicWritable: z.boolean().default(false),
    strictReadonly: z.boolean().default(false),
    executable: z.boolean().default(false),
    address: bytes32.optional(),
    owner: bytes32.optional(),
    owners: z
      .array(bytes32)
      .min(1)
      .max(2)
      .refine((owners) => owners.length < 2 || owners[0]!.some((byte, index) => byte !== owners[1]![index]), {
        error: 'Owner list must contain distinct program addresses',
      })
      .optional(),
    minDataLength: u32.default(0),
    discriminator: DiscriminatorPinSchema.optional(),
    /**
     * Opts this account out of the compiler's pin requirements. Programs that are invoked or used
     * to derive PDAs normally need `address`; accounts whose data is read need `owner`/`owners` or
     * `address`. With this flag the template trusts whatever the caller supplies for the account.
     */
    unsafeUnpinned: z.boolean().default(false),
  })
  .strict()
  .superRefine((constraint, ctx) => {
    const mutabilityModes = [constraint.writable, constraint.dynamicWritable, constraint.strictReadonly].filter(Boolean).length;
    if (mutabilityModes > 1) {
      ctx.addIssue({
        code: 'custom',
        message: 'At most one of writable, dynamicWritable, or strictReadonly may be set',
      });
    }
    if (constraint.vaultSigner && constraint.signer) {
      ctx.addIssue({
        code: 'custom',
        message: 'vaultSigner and signer are mutually exclusive',
      });
    }
    if (constraint.vaultSigner && constraint.executable) {
      ctx.addIssue({
        code: 'custom',
        message: 'vaultSigner and executable are mutually exclusive',
      });
    }
    if (constraint.owner !== undefined && constraint.owners !== undefined) {
      ctx.addIssue({
        code: 'custom',
        message: 'Specify either owner or owners, not both',
      });
    }
  });
export type AccountConstraint = z.infer<typeof AccountConstraintSchema>;
export type AccountConstraintInput = z.input<typeof AccountConstraintSchema>;

export type Expression =
  | { kind: 'input'; name: string }
  /** A batch row input of the current iteration; valid inside `forEach` only. */
  | { kind: 'rowInput'; name: string }
  | { kind: 'variable'; name: string }
  | { kind: 'literal'; value: Literal }
  | {
      kind: 'accountField';
      account: AccountReference;
      field: 'key' | 'owner' | 'lamports' | 'dataLength' | 'isEmpty' | 'isWritable';
    }
  | {
      kind: 'accountData';
      account: AccountReference;
      /** A fixed byte offset (u16), or a `u64` expression evaluated at run time. */
      offset: number | Expression;
      type: ReadType;
    }
  | {
      /** Reads a scalar from a `bytes` register at a static u16 or dynamic `u64` offset. */
      kind: 'readBytes';
      value: Expression;
      offset: number | Expression;
      type: ReadType;
    }
  | {
      /** Zero-copy sub-slice of a `bytes` register with static or dynamic offset and length. */
      kind: 'sliceBytes';
      value: Expression;
      offset: number | Expression;
      length: number | Expression;
    }
  | {
      /** Shorthand that captures the last invoked program's return data and reads a scalar. */
      kind: 'returnData';
      offset: number;
      type: ReadType;
    }
  | { kind: 'clock'; field: 'slot' | 'unixTimestamp' | 'epoch' }
  | { kind: 'loopIndex' }
  | { kind: 'accountGroupLength'; group: string }
  | { kind: 'pda'; program: AccountReference; seeds: Expression[]; bump?: Expression }
  | { kind: 'sha256'; parts: DataPart[] }
  | { kind: 'verifyMerkle'; leaf: Expression; root: Expression; proof: Expression; mode?: 'sorted' | 'positional' }
  | {
      kind: 'binary';
      op:
        | 'add'
        | 'subtract'
        | 'multiply'
        | 'divide'
        | 'min'
        | 'max'
        | 'equal'
        | 'notEqual'
        | 'lessThan'
        | 'lessThanOrEqual'
        | 'greaterThan'
        | 'greaterThanOrEqual'
        | 'and'
        | 'or'
        | 'remainder'
        | 'shiftLeft'
        | 'shiftRight'
        | 'bitAnd'
        | 'bitOr'
        | 'bitXor';
      left: Expression;
      right: Expression;
    }
  | {
      /** `left × right ÷ divisor` with the product computed exactly. */
      kind: 'multiplyDivide';
      left: Expression;
      right: Expression;
      divisor: Expression;
      rounding: 'down' | 'up';
    }
  | { kind: 'powerOfTen'; exponent: Expression; type?: 'u128' | 'u64' }
  | { kind: 'signedDelta'; after: Expression; before: Expression; target?: 'i64' | 'i128' }
  | { kind: 'neg'; value: Expression }
  | { kind: 'abs'; value: Expression }
  | { kind: 'not'; value: Expression }
  | { kind: 'select'; condition: Expression; ifTrue: Expression; ifFalse: Expression }
  | { kind: 'cast'; to: 'u64' | 'i64' | 'u128' | 'i128'; value: Expression }
  | { kind: 'instructionCount'; sysvar: AccountReference }
  | { kind: 'currentInstructionIndex'; sysvar: AccountReference }
  | {
      kind: 'instruction';
      sysvar: AccountReference;
      index: Expression;
      field: 'program' | 'accountCount' | 'dataLength';
    }
  | {
      kind: 'instructionAccount';
      sysvar: AccountReference;
      index: Expression;
      position: Expression;
      field: 'key' | 'flags';
    }
  | {
      kind: 'instructionData';
      sysvar: AccountReference;
      index: Expression;
      offset: Expression;
      type: ReadType;
    }
  | {
      kind: 'instructionDataBytes';
      sysvar: AccountReference;
      index: Expression;
      offset: Expression;
      length: number | Expression;
    }
  | {
      kind: 'accountDataBytes';
      account: AccountReference;
      offset: number | Expression;
      length: number | Expression;
    }
  | { kind: 'bytesLength'; value: Expression }
  | {
      kind: 'grantMeta';
      field: 'owner' | 'delegate' | 'caller' | 'readySlot' | 'expiryTs' | 'runsUsed' | 'maxRuns';
    }
  | {
      kind: 'readBoundParam';
      offset: number | Expression;
      type: ReadType;
    }
  | {
      kind: 'readBoundParamBytes';
      offset: number | Expression;
      length: number | Expression;
    }
  | {
      kind: 'readGrantState';
      offset: number;
      type: ReadType;
    }
  | {
      kind: 'dutchBounty';
      min: Expression;
      max: Expression;
      duration: Expression;
      readySlot?: Expression;
    };

export type DataPart =
  | { kind: 'literal'; bytes: Uint8Array }
  | {
      kind: 'encoded';
      encoding: 'u8' | 'u16' | 'u32' | 'i32' | 'u64' | 'i64' | 'u128' | 'i128' | 'pubkey' | 'bool' | 'bytes';
      value: Expression;
    };

export const DataPartSchema: z.ZodType<DataPart> = z.lazy(() =>
  z.discriminatedUnion('kind', [
    z.object({ kind: z.literal('literal'), bytes: z.instanceof(Uint8Array) }).strict(),
    z
      .object({
        kind: z.literal('encoded'),
        encoding: z.enum(['u8', 'u16', 'u32', 'i32', 'u64', 'i64', 'u128', 'i128', 'pubkey', 'bool', 'bytes']),
        value: ExpressionSchema,
      })
      .strict(),
  ]),
);

export const ExpressionSchema: z.ZodType<Expression> = z.lazy(() =>
  z.discriminatedUnion('kind', [
    z.object({ kind: z.literal('input'), name: identifier }).strict(),
    z.object({ kind: z.literal('rowInput'), name: identifier }).strict(),
    z.object({ kind: z.literal('variable'), name: identifier }).strict(),
    z.object({ kind: z.literal('literal'), value: LiteralSchema }).strict(),
    z
      .object({
        kind: z.literal('accountField'),
        account: AccountReferenceSchema,
        field: z.enum(['key', 'owner', 'lamports', 'dataLength', 'isEmpty', 'isWritable']),
      })
      .strict(),
    z
      .object({
        kind: z.literal('accountData'),
        account: AccountReferenceSchema,
        offset: z.union([u16, ExpressionSchema]),
        type: ReadTypeSchema,
      })
      .strict(),
    z
      .object({
        kind: z.literal('readBytes'),
        value: ExpressionSchema,
        offset: z.union([u16, ExpressionSchema]),
        type: ReadTypeSchema,
      })
      .strict(),
    z
      .object({
        kind: z.literal('sliceBytes'),
        value: ExpressionSchema,
        offset: z.union([u16, ExpressionSchema]),
        length: z.union([sliceLength, ExpressionSchema]),
      })
      .strict(),
    z
      .object({
        kind: z.literal('returnData'),
        offset: u16,
        type: ReadTypeSchema,
      })
      .strict(),
    z.object({ kind: z.literal('clock'), field: z.enum(['slot', 'unixTimestamp', 'epoch']) }).strict(),
    z.object({ kind: z.literal('loopIndex') }).strict(),
    z.object({ kind: z.literal('accountGroupLength'), group: identifier }).strict(),
    z
      .object({
        kind: z.literal('pda'),
        program: AccountReferenceSchema,
        seeds: z.array(ExpressionSchema).min(1).max(MAX_PDA_SEEDS),
        bump: ExpressionSchema.optional(),
      })
      .strict(),
    z
      .object({
        kind: z.literal('sha256'),
        parts: z.array(DataPartSchema).min(1).max(32),
      })
      .strict(),
    z
      .object({
        kind: z.literal('verifyMerkle'),
        leaf: ExpressionSchema,
        root: ExpressionSchema,
        proof: ExpressionSchema,
        mode: z.enum(['sorted', 'positional']).default('sorted'),
      })
      .strict(),
    z
      .object({
        kind: z.literal('binary'),
        op: z.enum([
          'add',
          'subtract',
          'multiply',
          'divide',
          'min',
          'max',
          'equal',
          'notEqual',
          'lessThan',
          'lessThanOrEqual',
          'greaterThan',
          'greaterThanOrEqual',
          'and',
          'or',
          'remainder',
          'shiftLeft',
          'shiftRight',
          'bitAnd',
          'bitOr',
          'bitXor',
        ]),
        left: ExpressionSchema,
        right: ExpressionSchema,
      })
      .strict(),
    z
      .object({
        kind: z.literal('multiplyDivide'),
        left: ExpressionSchema,
        right: ExpressionSchema,
        divisor: ExpressionSchema,
        rounding: z.enum(['down', 'up']),
      })
      .strict(),
    z
      .object({
        kind: z.literal('powerOfTen'),
        exponent: ExpressionSchema,
        type: z.enum(['u128', 'u64']).default('u128'),
      })
      .strict(),
    z
      .object({
        kind: z.literal('signedDelta'),
        after: ExpressionSchema,
        before: ExpressionSchema,
        target: z.enum(['i64', 'i128']).optional(),
      })
      .strict(),
    z.object({ kind: z.literal('neg'), value: ExpressionSchema }).strict(),
    z.object({ kind: z.literal('abs'), value: ExpressionSchema }).strict(),
    z.object({ kind: z.literal('not'), value: ExpressionSchema }).strict(),
    z
      .object({
        kind: z.literal('select'),
        condition: ExpressionSchema,
        ifTrue: ExpressionSchema,
        ifFalse: ExpressionSchema,
      })
      .strict(),
    z
      .object({
        kind: z.literal('cast'),
        to: z.enum(['u64', 'i64', 'u128', 'i128']),
        value: ExpressionSchema,
      })
      .strict(),
    z.object({ kind: z.literal('instructionCount'), sysvar: AccountReferenceSchema }).strict(),
    z.object({ kind: z.literal('currentInstructionIndex'), sysvar: AccountReferenceSchema }).strict(),
    z
      .object({
        kind: z.literal('instruction'),
        sysvar: AccountReferenceSchema,
        index: ExpressionSchema,
        field: z.enum(['program', 'accountCount', 'dataLength']),
      })
      .strict(),
    z
      .object({
        kind: z.literal('instructionAccount'),
        sysvar: AccountReferenceSchema,
        index: ExpressionSchema,
        position: ExpressionSchema,
        field: z.enum(['key', 'flags']),
      })
      .strict(),
    z
      .object({
        kind: z.literal('instructionData'),
        sysvar: AccountReferenceSchema,
        index: ExpressionSchema,
        offset: ExpressionSchema,
        type: ReadTypeSchema,
      })
      .strict(),
    z
      .object({
        kind: z.literal('instructionDataBytes'),
        sysvar: AccountReferenceSchema,
        index: ExpressionSchema,
        offset: ExpressionSchema,
        length: z.union([byteReadLength, ExpressionSchema]),
      })
      .strict(),
    z
      .object({
        kind: z.literal('accountDataBytes'),
        account: AccountReferenceSchema,
        offset: z.union([u16, ExpressionSchema]),
        length: z.union([byteReadLength, ExpressionSchema]),
      })
      .strict(),
    z.object({ kind: z.literal('bytesLength'), value: ExpressionSchema }).strict(),
    z
      .object({
        kind: z.literal('grantMeta'),
        field: z.enum(['owner', 'delegate', 'caller', 'readySlot', 'expiryTs', 'runsUsed', 'maxRuns']),
      })
      .strict(),
    z
      .object({
        kind: z.literal('readBoundParam'),
        offset: z.union([z.number().int().min(0).max(MAX_BOUND_PARAMS_BYTES), ExpressionSchema]),
        type: ReadTypeSchema,
      })
      .strict(),
    z
      .object({
        kind: z.literal('readBoundParamBytes'),
        offset: z.union([z.number().int().min(0).max(MAX_BOUND_PARAMS_BYTES), ExpressionSchema]),
        length: z.union([z.number().int().min(1).max(MAX_BOUND_PARAMS_BYTES), ExpressionSchema]),
      })
      .strict(),
    z
      .object({
        kind: z.literal('readGrantState'),
        offset: z.number().int().min(0).max(MAX_GRANT_STATE_LENGTH - 1),
        type: ReadTypeSchema,
      })
      .strict(),
    z
      .object({
        kind: z.literal('dutchBounty'),
        min: ExpressionSchema,
        max: ExpressionSchema,
        duration: ExpressionSchema,
        readySlot: ExpressionSchema.optional(),
      })
      .strict(),
  ]),
);

export interface InvokeAccountInput {
  account: AccountReference;
  signer?: boolean;
  vaultSigner?: boolean;
  writable?: boolean;
  dynamicWritable?: boolean;
}

export const InvokeAccountSchema = z
  .object({
    account: AccountReferenceSchema,
    signer: z.boolean().default(false),
    vaultSigner: z.boolean().default(false),
    writable: z.boolean().default(false),
    dynamicWritable: z.boolean().default(false),
  })
  .strict()
  .refine((entry) => !(entry.writable && entry.dynamicWritable), {
    error: 'CPI account cannot set both writable and dynamicWritable',
  })
  .refine((entry) => !(entry.signer && entry.vaultSigner), {
    error: 'CPI account cannot set both signer and vaultSigner',
  });

/** Reusable compile-time template fragment (inlined with zero extra SVM CPI frames). */
export interface TemplateModule {
  readonly inputs: Record<string, InputDefinition>;
  readonly accounts: Record<string, AccountConstraint>;
  readonly accountGroups: readonly string[];
  readonly steps: readonly Step[];
  readonly exports: readonly string[];
}

export interface InlineModuleOptions {
  /** Prefix added to unbound module accounts, inputs, groups, internal variables, and labels. */
  prefix?: string;
  /** Maps module account names to host account names (fixed or iteration). */
  bindAccounts?: Readonly<Record<string, string | AccountReference>>;
  /** Maps module input names to host input names or arbitrary host expressions. */
  bindInputs?: Readonly<Record<string, string | Expression>>;
  /** Maps module account-group names to host account-group names. */
  bindGroups?: Readonly<Record<string, string>>;
  /** Maps module exported variable names to host variable names. */
  bindExports?: Readonly<Record<string, string>>;
  /** Whether to prefix step labels with `${prefix}:` when `prefix` is provided. Default `true`. */
  prefixLabels?: boolean;
}

export type Step =
  | { kind: 'require'; condition: Expression; label?: string }
  | { kind: 'let'; name: string; value: Expression; label?: string }
  | {
      /** Reassigns a carried variable inside a loop or an outer variable inside an `if`/`else`. */
      kind: 'assign';
      name: string;
      value: Expression;
      label?: string;
    }
  | {
      kind: 'if';
      condition: Expression;
      then: Step[];
      else?: Step[];
      label?: string;
    }
  | {
      kind: 'breakIf';
      condition: Expression;
      label?: string;
    }
  | {
      kind: 'revalidateAccount';
      account: AccountReference;
      label?: string;
    }
  | {
      kind: 'captureReturnData';
      name: string;
      expectedProgram?: AccountReference;
      label?: string;
    }
  | {
      kind: 'guardSignerGroup';
      group: string;
      signer: AccountReference;
      allowed?: AccountReference[];
      requireSortedUnique?: boolean;
      allowSignerWritable?: boolean;
      label?: string;
    }
  | {
      kind: 'invoke';
      program: AccountReference;
      accounts: InvokeAccountInput[];
      data: DataPart[];
      when?: Expression;
      /** A declared account group whose members follow `accounts` in the CPI. */
      accountGroup?: string;
      /** The program this step is written for; compilation fails if the account pins another. */
      programAddress?: Uint8Array;
      label?: string;
    }
  | {
      kind: 'invokeVaultSigned';
      program: AccountReference;
      accounts: InvokeAccountInput[];
      data: DataPart[];
      when?: Expression;
      /** A declared account group whose members follow `accounts` in the CPI. */
      accountGroup?: string;
      /** The program this step is written for; compilation fails if the account pins another. */
      programAddress?: Uint8Array;
      label?: string;
    }
  | {
      kind: 'writeGrantState';
      offset: number;
      type: ReadType;
      value: Expression;
      label?: string;
    }
  | {
      kind: 'emit';
      parts: DataPart[];
      label?: string;
    }
  | {
      kind: 'setReturnData';
      parts: DataPart[];
      label?: string;
    }
  | {
      kind: 'forEach';
      steps: Step[];
      /** Variables defined before the loop whose values flow across iterations and out of it. */
      carry?: string[];
      label?: string;
    }
  | {
      kind: 'repeat';
      count: Expression;
      /** The most passes the loop may make, 1 to 255. */
      max: number;
      steps: Step[];
      /** Variables defined before the loop whose values flow across passes and out of it. */
      carry?: string[];
      label?: string;
    }
  | {
      /** Compile-time inlining of a `TemplateModule` (expanded before bytecode emission). */
      kind: 'inline';
      module: TemplateModule;
      options?: InlineModuleOptions;
      label?: string;
    };

const InlineModuleStepSchema = z
  .object({
    kind: z.literal('inline'),
    module: z.custom<TemplateModule>(
      (val) => typeof val === 'object' && val !== null && Array.isArray((val as TemplateModule).steps),
      { error: 'Expected a TemplateModule created by defineModule()' },
    ),
    options: z.custom<InlineModuleOptions>((val) => val === undefined || (typeof val === 'object' && val !== null)).optional(),
    label,
  })
  .strict();

export const StepSchema: z.ZodType<Step> = z.lazy(() =>
  z.discriminatedUnion('kind', [
    z.object({ kind: z.literal('require'), condition: ExpressionSchema, label }).strict(),
    z.object({ kind: z.literal('let'), name: identifier, value: ExpressionSchema, label }).strict(),
    z.object({ kind: z.literal('assign'), name: identifier, value: ExpressionSchema, label }).strict(),
    z
      .object({
        kind: z.literal('if'),
        condition: ExpressionSchema,
        then: z.array(StepSchema).min(1).max(256),
        else: z.array(StepSchema).min(1).max(256).optional(),
        label,
      })
      .strict(),
    z.object({ kind: z.literal('breakIf'), condition: ExpressionSchema, label }).strict(),
    z.object({ kind: z.literal('revalidateAccount'), account: AccountReferenceSchema, label }).strict(),
    z
      .object({
        kind: z.literal('captureReturnData'),
        name: identifier,
        expectedProgram: AccountReferenceSchema.optional(),
        label,
      })
      .strict(),
    z
      .object({
        kind: z.literal('guardSignerGroup'),
        group: identifier,
        signer: AccountReferenceSchema,
        allowed: z.array(AccountReferenceSchema).max(MAX_RUNTIME_ACCOUNTS).optional(),
        requireSortedUnique: z.boolean().optional(),
        allowSignerWritable: z.boolean().optional(),
        label,
      })
      .strict(),
    z
      .object({
        kind: z.literal('invoke'),
        program: AccountReferenceSchema,
        accounts: z.array(InvokeAccountSchema).max(64),
        data: z.array(DataPartSchema).max(64),
        when: ExpressionSchema.optional(),
        accountGroup: identifier.optional(),
        programAddress: bytes32.optional(),
        label,
      })
      .strict(),
    z
      .object({
        kind: z.literal('invokeVaultSigned'),
        program: AccountReferenceSchema,
        accounts: z.array(InvokeAccountSchema).max(64),
        data: z.array(DataPartSchema).max(64),
        when: ExpressionSchema.optional(),
        accountGroup: identifier.optional(),
        programAddress: bytes32.optional(),
        label,
      })
      .strict(),
    z
      .object({
        kind: z.literal('writeGrantState'),
        offset: z.number().int().min(0).max(MAX_GRANT_STATE_LENGTH - 1),
        type: ReadTypeSchema,
        value: ExpressionSchema,
        label,
      })
      .strict(),
    z.object({ kind: z.literal('emit'), parts: z.array(DataPartSchema).min(1).max(64), label }).strict(),
    z.object({ kind: z.literal('setReturnData'), parts: z.array(DataPartSchema).min(1).max(64), label }).strict(),
    z
      .object({
        kind: z.literal('forEach'),
        steps: z.array(StepSchema).min(1).max(256),
        carry: z.array(identifier).max(64).optional(),
        label,
      })
      .strict(),
    z
      .object({
        kind: z.literal('repeat'),
        count: ExpressionSchema,
        max: z.number().int().min(1).max(255),
        steps: z.array(StepSchema).min(1).max(256),
        carry: z.array(identifier).max(64).optional(),
        label,
      })
      .strict(),
    InlineModuleStepSchema,
  ]),
);

const namedInputs = z.record(identifier, InputSchema);
const namedAccounts = z.record(identifier, AccountConstraintSchema);

export const TemplateSchema = z
  .object({
    version: z.union([z.literal(1), z.literal(2)]).default(2),
    inputs: namedInputs.default({}),
    accounts: namedAccounts,
    batch: z
      .object({
        maxIterations: z.number().int().min(1).max(MAX_RUNTIME_ACCOUNTS),
        /** Runs with fewer rows than this fail instead of succeeding vacuously. */
        minIterations: z.number().int().min(0).max(MAX_RUNTIME_ACCOUNTS).default(0),
        row: namedAccounts.refine(
          (row) => Object.keys(row).length >= 1 && Object.keys(row).length <= MAX_BATCH_STRIDE,
          { error: `A batch row holds 1 to ${MAX_BATCH_STRIDE} accounts` },
        ),
        /** Inputs carried once per iteration, after the fixed inputs in the run data. */
        rowInputs: namedInputs.default({}).refine((inputs) => Object.keys(inputs).length <= MAX_ROW_INPUTS, {
          error: `A batch row carries at most ${MAX_ROW_INPUTS} inputs`,
        }),
      })
      .strict()
      .refine((batch) => batch.minIterations <= batch.maxIterations, {
        error: 'minIterations cannot exceed maxIterations',
        path: ['minIterations'],
      })
      .optional(),
    /** Emit a `BEV2` data log after every successful run. */
    emitEvent: z.boolean().default(false),
    accountGroups: z
      .array(identifier)
      .max(MAX_ACCOUNT_GROUPS)
      .default([])
      .refine((groups) => new Set(groups).size === groups.length, { error: 'Account group names must be unique' }),
    steps: z.array(StepSchema).min(1).max(512),
  })
  .strict()
  .superRefine((template, context) => {
    const hasInline = hasInlineSteps(template.steps);
    const rowInputCount = Object.keys(template.batch?.rowInputs ?? {}).length;
    if (Object.keys(template.inputs).length + rowInputCount > MAX_INPUTS) {
      context.addIssue({
        code: 'custom',
        message: `Templates support at most ${MAX_INPUTS} inputs including row inputs`,
        path: ['inputs'],
      });
    }
    if (Object.keys(template.inputs).length + rowInputCount * (template.batch?.maxIterations ?? 0) > MAX_INPUT_VALUES) {
      context.addIssue({
        code: 'custom',
        message: `Fixed inputs plus row inputs times the maximum iterations exceed ${MAX_INPUT_VALUES} values`,
        path: ['batch', 'rowInputs'],
      });
    }

    const stride = template.batch ? Object.keys(template.batch.row).length : 0;
    if (template.batch) {
      for (const [rowName, rowConstraint] of Object.entries(template.batch.row)) {
        if (rowConstraint.vaultSigner) {
          context.addIssue({
            code: 'custom',
            message: `vaultSigner is only valid on fixed accounts, not batch row account ${rowName}`,
            path: ['batch', 'row', rowName, 'vaultSigner'],
          });
        }
      }
    }
    if (Object.keys(template.accounts).length + stride * (template.batch?.maxIterations ?? 0) > MAX_RUNTIME_ACCOUNTS) {
      context.addIssue({
        code: 'custom',
        message: `Fixed accounts plus the maximum batch range exceeds ${MAX_RUNTIME_ACCOUNTS} runtime accounts`,
        path: ['accounts'],
      });
    }

    const groupNames = new Set(template.accountGroups);
    let totalLoops = 0;
    let hasForEach = false;

    const walk = (steps: readonly Step[], loopDepth: number, ifDepth: number, path: string) => {
      for (const [index, item] of steps.entries()) {
        if (item.kind === 'inline') continue;
        if (
          (item.kind === 'invoke' || item.kind === 'invokeVaultSigned') &&
          item.accountGroup !== undefined &&
          !hasInline &&
          !groupNames.has(item.accountGroup)
        ) {
          context.addIssue({
            code: 'custom',
            message: `Unknown account group: ${item.accountGroup}`,
            path: [path, index, 'accountGroup'],
          });
        }
        if (item.kind === 'guardSignerGroup' && !hasInline && !groupNames.has(item.group)) {
          context.addIssue({
            code: 'custom',
            message: `Unknown account group: ${item.group}`,
            path: [path, index, 'group'],
          });
        }
        if (item.kind === 'breakIf' && loopDepth === 0) {
          context.addIssue({
            code: 'custom',
            message: 'breakIf is only valid inside a loop',
            path: [path, index],
          });
        }
        if (item.kind === 'assign' && loopDepth === 0 && ifDepth === 0) {
          context.addIssue({
            code: 'custom',
            message: 'assign is only valid inside a loop or if/else block',
            path: [path, index],
          });
        }
        if (item.kind === 'if') {
          if (ifDepth + 1 > MAX_IF_DEPTH) {
            context.addIssue({
              code: 'custom',
              message: `Structured if nesting exceeds maximum depth of ${MAX_IF_DEPTH}`,
              path: [path, index],
            });
          }
          walk(item.then, loopDepth, ifDepth + 1, `${path}.${index}.then`);
          if (item.else) walk(item.else, loopDepth, ifDepth + 1, `${path}.${index}.else`);
        }
        if (item.kind === 'forEach' || item.kind === 'repeat') {
          if (loopDepth > 0) {
            context.addIssue({ code: 'custom', message: 'Nested iteration is not supported', path: [path, index] });
          }
          totalLoops += 1;
          if (item.kind === 'forEach') hasForEach = true;
          if (new Set(item.carry ?? []).size !== (item.carry ?? []).length) {
            context.addIssue({ code: 'custom', message: 'Carried variables must be unique', path: [path, index] });
          }
          walk(item.steps, loopDepth + 1, ifDepth, `${path}.${index}.steps`);
        }
      }
    };
    walk(template.steps, 0, 0, 'steps');

    if (!hasInline && (template.batch === undefined) !== !hasForEach) {
      context.addIssue({
        code: 'custom',
        message: 'A batch schema requires at least one forEach step, and forEach requires a batch schema',
        path: ['steps'],
      });
    }
    if (totalLoops > MAX_LOOPS) {
      context.addIssue({ code: 'custom', message: `A template holds at most ${MAX_LOOPS} loops`, path: ['steps'] });
    }
  });

function hasInlineSteps(steps: readonly Step[]): boolean {
  for (const item of steps) {
    if (item.kind === 'inline') return true;
    if (item.kind === 'if' && (hasInlineSteps(item.then) || (item.else && hasInlineSteps(item.else)))) return true;
    if ((item.kind === 'forEach' || item.kind === 'repeat') && hasInlineSteps(item.steps)) return true;
  }
  return false;
}

export type Template = z.infer<typeof TemplateSchema>;
export type TemplateInput = z.input<typeof TemplateSchema>;

export function defineTemplate(input: TemplateInput): Template {
  return TemplateSchema.parse(input);
}

export const account = {
  fixed: (name: string): AccountReference => AccountReferenceSchema.parse({ kind: 'account', name }),
  iteration: (name: string): AccountReference =>
    AccountReferenceSchema.parse({ kind: 'iterationAccount', name }),
  /** The System program, pinned. */
  systemProgram: (): AccountConstraintInput => ({ executable: true, address: new Uint8Array(32) }),
};

const literal = (value: Literal): Expression => ({ kind: 'literal', value: LiteralSchema.parse(value) });
const binary = (op: Extract<Expression, { kind: 'binary' }>['op']) =>
  (left: Expression, right: Expression): Expression => ({ kind: 'binary', op, left, right });
const u64Operand = (value: number | Expression): Expression =>
  typeof value === 'number' ? literal({ type: 'u64', value: BigInt(value) }) : value;
const instructionField = (field: Extract<Expression, { kind: 'instruction' }>['field']) =>
  (sysvar: AccountReference, index: number | Expression): Expression => ({
    kind: 'instruction',
    sysvar,
    index: u64Operand(index),
    field,
  });
const instructionAccountFlag = (bit: bigint) =>
  (sysvar: AccountReference, index: number | Expression, position: number | Expression): Expression => ({
    kind: 'binary',
    op: 'notEqual',
    left: {
      kind: 'binary',
      op: 'bitAnd',
      left: {
        kind: 'instructionAccount',
        sysvar,
        index: u64Operand(index),
        position: u64Operand(position),
        field: 'flags',
      },
      right: literal({ type: 'u64', value: bit }),
    },
    right: literal({ type: 'u64', value: 0n }),
  });

export const expression = {
  input: (name: string): Expression => ({ kind: 'input', name }),
  rowInput: (name: string): Expression => ({ kind: 'rowInput', name }),
  variable: (name: string): Expression => ({ kind: 'variable', name }),
  snapshot: (name: string): Expression => ({ kind: 'variable', name }),
  bool: (value: boolean): Expression => literal({ type: 'bool', value }),
  u64: (value: bigint | number): Expression => literal({ type: 'u64', value: BigInt(value) }),
  i64: (value: bigint | number): Expression => literal({ type: 'i64', value: BigInt(value) }),
  u128: (value: bigint | number): Expression => literal({ type: 'u128', value: BigInt(value) }),
  i128: (value: bigint | number): Expression => literal({ type: 'i128', value: BigInt(value) }),
  pubkey: (value: Uint8Array): Expression => literal({ type: 'pubkey', value: new Uint8Array(value) }),
  bytes: (value: Uint8Array): Expression => literal({ type: 'bytes', value: new Uint8Array(value) }),
  accountField: (
    accountReference: AccountReference,
    field: Extract<Expression, { kind: 'accountField' }>['field'],
  ): Expression => ({ kind: 'accountField', account: accountReference, field }),
  accountData: (
    accountReference: AccountReference,
    offset: number | Expression,
    type: ReadType,
  ): Expression => ({ kind: 'accountData', account: accountReference, offset, type }),
  readBytes: (value: Expression, offset: number | Expression, type: ReadType): Expression => ({
    kind: 'readBytes',
    value,
    offset,
    type,
  }),
  sliceBytes: (value: Expression, offset: number | Expression, length: number | Expression): Expression => ({
    kind: 'sliceBytes',
    value,
    offset,
    length,
  }),
  returnData: (type: ReadType, offset = 0): Expression => ({ kind: 'returnData', offset, type }),
  clockSlot: (): Expression => ({ kind: 'clock', field: 'slot' }),
  clockUnixTimestamp: (): Expression => ({ kind: 'clock', field: 'unixTimestamp' }),
  clockEpoch: (): Expression => ({ kind: 'clock', field: 'epoch' }),
  loopIndex: (): Expression => ({ kind: 'loopIndex' }),
  accountGroupLength: (group: string): Expression => ({ kind: 'accountGroupLength', group }),
  pda: (program: AccountReference, seeds: Expression[], bump?: Expression): Expression =>
    bump === undefined ? { kind: 'pda', program, seeds } : { kind: 'pda', program, seeds, bump },
  sha256: (parts: DataPart[]): Expression => ({ kind: 'sha256', parts }),
  verifyMerkle: (
    leaf: Expression,
    root: Expression,
    proof: Expression,
    mode: 'sorted' | 'positional' = 'sorted',
  ): Expression => ({ kind: 'verifyMerkle', leaf, root, proof, mode }),
  add: binary('add'),
  subtract: binary('subtract'),
  multiply: binary('multiply'),
  divide: binary('divide'),
  min: binary('min'),
  max: binary('max'),
  remainder: binary('remainder'),
  shiftLeft: binary('shiftLeft'),
  shiftRight: binary('shiftRight'),
  bitAnd: binary('bitAnd'),
  bitOr: binary('bitOr'),
  bitXor: binary('bitXor'),
  multiplyDivide: (
    left: Expression,
    right: Expression,
    divisor: Expression,
    rounding: 'down' | 'up' = 'down',
  ): Expression => ({ kind: 'multiplyDivide', left, right, divisor, rounding }),
  powerOfTen: (exponent: Expression, type: 'u128' | 'u64' = 'u128'): Expression => ({
    kind: 'powerOfTen',
    exponent,
    type,
  }),
  signedDelta: (after: Expression, before: Expression, target?: 'i64' | 'i128'): Expression => ({
    kind: 'signedDelta',
    after,
    before,
    ...(target ? { target } : {}),
  }),
  neg: (value: Expression): Expression => ({ kind: 'neg', value }),
  abs: (value: Expression): Expression => ({ kind: 'abs', value }),
  equal: binary('equal'),
  notEqual: binary('notEqual'),
  lessThan: binary('lessThan'),
  lessThanOrEqual: binary('lessThanOrEqual'),
  greaterThan: binary('greaterThan'),
  greaterThanOrEqual: binary('greaterThanOrEqual'),
  and: binary('and'),
  or: binary('or'),
  not: (value: Expression): Expression => ({ kind: 'not', value }),
  select: (condition: Expression, ifTrue: Expression, ifFalse: Expression): Expression => ({
    kind: 'select',
    condition,
    ifTrue,
    ifFalse,
  }),
  cast: (to: 'u64' | 'i64' | 'u128' | 'i128', value: Expression): Expression => ({ kind: 'cast', to, value }),
  instructionCount: (sysvar: AccountReference): Expression => ({ kind: 'instructionCount', sysvar }),
  currentInstructionIndex: (sysvar: AccountReference): Expression => ({ kind: 'currentInstructionIndex', sysvar }),
  instructionProgram: instructionField('program'),
  instructionAccountCount: instructionField('accountCount'),
  instructionDataLength: instructionField('dataLength'),
  instructionAccount: (
    sysvar: AccountReference,
    index: number | Expression,
    position: number | Expression,
  ): Expression => ({
    kind: 'instructionAccount',
    sysvar,
    index: u64Operand(index),
    position: u64Operand(position),
    field: 'key',
  }),
  instructionAccountFlags: (
    sysvar: AccountReference,
    index: number | Expression,
    position: number | Expression,
  ): Expression => ({
    kind: 'instructionAccount',
    sysvar,
    index: u64Operand(index),
    position: u64Operand(position),
    field: 'flags',
  }),
  instructionAccountIsSigner: instructionAccountFlag(1n),
  instructionAccountIsWritable: instructionAccountFlag(2n),
  instructionData: (
    sysvar: AccountReference,
    index: number | Expression,
    offset: number | Expression,
    type: ReadType,
  ): Expression => ({ kind: 'instructionData', sysvar, index: u64Operand(index), offset: u64Operand(offset), type }),
  instructionDataBytes: (
    sysvar: AccountReference,
    index: number | Expression,
    offset: number | Expression,
    length: number | Expression,
  ): Expression => ({
    kind: 'instructionDataBytes',
    sysvar,
    index: u64Operand(index),
    offset: u64Operand(offset),
    length,
  }),
  accountDataBytes: (
    accountReference: AccountReference,
    offset: number | Expression,
    length: number | Expression,
  ): Expression => ({
    kind: 'accountDataBytes',
    account: accountReference,
    offset,
    length,
  }),
  bytesLength: (value: Expression): Expression => ({ kind: 'bytesLength', value }),
  /** Shorthand for `accountField(account.fixed(name), 'key')`. */
  accountKey: (name: string): Expression => ({ kind: 'accountField', account: { kind: 'account', name }, field: 'key' }),
  /** Reads a typed scalar/pubkey from `RunAsGrant`'s authenticated `bound_params`, or raw bytes when `type === 'bytes'`. */
  readBoundParam: ((
    offset: number | Expression,
    type: ReadType | 'bytes',
    length?: number | Expression,
  ): Expression => {
    if (type === 'bytes') {
      if (length === undefined) {
        throw new TypeError("readBoundParam(..., 'bytes', length) requires a byte length");
      }
      return { kind: 'readBoundParamBytes', offset, length };
    }
    return { kind: 'readBoundParam', offset, type };
  }) as {
    (offset: number | Expression, type: ReadType): Expression;
    (offset: number | Expression, type: 'bytes', length: number | Expression): Expression;
  },
  /** Zero-copy byte slice from `RunAsGrant`'s authenticated `bound_params`. */
  readBoundParamBytes: (offset: number | Expression, length: number | Expression): Expression => ({
    kind: 'readBoundParamBytes',
    offset,
    length,
  }),
  /** Reads a scalar or pubkey from the active `GrantAccount`'s inline `state` buffer (`0..=128 B`). */
  readGrantState: (offset: number, type: ReadType): Expression => ({
    kind: 'readGrantState',
    offset,
    type,
  }),
  /**
   * Computes a linear Dutch-auction bounty (`OP_DUTCH_BOUNTY`) ramping from `min` to `max` over
   * `duration` slots starting at `grant.ready_slot` (default) or an explicit `readySlot` expression.
   */
  dutchBounty: ((
    minOrOptions: Expression | { min: Expression; max: Expression; duration: Expression; readySlot?: Expression },
    max?: Expression,
    duration?: Expression,
    readySlot?: Expression,
  ): Expression => {
    if ('min' in minOrOptions && !('kind' in minOrOptions)) {
      return {
        kind: 'dutchBounty',
        min: minOrOptions.min,
        max: minOrOptions.max,
        duration: minOrOptions.duration,
        ...(minOrOptions.readySlot !== undefined ? { readySlot: minOrOptions.readySlot } : {}),
      };
    }
    return {
      kind: 'dutchBounty',
      min: minOrOptions,
      max: max!,
      duration: duration!,
      ...(readySlot !== undefined ? { readySlot } : {}),
    };
  }) as {
    (options: { min: Expression; max: Expression; duration: Expression; readySlot?: Expression }): Expression;
    (min: Expression, max: Expression, duration: Expression, readySlot?: Expression): Expression;
  },
  /** `grant.owner` (`Pubkey`, `META_GRANT_OWNER = 8`). */
  grantOwner: (): Expression => ({ kind: 'grantMeta', field: 'owner' }),
  /** `grant.delegate` (`Pubkey`, all zeroes if `PUBLIC_DELEGATE`, `META_GRANT_DELEGATE = 9`). */
  grantDelegate: (): Expression => ({ kind: 'grantMeta', field: 'delegate' }),
  /** Active `RunAsGrant` caller (`accounts[3]`, `Pubkey`, `META_GRANT_CALLER = 10`). */
  grantCaller: (): Expression => ({ kind: 'grantMeta', field: 'caller' }),
  /** `grant.ready_slot` (`u64`, `META_GRANT_READY_SLOT = 11`). */
  grantReadySlot: (): Expression => ({ kind: 'grantMeta', field: 'readySlot' }),
  /** `grant.expiry_ts` (`i64`, `META_GRANT_EXPIRY_TS = 12`). */
  grantExpiryTs: (): Expression => ({ kind: 'grantMeta', field: 'expiryTs' }),
  /** `grant.runs_used` before this run's increment (`u64`, `META_GRANT_RUNS_USED = 13`). */
  grantRunsUsed: (): Expression => ({ kind: 'grantMeta', field: 'runsUsed' }),
  /** `grant.max_runs` (`u64`, `0` = unlimited, `META_GRANT_MAX_RUNS = 14`). */
  grantMaxRuns: (): Expression => ({ kind: 'grantMeta', field: 'maxRuns' }),
};

export const data = {
  literal: (bytes: Uint8Array): DataPart => ({ kind: 'literal', bytes }),
  encode: (encoding: Extract<DataPart, { kind: 'encoded' }>['encoding'], value: Expression): DataPart => ({
    kind: 'encoded',
    encoding,
    value,
  }),
};

export const step = {
  require: (condition: Expression, label?: string): Step => ({
    kind: 'require',
    condition,
    ...(label ? { label } : {}),
  }),
  let: (name: string, value: Expression, label?: string): Step => ({
    kind: 'let',
    name,
    value,
    ...(label ? { label } : {}),
  }),
  snapshot: (name: string, value: Expression, label?: string): Step => ({
    kind: 'let',
    name,
    value,
    ...(label ? { label } : {}),
  }),
  assign: (name: string, value: Expression, label?: string): Step => ({
    kind: 'assign',
    name,
    value,
    ...(label ? { label } : {}),
  }),
  if: (
    condition: Expression,
    thenSteps: Step[],
    elseOrOptions?: Step[] | { else?: Step[]; label?: string },
    label?: string,
  ): Step => {
    const elseSteps = Array.isArray(elseOrOptions) ? elseOrOptions : elseOrOptions?.else;
    const resolvedLabel = Array.isArray(elseOrOptions) ? label : (elseOrOptions?.label ?? label);
    return {
      kind: 'if',
      condition,
      then: thenSteps,
      ...(elseSteps && elseSteps.length > 0 ? { else: elseSteps } : {}),
      ...(resolvedLabel ? { label: resolvedLabel } : {}),
    };
  },
  breakIf: (condition: Expression, label?: string): Step => ({
    kind: 'breakIf',
    condition,
    ...(label ? { label } : {}),
  }),
  revalidateAccount: (accountReference: AccountReference, label?: string): Step => ({
    kind: 'revalidateAccount',
    account: accountReference,
    ...(label ? { label } : {}),
  }),
  captureReturnData: (
    name: string,
    options: { expectedProgram?: AccountReference; label?: string } = {},
  ): Step => ({
    kind: 'captureReturnData',
    name,
    ...(options.expectedProgram ? { expectedProgram: options.expectedProgram } : {}),
    ...(options.label ? { label: options.label } : {}),
  }),
  guardSignerGroup: (input: {
    group: string;
    signer: AccountReference;
    allowed?: AccountReference[];
    requireSortedUnique?: boolean;
    allowSignerWritable?: boolean;
    label?: string;
  }): Step => ({
    kind: 'guardSignerGroup',
    group: input.group,
    signer: input.signer,
    ...(input.allowed && input.allowed.length > 0 ? { allowed: input.allowed } : {}),
    ...(input.requireSortedUnique ? { requireSortedUnique: true } : {}),
    ...(input.allowSignerWritable ? { allowSignerWritable: true } : {}),
    ...(input.label ? { label: input.label } : {}),
  }),
  invoke: (input: Omit<Extract<Step, { kind: 'invoke' }>, 'kind'>): Step => ({ kind: 'invoke', ...input }),
  invokeVaultSigned: (input: Omit<Extract<Step, { kind: 'invokeVaultSigned' }>, 'kind'>): Step => ({
    kind: 'invokeVaultSigned',
    ...input,
  }),
  writeGrantState: ((
    offsetOrOptions: number | { offset: number; type: ReadType; value: Expression; label?: string },
    type?: ReadType,
    value?: Expression,
    label?: string,
  ): Step => {
    if (typeof offsetOrOptions === 'object') {
      return {
        kind: 'writeGrantState',
        offset: offsetOrOptions.offset,
        type: offsetOrOptions.type,
        value: offsetOrOptions.value,
        ...(offsetOrOptions.label ? { label: offsetOrOptions.label } : {}),
      };
    }
    return {
      kind: 'writeGrantState',
      offset: offsetOrOptions,
      type: type!,
      value: value!,
      ...(label ? { label } : {}),
    };
  }) as {
    (options: { offset: number; type: ReadType; value: Expression; label?: string }): Step;
    (offset: number, type: ReadType, value: Expression, label?: string): Step;
  },
  emit: (parts: DataPart[], label?: string): Step => ({ kind: 'emit', parts, ...(label ? { label } : {}) }),
  setReturnData: (parts: DataPart[], label?: string): Step => ({
    kind: 'setReturnData',
    parts,
    ...(label ? { label } : {}),
  }),
  forEach: (steps: Step[], options: { carry?: string[]; label?: string } = {}): Step => ({
    kind: 'forEach',
    steps,
    ...(options.carry ? { carry: options.carry } : {}),
    ...(options.label ? { label: options.label } : {}),
  }),
  repeat: (count: Expression, steps: Step[], options: { max: number; carry?: string[]; label?: string }): Step => ({
    kind: 'repeat',
    count,
    max: options.max,
    steps,
    ...(options.carry ? { carry: options.carry } : {}),
    ...(options.label ? { label: options.label } : {}),
  }),
  inline: (module: TemplateModule, options?: InlineModuleOptions, label?: string): Step => ({
    kind: 'inline',
    module,
    ...(options ? { options } : {}),
    ...(label ? { label } : {}),
  }),
};
