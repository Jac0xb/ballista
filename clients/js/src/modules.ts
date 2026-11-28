import * as z from 'zod';

import {
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  addressBytes,
  anchorAccountDiscriminator,
  anchorDiscriminator,
} from './helpers.js';
import {
  AccountConstraintSchema,
  InputSchema,
  StepSchema,
  account,
  data,
  expression,
  step,
  type AccountConstraint,
  type AccountConstraintInput,
  type AccountReference,
  type DataPart,
  type Expression,
  type InlineModuleOptions,
  type InputDefinition,
  type Step,
  type Template,
  type TemplateModule,
} from './schema.js';

const identifier = z.string().regex(/^[A-Za-z_][A-Za-z0-9_]*$/);

export interface TemplateModuleInput {
  inputs?: Record<string, z.input<typeof InputSchema>>;
  accounts?: Record<string, AccountConstraintInput>;
  accountGroups?: string[];
  steps: Step[];
  /** Variable names defined inside `steps` that callers may read after inlining. */
  exports?: string[];
}

const ModuleInputSchema = z
  .object({
    inputs: z.record(identifier, InputSchema).default({}),
    accounts: z.record(identifier, AccountConstraintSchema).default({}),
    accountGroups: z
      .array(identifier)
      .default([])
      .refine((groups) => new Set(groups).size === groups.length, { error: 'Account group names must be unique' }),
    steps: z.array(StepSchema).min(1).max(256),
    exports: z.array(identifier).default([]),
  })
  .strict();

/**
 * Defines a reusable compile-time `TemplateModule`. Modules compose into a single `BVM2` template
 * with zero extra SVM CPI frames via `inlineModule(...)` or `step.inline(...)`.
 */
export function defineModule(input: TemplateModuleInput): TemplateModule {
  const parsed = ModuleInputSchema.parse(input);
  return Object.freeze({
    inputs: parsed.inputs,
    accounts: parsed.accounts,
    accountGroups: parsed.accountGroups,
    steps: parsed.steps,
    exports: parsed.exports,
  });
}

export interface InlinedModuleFragment {
  /** Unbound accounts from the module, prefixed when `prefix` was given. */
  accounts: Record<string, AccountConstraint>;
  /** Unbound inputs from the module, prefixed when `prefix` was given. */
  inputs: Record<string, InputDefinition>;
  /** Unbound account groups from the module, prefixed when `prefix` was given. */
  accountGroups: string[];
  /** Rewritten steps ready to splice into a host template. */
  steps: Step[];
  /** Exported host variable name for a module export. */
  exportedVars: Record<string, string>;
  /** Shorthand for `expression.variable(exportedVars[name])`. */
  var(exportName: string): Expression;
}

function prefixName(prefix: string | undefined, name: string): string {
  return prefix ? `${prefix}_${name}` : name;
}

function collectDeclaredVars(steps: readonly Step[], into = new Set<string>()): Set<string> {
  for (const item of steps) {
    if (item.kind === 'let' || item.kind === 'captureReturnData') into.add(item.name);
    else if (item.kind === 'if') {
      collectDeclaredVars(item.then, into);
      if (item.else) collectDeclaredVars(item.else, into);
    } else if (item.kind === 'forEach' || item.kind === 'repeat') {
      collectDeclaredVars(item.steps, into);
    }
  }
  return into;
}

function rewriteAccountRef(
  ref: AccountReference,
  accountMap: ReadonlyMap<string, AccountReference>,
): AccountReference {
  if (ref.kind === 'account') {
    const mapped = accountMap.get(ref.name);
    if (mapped) return mapped;
  }
  return ref;
}

function rewriteDataParts(
  parts: readonly DataPart[],
  ctx: RewriteContext,
): DataPart[] {
  return parts.map((part) =>
    part.kind === 'literal'
      ? part
      : { kind: 'encoded', encoding: part.encoding, value: rewriteExpression(part.value, ctx) },
  );
}

interface RewriteContext {
  accountMap: ReadonlyMap<string, AccountReference>;
  inputMap: ReadonlyMap<string, Expression>;
  groupMap: ReadonlyMap<string, string>;
  varMap: ReadonlyMap<string, string>;
  prefix: string | undefined;
  prefixLabels: boolean;
}

function rewriteExpression(expr: Expression, ctx: RewriteContext): Expression {
  switch (expr.kind) {
    case 'input':
      return ctx.inputMap.get(expr.name) ?? expr;
    case 'variable': {
      const mapped = ctx.varMap.get(expr.name);
      return mapped ? { kind: 'variable', name: mapped } : expr;
    }
    case 'rowInput':
    case 'literal':
    case 'clock':
    case 'loopIndex':
    case 'returnData':
    case 'grantMeta':
    case 'readGrantState':
      return expr;
    case 'readBoundParam':
      return {
        ...expr,
        offset: typeof expr.offset === 'number' ? expr.offset : rewriteExpression(expr.offset, ctx),
      };
    case 'readBoundParamBytes':
      return {
        ...expr,
        offset: typeof expr.offset === 'number' ? expr.offset : rewriteExpression(expr.offset, ctx),
        length: typeof expr.length === 'number' ? expr.length : rewriteExpression(expr.length, ctx),
      };
    case 'dutchBounty':
      return {
        kind: 'dutchBounty',
        min: rewriteExpression(expr.min, ctx),
        max: rewriteExpression(expr.max, ctx),
        duration: rewriteExpression(expr.duration, ctx),
        ...(expr.readySlot ? { readySlot: rewriteExpression(expr.readySlot, ctx) } : {}),
      };
    case 'accountGroupLength':
      return { kind: 'accountGroupLength', group: ctx.groupMap.get(expr.group) ?? expr.group };
    case 'accountField':
      return { ...expr, account: rewriteAccountRef(expr.account, ctx.accountMap) };
    case 'accountData':
      return {
        ...expr,
        account: rewriteAccountRef(expr.account, ctx.accountMap),
        offset: typeof expr.offset === 'number' ? expr.offset : rewriteExpression(expr.offset, ctx),
      };
    case 'accountDataBytes':
      return {
        ...expr,
        account: rewriteAccountRef(expr.account, ctx.accountMap),
        offset: typeof expr.offset === 'number' ? expr.offset : rewriteExpression(expr.offset, ctx),
        length: typeof expr.length === 'number' ? expr.length : rewriteExpression(expr.length, ctx),
      };
    case 'readBytes':
      return {
        ...expr,
        value: rewriteExpression(expr.value, ctx),
        offset: typeof expr.offset === 'number' ? expr.offset : rewriteExpression(expr.offset, ctx),
      };
    case 'sliceBytes':
      return {
        ...expr,
        value: rewriteExpression(expr.value, ctx),
        offset: typeof expr.offset === 'number' ? expr.offset : rewriteExpression(expr.offset, ctx),
        length: typeof expr.length === 'number' ? expr.length : rewriteExpression(expr.length, ctx),
      };
    case 'pda':
      return {
        kind: 'pda',
        program: rewriteAccountRef(expr.program, ctx.accountMap),
        seeds: expr.seeds.map((s) => rewriteExpression(s, ctx)),
        ...(expr.bump ? { bump: rewriteExpression(expr.bump, ctx) } : {}),
      };
    case 'sha256':
      return { kind: 'sha256', parts: rewriteDataParts(expr.parts, ctx) };
    case 'verifyMerkle':
      return {
        kind: 'verifyMerkle',
        leaf: rewriteExpression(expr.leaf, ctx),
        root: rewriteExpression(expr.root, ctx),
        proof: rewriteExpression(expr.proof, ctx),
        mode: expr.mode,
      };
    case 'binary':
      return {
        ...expr,
        left: rewriteExpression(expr.left, ctx),
        right: rewriteExpression(expr.right, ctx),
      };
    case 'multiplyDivide':
      return {
        ...expr,
        left: rewriteExpression(expr.left, ctx),
        right: rewriteExpression(expr.right, ctx),
        divisor: rewriteExpression(expr.divisor, ctx),
      };
    case 'powerOfTen':
      return { ...expr, exponent: rewriteExpression(expr.exponent, ctx) };
    case 'signedDelta':
      return {
        ...expr,
        after: rewriteExpression(expr.after, ctx),
        before: rewriteExpression(expr.before, ctx),
      };
    case 'neg':
    case 'abs':
    case 'not':
    case 'bytesLength':
      return { ...expr, value: rewriteExpression(expr.value, ctx) };
    case 'cast':
      return { ...expr, value: rewriteExpression(expr.value, ctx) };
    case 'select':
      return {
        kind: 'select',
        condition: rewriteExpression(expr.condition, ctx),
        ifTrue: rewriteExpression(expr.ifTrue, ctx),
        ifFalse: rewriteExpression(expr.ifFalse, ctx),
      };
    case 'instructionCount':
    case 'currentInstructionIndex':
      return { ...expr, sysvar: rewriteAccountRef(expr.sysvar, ctx.accountMap) };
    case 'instruction':
      return {
        ...expr,
        sysvar: rewriteAccountRef(expr.sysvar, ctx.accountMap),
        index: rewriteExpression(expr.index, ctx),
      };
    case 'instructionAccount':
      return {
        ...expr,
        sysvar: rewriteAccountRef(expr.sysvar, ctx.accountMap),
        index: rewriteExpression(expr.index, ctx),
        position: rewriteExpression(expr.position, ctx),
      };
    case 'instructionData':
      return {
        ...expr,
        sysvar: rewriteAccountRef(expr.sysvar, ctx.accountMap),
        index: rewriteExpression(expr.index, ctx),
        offset: rewriteExpression(expr.offset, ctx),
      };
    case 'instructionDataBytes':
      return {
        ...expr,
        sysvar: rewriteAccountRef(expr.sysvar, ctx.accountMap),
        index: rewriteExpression(expr.index, ctx),
        offset: rewriteExpression(expr.offset, ctx),
        length: typeof expr.length === 'number' ? expr.length : rewriteExpression(expr.length, ctx),
      };
  }
}

function rewriteLabel(label: string | undefined, ctx: RewriteContext): string | undefined {
  if (!label) return undefined;
  return ctx.prefix && ctx.prefixLabels ? `${ctx.prefix}:${label}` : label;
}

function rewriteSteps(steps: readonly Step[], ctx: RewriteContext): Step[] {
  const out: Step[] = [];
  for (const item of steps) {
    const label = rewriteLabel(item.label, ctx);
    switch (item.kind) {
      case 'require':
        out.push({ kind: 'require', condition: rewriteExpression(item.condition, ctx), ...(label ? { label } : {}) });
        break;
      case 'let':
        out.push({
          kind: 'let',
          name: ctx.varMap.get(item.name) ?? item.name,
          value: rewriteExpression(item.value, ctx),
          ...(label ? { label } : {}),
        });
        break;
      case 'assign':
        out.push({
          kind: 'assign',
          name: ctx.varMap.get(item.name) ?? item.name,
          value: rewriteExpression(item.value, ctx),
          ...(label ? { label } : {}),
        });
        break;
      case 'if':
        out.push({
          kind: 'if',
          condition: rewriteExpression(item.condition, ctx),
          then: rewriteSteps(item.then, ctx),
          ...(item.else ? { else: rewriteSteps(item.else, ctx) } : {}),
          ...(label ? { label } : {}),
        });
        break;
      case 'breakIf':
        out.push({ kind: 'breakIf', condition: rewriteExpression(item.condition, ctx), ...(label ? { label } : {}) });
        break;
      case 'revalidateAccount':
        out.push({
          kind: 'revalidateAccount',
          account: rewriteAccountRef(item.account, ctx.accountMap),
          ...(label ? { label } : {}),
        });
        break;
      case 'captureReturnData':
        out.push({
          kind: 'captureReturnData',
          name: ctx.varMap.get(item.name) ?? item.name,
          ...(item.expectedProgram ? { expectedProgram: rewriteAccountRef(item.expectedProgram, ctx.accountMap) } : {}),
          ...(label ? { label } : {}),
        });
        break;
      case 'guardSignerGroup':
        out.push({
          kind: 'guardSignerGroup',
          group: ctx.groupMap.get(item.group) ?? item.group,
          signer: rewriteAccountRef(item.signer, ctx.accountMap),
          ...(item.allowed ? { allowed: item.allowed.map((a) => rewriteAccountRef(a, ctx.accountMap)) } : {}),
          ...(item.requireSortedUnique ? { requireSortedUnique: true } : {}),
          ...(item.allowSignerWritable ? { allowSignerWritable: true } : {}),
          ...(label ? { label } : {}),
        });
        break;
      case 'invoke':
      case 'invokeVaultSigned':
        out.push({
          kind: item.kind,
          program: rewriteAccountRef(item.program, ctx.accountMap),
          accounts: item.accounts.map((a) => ({ ...a, account: rewriteAccountRef(a.account, ctx.accountMap) })),
          data: rewriteDataParts(item.data, ctx),
          ...(item.when ? { when: rewriteExpression(item.when, ctx) } : {}),
          ...(item.accountGroup ? { accountGroup: ctx.groupMap.get(item.accountGroup) ?? item.accountGroup } : {}),
          ...(item.programAddress ? { programAddress: item.programAddress } : {}),
          ...(label ? { label } : {}),
        });
        break;
      case 'writeGrantState':
        out.push({
          kind: 'writeGrantState',
          offset: item.offset,
          type: item.type,
          value: rewriteExpression(item.value, ctx),
          ...(label ? { label } : {}),
        });
        break;
      case 'emit':
        out.push({ kind: 'emit', parts: rewriteDataParts(item.parts, ctx), ...(label ? { label } : {}) });
        break;
      case 'setReturnData':
        out.push({ kind: 'setReturnData', parts: rewriteDataParts(item.parts, ctx), ...(label ? { label } : {}) });
        break;
      case 'forEach':
        out.push({
          kind: 'forEach',
          steps: rewriteSteps(item.steps, ctx),
          ...(item.carry ? { carry: item.carry.map((c) => ctx.varMap.get(c) ?? c) } : {}),
          ...(label ? { label } : {}),
        });
        break;
      case 'repeat':
        out.push({
          kind: 'repeat',
          count: rewriteExpression(item.count, ctx),
          max: item.max,
          steps: rewriteSteps(item.steps, ctx),
          ...(item.carry ? { carry: item.carry.map((c) => ctx.varMap.get(c) ?? c) } : {}),
          ...(label ? { label } : {}),
        });
        break;
      case 'inline': {
        const nested = inlineModule(item.module, item.options);
        out.push(...rewriteSteps(nested.steps, ctx));
        break;
      }
    }
  }
  return out;
}

/**
 * Instantiates a `TemplateModule` with renamed/bound accounts, inputs, groups, and variables so its
 * declarations and steps can be spliced directly into a host template at compile time.
 */
export function inlineModule(
  module: TemplateModule,
  options: InlineModuleOptions = {},
): InlinedModuleFragment {
  const { prefix, bindAccounts = {}, bindInputs = {}, bindGroups = {}, bindExports = {}, prefixLabels = true } = options;

  const accounts: Record<string, AccountConstraint> = {};
  const accountMap = new Map<string, AccountReference>();
  for (const [name, constraint] of Object.entries(module.accounts)) {
    const bound = bindAccounts[name];
    if (bound !== undefined) {
      accountMap.set(name, typeof bound === 'string' ? account.fixed(bound) : bound);
    } else {
      const targetName = prefixName(prefix, name);
      accounts[targetName] = constraint;
      accountMap.set(name, account.fixed(targetName));
    }
  }
  // Allow binding accounts not declared in module.accounts (e.g. forwarded refs).
  for (const [name, bound] of Object.entries(bindAccounts)) {
    if (!accountMap.has(name)) {
      accountMap.set(name, typeof bound === 'string' ? account.fixed(bound) : bound);
    }
  }

  const inputs: Record<string, InputDefinition> = {};
  const inputMap = new Map<string, Expression>();
  for (const [name, def] of Object.entries(module.inputs)) {
    const bound = bindInputs[name];
    if (bound !== undefined) {
      inputMap.set(name, typeof bound === 'string' ? expression.input(bound) : bound);
    } else {
      const targetName = prefixName(prefix, name);
      inputs[targetName] = def;
      inputMap.set(name, expression.input(targetName));
    }
  }

  const accountGroups: string[] = [];
  const groupMap = new Map<string, string>();
  for (const name of module.accountGroups) {
    const bound = bindGroups[name];
    if (bound !== undefined) {
      groupMap.set(name, bound);
    } else {
      const targetName = prefixName(prefix, name);
      accountGroups.push(targetName);
      groupMap.set(name, targetName);
    }
  }

  const declaredVars = collectDeclaredVars(module.steps);
  const exportSet = new Set(module.exports);
  const varMap = new Map<string, string>();
  const exportedVars: Record<string, string> = {};
  for (const varName of declaredVars) {
    if (exportSet.has(varName) && bindExports[varName] !== undefined) {
      varMap.set(varName, bindExports[varName]!);
      exportedVars[varName] = bindExports[varName]!;
    } else {
      const mapped = prefixName(prefix, varName);
      varMap.set(varName, mapped);
      if (exportSet.has(varName)) exportedVars[varName] = mapped;
    }
  }

  const steps = rewriteSteps(module.steps, {
    accountMap,
    inputMap,
    groupMap,
    varMap,
    prefix,
    prefixLabels,
  });

  return {
    accounts,
    inputs,
    accountGroups,
    steps,
    exportedVars,
    var(exportName: string): Expression {
      const mapped = exportedVars[exportName];
      if (!mapped) throw new TypeError(`Module does not export variable "${exportName}"`);
      return expression.variable(mapped);
    },
  };
}

/**
 * Expands all `step.inline(...)` nodes inside `template` into a flat `Template` with merged
 * unbound accounts, inputs, and account groups.
 */
export function expandInlineModules(template: Template): Template {
  const mergedInputs: Record<string, InputDefinition> = { ...template.inputs };
  const mergedAccounts: Record<string, AccountConstraint> = { ...template.accounts };
  const mergedGroups: string[] = [...template.accountGroups];
  const groupSet = new Set(mergedGroups);

  let autoCounter = 0;

  const expandList = (steps: readonly Step[]): Step[] => {
    const out: Step[] = [];
    for (const item of steps) {
      if (item.kind === 'inline') {
        const opts: InlineModuleOptions = item.options ?? {};
        const effectivePrefix = opts.prefix ?? (autoCounter === 0 ? undefined : `m${autoCounter}`);
        autoCounter += 1;
        const fragment = inlineModule(item.module, { ...opts, ...(effectivePrefix ? { prefix: effectivePrefix } : {}) });
        for (const [k, v] of Object.entries(fragment.inputs)) {
          if (!(k in mergedInputs)) mergedInputs[k] = v;
        }
        for (const [k, v] of Object.entries(fragment.accounts)) {
          if (!(k in mergedAccounts)) mergedAccounts[k] = v;
        }
        for (const g of fragment.accountGroups) {
          if (!groupSet.has(g)) {
            groupSet.add(g);
            mergedGroups.push(g);
          }
        }
        out.push(...expandList(fragment.steps));
      } else if (item.kind === 'if') {
        out.push({
          ...item,
          then: expandList(item.then),
          ...(item.else ? { else: expandList(item.else) } : {}),
        });
      } else if (item.kind === 'forEach' || item.kind === 'repeat') {
        out.push({ ...item, steps: expandList(item.steps) });
      } else {
        out.push(item);
      }
    }
    return out;
  };

  const expandedSteps = expandList(template.steps);
  return {
    ...template,
    inputs: mergedInputs,
    accounts: mergedAccounts,
    accountGroups: mergedGroups,
    steps: expandedSteps,
  };
}

// ------------------------------------------------ Built-in Protocol Adapters (§11.1)

const PYTH_RECEIVER_ID = addressBytes('rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ');
const PYTH_PRICE_UPDATE_V2_DISC = anchorAccountDiscriminator('PriceUpdateV2');
const ORCA_WHIRLPOOL_ID = addressBytes('whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc');
const ORCA_POSITION_DISC = anchorAccountDiscriminator('Position');
const JUPITER_V6_ID = addressBytes('JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4');
const JUPITER_ROUTE_DISC = anchorDiscriminator('route');

/**
 * Built-in Pyth `PriceUpdateV2` verification adapter (with mandatory 8-byte Anchor discriminator).
 * Exports `price` (`i64`), `exponent` (`i64`), and `confidence` (`u64`).
 */
export function pythPriceAdapter(options: {
  /** Pinned 32-byte Pyth feed ID, or omit to take `feedId` as an input. */
  feedId?: Uint8Array;
  /** Maximum age in seconds, or omit to take `maximumAge` as an input. */
  maxAgeSeconds?: number | bigint;
  /** Require strictly positive price (`price > 0`). Default `true`. */
  requirePositive?: boolean;
} = {}): TemplateModule {
  const inputs: Record<string, z.input<typeof InputSchema>> = {};
  if (!options.feedId) inputs.feedId = { type: 'pubkey' };
  if (options.maxAgeSeconds === undefined) inputs.maximumAge = { type: 'i64' };
  const feedExpr = options.feedId ? expression.pubkey(options.feedId) : expression.input('feedId');
  const maxAgeExpr =
    options.maxAgeSeconds !== undefined ? expression.i64(options.maxAgeSeconds) : expression.input('maximumAge');

  const priceUpdate = account.fixed('priceUpdate');
  const steps: Step[] = [
    step.require(
      expression.equal(expression.accountData(priceUpdate, 40, 'u8'), expression.u64(1)),
      'priceIsFullyVerified',
    ),
    step.require(
      expression.equal(expression.accountData(priceUpdate, 41, 'pubkey'), feedExpr),
      'priceIsTheExpectedFeed',
    ),
    step.require(
      expression.lessThanOrEqual(
        expression.subtract(expression.clockUnixTimestamp(), expression.accountData(priceUpdate, 93, 'i64')),
        maxAgeExpr,
      ),
      'oracleIsFresh',
    ),
    step.let('price', expression.accountData(priceUpdate, 73, 'i64'), 'readOraclePrice'),
    step.let('confidence', expression.accountData(priceUpdate, 81, 'u64'), 'readOracleConfidence'),
    step.let('exponent', expression.accountData(priceUpdate, 89, 'i32'), 'readOracleExponent'),
  ];
  if (options.requirePositive !== false) {
    steps.push(step.require(expression.greaterThan(expression.variable('price'), expression.i64(0)), 'oraclePriceIsPositive'));
  }

  return defineModule({
    inputs,
    accounts: {
      priceUpdate: {
        owner: PYTH_RECEIVER_ID,
        minDataLength: 134,
        discriminator: PYTH_PRICE_UPDATE_V2_DISC,
      },
    },
    steps,
    exports: ['price', 'confidence', 'exponent'],
  });
}

/**
 * Built-in Orca Whirlpool `Position` verification adapter: pins 8-byte `Position` Anchor
 * discriminator AND 2-owner `[TOKEN, TOKEN_2022]` on `positionTokenAccount` (zero `unsafeUnpinned`).
 * Exports `positionHolder` (`pubkey`) and `hasLiquidity` (`bool`).
 */
export function orcaPositionAdapter(): TemplateModule {
  const position = account.fixed('position');
  return defineModule({
    accounts: {
      position: {
        writable: true,
        owner: ORCA_WHIRLPOOL_ID,
        minDataLength: 216,
        discriminator: ORCA_POSITION_DISC,
      },
      positionTokenAccount: {
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: 165,
      },
      tokenOwnerAccountA: {
        writable: true,
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: 165,
      },
      tokenOwnerAccountB: {
        writable: true,
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: 165,
      },
    },
    steps: [
      step.let(
        'positionHolder',
        expression.accountData(account.fixed('positionTokenAccount'), 32, 'pubkey'),
        'readPositionHolder',
      ),
      step.require(
        expression.and(
          expression.equal(
            expression.accountData(account.fixed('tokenOwnerAccountA'), 32, 'pubkey'),
            expression.variable('positionHolder'),
          ),
          expression.equal(
            expression.accountData(account.fixed('tokenOwnerAccountB'), 32, 'pubkey'),
            expression.variable('positionHolder'),
          ),
        ),
        'feesGoToThePositionHolder',
      ),
      step.let(
        'hasLiquidity',
        expression.greaterThan(expression.accountData(position, 72, 'u128'), expression.u128(0)),
        'readLiquidity',
      ),
    ],
    exports: ['positionHolder', 'hasLiquidity'],
  });
}

/**
 * Built-in Jupiter v6 `route` adapter using BVM2 `readBytes` on whole `routeArgs` (single bytes
 * input instead of 5 split inputs) and mandatory `guardSignerGroup` anti-drain protection.
 * Exports `inAmount` (`u64`) and `platformFeeBps` (`u64`).
 */
export function jupiterRouteAdapter(options: {
  maxPlatformFeeBps?: bigint | number;
  maxRouteArgsLength?: number;
  /**
   * Permit the signer's own wallet key as writable inside `routeAccounts` (default `true`).
   * Mainnet DEX venues (e.g. Meteora DLMM, Raydium CLMM) repeat the user's wallet pubkey inside
   * Jupiter v6 `routeAccounts`, and Solana promotes the fee payer to writable transaction-wide.
   * SPL Token / Token-2022 accounts, delegates, close authorities, and mint authorities remain
   * blocked regardless of this flag.
   */
  allowSignerWritable?: boolean;
} = {}): TemplateModule {
  const maxFee = BigInt(options.maxPlatformFeeBps ?? 0n);
  const maxRouteLen = options.maxRouteArgsLength ?? 531;
  const allowSignerWritable = options.allowSignerWritable ?? true;
  const routeArgs = expression.input('routeArgs');
  const routeLen = expression.bytesLength(routeArgs);
  return defineModule({
    inputs: {
      routeArgs: { type: 'bytes', maxLength: maxRouteLen },
    },
    accounts: {
      jupiter: { executable: true, address: JUPITER_V6_ID },
      tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
      trader: { signer: true },
      sourceAta: {
        writable: true,
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: 165,
      },
      destinationAta: {
        writable: true,
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: 165,
      },
    },
    accountGroups: ['routeAccounts'],
    steps: [
      step.require(expression.greaterThanOrEqual(routeLen, expression.u64(23)), 'routeArgsWellFormed'),
      step.let(
        'platformFeeBps',
        expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(1)), 'u8'),
        'readPlatformFeeBps',
      ),
      step.require(
        expression.lessThanOrEqual(expression.variable('platformFeeBps'), expression.u64(maxFee)),
        'platformFeeWithinCap',
      ),
      step.let(
        'inAmount',
        expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(19)), 'u64'),
        'readInAmount',
      ),
      step.guardSignerGroup({
        group: 'routeAccounts',
        signer: account.fixed('trader'),
        allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
        ...(allowSignerWritable ? { allowSignerWritable: true } : {}),
        label: 'guardRouteAccounts',
      }),
      step.invoke({
        program: account.fixed('jupiter'),
        accounts: [
          { account: account.fixed('tokenProgram'), signer: false, writable: false, dynamicWritable: false },
          { account: account.fixed('trader'), signer: true, writable: false, dynamicWritable: false },
          { account: account.fixed('sourceAta'), signer: false, writable: true, dynamicWritable: false },
          { account: account.fixed('destinationAta'), signer: false, writable: true, dynamicWritable: false },
        ],
        accountGroup: 'routeAccounts',
        data: [data.literal(JUPITER_ROUTE_DISC), data.encode('bytes', routeArgs)],
        label: 'swap',
      }),
    ],
    exports: ['inAmount', 'platformFeeBps'],
  });
}
