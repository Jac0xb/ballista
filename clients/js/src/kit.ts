import {
  AccountRole,
  address,
  appendTransactionMessageInstruction,
  estimateResourceLimitsFactory,
  getAddressDecoder,
  getAddressEncoder,
  getProgramDerivedAddress,
  getTransactionMessageSize,
  getTransactionMessageSizeLimit,
  setTransactionMessageComputeUnitLimit,
  setTransactionMessageLoadedAccountsDataSizeLimit,
  type Address,
  type Instruction,
  type InstructionWithSigners,
  type TransactionSigner,
} from '@solana/kit';

import type { CompiledTemplate } from './compiler.js';
import { decodeFeeConfigAccount, type DecodedFeeConfigAccount } from './fee.js';
import { decodeGrantAccount, type DecodedGrantAccount } from './grant.js';
import {
  BALLISTA_PROGRAM_ADDRESS,
  buildCloseGrantInstruction,
  buildCreateGrantInstruction,
  buildInitFeeConfigInstruction,
  buildRevokeGrantInstruction,
  buildRunAsGrantInstruction,
  buildRunCheckedInstruction,
  buildRunInlineInstruction,
  buildRunInstruction,
  buildUpdateFeeConfigInstruction,
  buildVaultOwnerInvokeInstruction,
  encodeBeginTemplate,
  encodeCancelTemplate,
  encodeCloseTemplate,
  encodeCreateTemplate,
  encodeFinalizeTemplate,
  encodeWriteTemplateChunk,
  planTemplateUpload,
  resumeTemplateUpload,
  type AccountBinding,
  type DecodedTemplateAccount,
  type InstructionDescriptor,
  type RunInputValue,
  type TemplateUploadPlan,
  type UploadInstruction,
} from './instructions.js';
import type { PostCondition } from './trailer.js';
import { FEE_CONFIG_SEED, GRANT_SEED, VAULT_SEED } from './wire.js';

export { decodeFeeConfigAccount, type DecodedFeeConfigAccount };
export { decodeGrantAccount, type DecodedGrantAccount };

export const BALLISTA_ADDRESS = address(BALLISTA_PROGRAM_ADDRESS);
export const SYSTEM_PROGRAM_ADDRESS = address('11111111111111111111111111111111');
export const BPF_LOADER_UPGRADEABLE_ADDRESS = address('BPFLoaderUpgradeab1e11111111111111111111111');

export interface KitAccountBinding {
  address: Address;
  /** Used for account-group members and `dynamicWritable: true` accounts. */
  writable?: boolean;
  /**
   * The account's Kit signer, for an account the template declares `signer: true`.
   */
  signer?: TransactionSigner;
}

export interface KitUploadInstruction {
  kind: UploadInstruction['kind'];
  instruction: Instruction;
  offset?: number;
}

export interface KitTemplateUploadPlan {
  mode: TemplateUploadPlan['mode'];
  templateAddress: Address;
  bump: number;
  immutable: boolean;
  instructions: readonly KitUploadInstruction[];
  payloadLength: number;
  payloadHash: Uint8Array;
}

type SizeableTransactionMessage = Parameters<typeof getTransactionMessageSize>[0];
type ResourceLimitEstimator = ReturnType<typeof estimateResourceLimitsFactory>;
type EstimableTransactionMessage = Parameters<ResourceLimitEstimator>[0];
export type ComputeUnitEstimateConfig = NonNullable<Parameters<ResourceLimitEstimator>[1]>;
export type ComputeUnitRpc = Parameters<typeof estimateResourceLimitsFactory>[0]['rpc'];

export const MAX_TRANSACTION_COMPUTE_UNITS = 1_400_000;
export const MAX_LOADED_ACCOUNTS_DATA_SIZE = 64 * 1_024 * 1_024;
export const LOADED_ACCOUNTS_DATA_PAGE_SIZE = 32 * 1_024;

export interface ComputeUnitMarginConfig {
  /** Safety margin in basis points. Defaults to the Solana-recommended 10%. */
  marginBps?: number;
  /** Cannot exceed the SVM transaction maximum of 1,400,000 CUs. */
  maxComputeUnitLimit?: number;
}

export interface ComputeUnitEstimate {
  simulatedComputeUnits: number;
  computeUnitLimit: number;
  marginComputeUnits: number;
  marginBps: number;
  capped: boolean;
  simulatedLoadedAccountsDataSize?: number;
  loadedAccountsDataSizeLimit?: number;
}

export interface ComputeUnitProvider {
  estimate<TTransactionMessage extends EstimableTransactionMessage>(
    transactionMessage: TTransactionMessage,
    config?: ComputeUnitEstimateConfig,
  ): Promise<ComputeUnitEstimate>;
  estimateAndSet<TTransactionMessage extends EstimableTransactionMessage>(
    transactionMessage: TTransactionMessage,
    config?: ComputeUnitEstimateConfig,
  ): Promise<{ transactionMessage: TTransactionMessage; estimate: ComputeUnitEstimate }>;
}

export function getComputeUnitLimitWithMargin(
  simulatedComputeUnits: number,
  config: ComputeUnitMarginConfig = {},
): Omit<ComputeUnitEstimate, 'loadedAccountsDataSizeLimit'> {
  const marginBps = config.marginBps ?? 1_000;
  const maximum = config.maxComputeUnitLimit ?? MAX_TRANSACTION_COMPUTE_UNITS;
  if (!Number.isInteger(simulatedComputeUnits) || simulatedComputeUnits < 0) {
    throw new RangeError('Simulated compute units must be a non-negative integer');
  }
  if (!Number.isInteger(marginBps) || marginBps < 0 || marginBps > 100_000) {
    throw new RangeError('Compute unit margin must be an integer from 0 to 100,000 basis points');
  }
  if (!Number.isInteger(maximum) || maximum < 1 || maximum > MAX_TRANSACTION_COMPUTE_UNITS) {
    throw new RangeError('Maximum compute unit limit must be from 1 to 1,400,000');
  }
  if (simulatedComputeUnits > maximum) {
    throw new RangeError('Simulated compute units exceed the configured maximum');
  }

  const requested = Math.ceil((simulatedComputeUnits * (10_000 + marginBps)) / 10_000);
  const computeUnitLimit = Math.min(requested, maximum);
  return {
    simulatedComputeUnits,
    computeUnitLimit,
    marginComputeUnits: computeUnitLimit - simulatedComputeUnits,
    marginBps,
    capped: requested > maximum,
  };
}

export function createComputeUnitProvider(input: {
  rpc: ComputeUnitRpc;
} & ComputeUnitMarginConfig): ComputeUnitProvider {
  const estimateResourceLimits = estimateResourceLimitsFactory({ rpc: input.rpc });
  const marginConfig: ComputeUnitMarginConfig = {
    ...(input.marginBps === undefined ? {} : { marginBps: input.marginBps }),
    ...(input.maxComputeUnitLimit === undefined
      ? {}
      : { maxComputeUnitLimit: input.maxComputeUnitLimit }),
  };

  const estimate: ComputeUnitProvider['estimate'] = async (transactionMessage, config) => {
    const resources = await estimateResourceLimits(transactionMessage, config);
    const loadedAccountsDataSize =
      'loadedAccountsDataSizeLimit' in resources
        ? resources.loadedAccountsDataSizeLimit
        : undefined;
    return {
      ...getComputeUnitLimitWithMargin(resources.computeUnitLimit, marginConfig),
      ...(loadedAccountsDataSize !== undefined
        ? {
            simulatedLoadedAccountsDataSize: loadedAccountsDataSize,
            loadedAccountsDataSizeLimit:
              getLoadedAccountsDataSizeLimitWithHeadroom(loadedAccountsDataSize),
          }
        : {}),
    };
  };

  return {
    estimate,
    async estimateAndSet(transactionMessage, config) {
      const measurement = await estimate(transactionMessage, config);
      let transactionMessageWithLimits = setTransactionMessageComputeUnitLimit(
        measurement.computeUnitLimit,
        transactionMessage,
      );
      if (
        transactionMessage.version === 1 &&
        measurement.loadedAccountsDataSizeLimit !== undefined
      ) {
        transactionMessageWithLimits = setTransactionMessageLoadedAccountsDataSizeLimit(
          measurement.loadedAccountsDataSizeLimit,
          transactionMessageWithLimits,
        );
      }
      return { transactionMessage: transactionMessageWithLimits, estimate: measurement };
    },
  };
}

export function getLoadedAccountsDataSizeLimitWithHeadroom(simulatedBytes: number): number {
  if (
    !Number.isInteger(simulatedBytes) ||
    simulatedBytes < 0 ||
    simulatedBytes > MAX_LOADED_ACCOUNTS_DATA_SIZE
  ) {
    throw new RangeError('Loaded account data size must be from 0 to 64 MiB');
  }
  if (simulatedBytes === 0) return LOADED_ACCOUNTS_DATA_PAGE_SIZE;
  return Math.min(
    Math.ceil(simulatedBytes / LOADED_ACCOUNTS_DATA_PAGE_SIZE) *
      LOADED_ACCOUNTS_DATA_PAGE_SIZE,
    MAX_LOADED_ACCOUNTS_DATA_SIZE,
  );
}

export function getComputeUnitsConsumed(
  transaction: { meta?: { computeUnitsConsumed?: bigint | number | null } | null } | null,
): number | undefined {
  const value = transaction?.meta?.computeUnitsConsumed;
  if (value === undefined || value === null) return undefined;
  const units = Number(value);
  if (!Number.isSafeInteger(units) || units < 0) {
    throw new RangeError('Transaction compute units are not a safe non-negative integer');
  }
  return units;
}

export async function getTemplateAddress(
  creator: Address,
  templateId: number,
  programAddress: Address = BALLISTA_ADDRESS,
): Promise<readonly [Address, number]> {
  validateTemplateId(templateId);
  const [templateAddress, bump] = await getProgramDerivedAddress({
    programAddress,
    seeds: [
      new TextEncoder().encode('template'),
      getAddressEncoder().encode(creator),
      Uint8Array.of(templateId & 0xff, templateId >>> 8),
    ],
  });
  return [templateAddress, bump];
}

/** Derives a `PolicyVault` PDA (`["vault", owner, policyTemplate, salt_le]`). */
export async function findPolicyVaultAddress(
  owner: Address,
  policyTemplate: Address,
  salt: number,
  programAddress: Address = BALLISTA_ADDRESS,
): Promise<readonly [Address, number]> {
  validateU16(salt, 'Vault salt');
  const encoder = getAddressEncoder();
  const [vaultAddress, bump] = await getProgramDerivedAddress({
    programAddress,
    seeds: [
      VAULT_SEED,
      encoder.encode(owner),
      encoder.encode(policyTemplate),
      Uint8Array.of(salt & 0xff, salt >>> 8),
    ],
  });
  return [vaultAddress, bump];
}

export const getPolicyVaultAddress = findPolicyVaultAddress;

/** Derives a `GrantAccount` PDA (`["grant", vaultPda, grantId_le]`). */
export async function findGrantAddress(
  vaultPda: Address,
  grantId: number,
  programAddress: Address = BALLISTA_ADDRESS,
): Promise<readonly [Address, number]> {
  validateU16(grantId, 'Grant ID');
  const [grantAddress, bump] = await getProgramDerivedAddress({
    programAddress,
    seeds: [GRANT_SEED, getAddressEncoder().encode(vaultPda), Uint8Array.of(grantId & 0xff, grantId >>> 8)],
  });
  return [grantAddress, bump];
}

export const getGrantAddress = findGrantAddress;

/** Derives the singleton `FeeConfig` PDA (`["fee_config"]`) under `programAddress`. */
export async function findFeeConfigAddress(
  programAddress: Address = BALLISTA_ADDRESS,
): Promise<readonly [Address, number]> {
  const [feeConfigAddress, bump] = await getProgramDerivedAddress({
    programAddress,
    seeds: [FEE_CONFIG_SEED],
  });
  return [feeConfigAddress, bump];
}

export const getFeeConfigAddress = findFeeConfigAddress;

/** Derives the BPF Loader Upgradeable v3 `ProgramData` PDA (`[programAddress]`) for `programAddress`. */
export async function findProgramDataAddress(
  programAddress: Address = BALLISTA_ADDRESS,
): Promise<readonly [Address, number]> {
  const [programDataAddress, bump] = await getProgramDerivedAddress({
    programAddress: BPF_LOADER_UPGRADEABLE_ADDRESS,
    seeds: [getAddressEncoder().encode(programAddress)],
  });
  return [programDataAddress, bump];
}

export const getProgramDataAddress = findProgramDataAddress;

export interface GrantFetchRpc {
  getAccountInfo(
    addr: Address,
    config?: { encoding: 'base64' },
  ): {
    send(): Promise<{
      value: {
        data: readonly [string, string] | Uint8Array;
        lamports?: bigint | number;
        owner?: Address;
      } | null;
    }>;
  };
}

export interface FetchedFeeConfigAccount extends DecodedFeeConfigAccount {
  address: Address;
  authorityAddress: Address;
  treasuryAddress: Address;
  lamports?: bigint;
}

/**
 * Fetches and decodes the on-chain `FeeConfig` singleton PDA (`null` if absent or uninitialized).
 * When `feeConfigAddress` is omitted, derives the canonical `["fee_config"]` PDA for `BALLISTA_ADDRESS`.
 */
export async function fetchFeeConfigAccount(
  rpc: GrantFetchRpc,
  feeConfigAddress?: Address,
): Promise<FetchedFeeConfigAccount | null> {
  const targetAddress = feeConfigAddress ?? (await findFeeConfigAddress(BALLISTA_ADDRESS))[0];
  const { value } = await rpc.getAccountInfo(targetAddress, { encoding: 'base64' }).send();
  if (!value) return null;
  let bytes: Uint8Array;
  if (value.data instanceof Uint8Array) {
    bytes = value.data;
  } else {
    const [b64] = value.data;
    const binary = atob(b64);
    bytes = Uint8Array.from(binary, (c) => c.charCodeAt(0));
  }
  if (bytes.length === 0 && (value.owner === undefined || value.owner === SYSTEM_PROGRAM_ADDRESS)) {
    return null;
  }
  const decoded = decodeFeeConfigAccount(bytes);
  const decoder = getAddressDecoder();
  return {
    ...decoded,
    address: targetAddress,
    authorityAddress: decoder.decode(decoded.authority),
    treasuryAddress: decoder.decode(decoded.treasury),
    ...(value.lamports !== undefined ? { lamports: BigInt(value.lamports) } : {}),
  };
}

export interface FetchedGrantAccount extends DecodedGrantAccount {
  address: Address;
  ownerAddress: Address;
  policyTemplateAddress: Address;
  delegateAddress: Address;
  lamports?: bigint;
}

/** Fetches and decodes an on-chain `GrantAccount` PDA (`null` if absent). */
export async function fetchGrantAccount(
  rpc: GrantFetchRpc,
  grantAddress: Address,
): Promise<FetchedGrantAccount | null> {
  const { value } = await rpc.getAccountInfo(grantAddress, { encoding: 'base64' }).send();
  if (!value) return null;
  let bytes: Uint8Array;
  if (value.data instanceof Uint8Array) {
    bytes = value.data;
  } else {
    const [b64] = value.data;
    const binary = atob(b64);
    bytes = Uint8Array.from(binary, (c) => c.charCodeAt(0));
  }
  const decoded = decodeGrantAccount(bytes);
  const decoder = getAddressDecoder();
  return {
    ...decoded,
    address: grantAddress,
    ownerAddress: decoder.decode(decoded.owner),
    policyTemplateAddress: decoder.decode(decoded.policyTemplate),
    delegateAddress: decoder.decode(decoded.delegate),
    ...(value.lamports !== undefined ? { lamports: BigInt(value.lamports) } : {}),
  };
}

export interface TemplateProbeRpc {
  getMultipleAccounts(addresses: Address[]): { send(): Promise<{ value: readonly (unknown | null)[] }> };
}

export interface FreeTemplateId {
  templateId: number;
  templateAddress: Address;
  bump: number;
}

export async function findFreeTemplateId(input: {
  rpc: TemplateProbeRpc;
  creator: Address;
  programAddress?: Address;
  start?: number;
  batchSize?: number;
}): Promise<FreeTemplateId> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const batchSize = input.batchSize ?? 16;
  if (!Number.isInteger(batchSize) || batchSize < 1 || batchSize > 100) {
    throw new RangeError('Probe batch size must be from 1 to 100');
  }
  let templateId = input.start ?? 0;
  validateTemplateId(templateId);
  while (templateId <= 0xffff) {
    const count = Math.min(batchSize, 0x1_0000 - templateId);
    const candidates = await Promise.all(
      Array.from({ length: count }, (_, offset) => getTemplateAddress(input.creator, templateId + offset, programAddress)),
    );
    const { value } = await input.rpc.getMultipleAccounts(candidates.map(([addr]) => addr)).send();
    const free = value.findIndex((account) => account === null);
    if (free !== -1) {
      const [templateAddress, bump] = candidates[free]!;
      return { templateId: templateId + free, templateAddress, bump };
    }
    templateId += count;
  }
  throw new RangeError('Every template ID for this creator is taken');
}

export function toKitInstruction(descriptor: InstructionDescriptor): Instruction {
  const decoder = getAddressDecoder();
  return {
    programAddress: decoder.decode(descriptor.programAddress),
    accounts: descriptor.accounts.map((account) => ({
      address: decoder.decode(account.address),
      role: accountRole(account.signer, account.writable),
    })),
    data: descriptor.data,
  };
}

function encodeKitBindings(input: {
  accounts: Readonly<Record<string, KitAccountBinding>>;
  batchRows?: readonly Readonly<Record<string, KitAccountBinding>>[];
  accountGroups?: Readonly<Record<string, readonly KitAccountBinding[]>>;
}) {
  const encoder = getAddressEncoder();
  const encodeOne = (binding: KitAccountBinding): AccountBinding => ({
    address: Uint8Array.from(encoder.encode(binding.address)),
    ...(binding.writable !== undefined ? { writable: binding.writable } : {}),
  });
  const accountGroups = input.accountGroups
    ? (Object.fromEntries(
        Object.entries(input.accountGroups).map(([name, members]) => [name, members.map(encodeOne)]),
      ) as Readonly<Record<string, readonly AccountBinding[]>>)
    : undefined;
  const accounts = Object.fromEntries(
    Object.entries(input.accounts).map(([name, binding]) => [name, encodeOne(binding)]),
  ) as Readonly<Record<string, AccountBinding>>;
  const batchRows = input.batchRows?.map(
    (row) =>
      Object.fromEntries(
        Object.entries(row).map(([name, binding]) => [name, encodeOne(binding)]),
      ) as Readonly<Record<string, AccountBinding>>,
  );
  return { encoder, accounts, batchRows, accountGroups };
}

export interface KitRunBaseInput {
  compiled: CompiledTemplate;
  programAddress?: Address;
  inputs?: Readonly<Record<string, RunInputValue>>;
  accounts: Readonly<Record<string, KitAccountBinding>>;
  batchRows?: readonly Readonly<Record<string, KitAccountBinding>>[];
  batchInputs?: readonly Readonly<Record<string, RunInputValue>>[];
  accountGroups?: Readonly<Record<string, readonly KitAccountBinding[]>>;
  postConditions?: readonly PostCondition[];
}

export function buildKitRunInstruction(
  input: KitRunBaseInput & { templateAddress: Address },
): Instruction & InstructionWithSigners {
  const { encoder, accounts, batchRows, accountGroups } = encodeKitBindings(input);
  const instruction = toKitInstruction(
    buildRunInstruction({
      compiled: input.compiled,
      programAddress: Uint8Array.from(encoder.encode(input.programAddress ?? BALLISTA_ADDRESS)),
      templateAddress: Uint8Array.from(encoder.encode(input.templateAddress)),
      inputs: input.inputs,
      accounts,
      batchRows,
      ...(input.batchInputs ? { batchInputs: input.batchInputs } : {}),
      ...(accountGroups ? { accountGroups } : {}),
      ...(input.postConditions ? { postConditions: input.postConditions } : {}),
    }),
  );
  return { ...instruction, accounts: withSigners(instruction, runBindings(input), 1) };
}

export function buildKitRunCheckedInstruction(
  input: KitRunBaseInput & {
    templateAddress: Address;
    expectedPayloadHash?: Uint8Array;
    requiredCapFlags?: number;
  },
): Instruction & InstructionWithSigners {
  const { encoder, accounts, batchRows, accountGroups } = encodeKitBindings(input);
  const instruction = toKitInstruction(
    buildRunCheckedInstruction({
      compiled: input.compiled,
      programAddress: Uint8Array.from(encoder.encode(input.programAddress ?? BALLISTA_ADDRESS)),
      templateAddress: Uint8Array.from(encoder.encode(input.templateAddress)),
      expectedPayloadHash: input.expectedPayloadHash,
      requiredCapFlags: input.requiredCapFlags,
      inputs: input.inputs,
      accounts,
      batchRows,
      ...(input.batchInputs ? { batchInputs: input.batchInputs } : {}),
      ...(accountGroups ? { accountGroups } : {}),
      ...(input.postConditions ? { postConditions: input.postConditions } : {}),
    }),
  );
  return { ...instruction, accounts: withSigners(instruction, runBindings(input), 1) };
}

export function buildKitRunInlineInstruction(
  input: KitRunBaseInput,
): Instruction & InstructionWithSigners {
  const { encoder, accounts, batchRows, accountGroups } = encodeKitBindings(input);
  const instruction = toKitInstruction(
    buildRunInlineInstruction({
      compiled: input.compiled,
      programAddress: Uint8Array.from(encoder.encode(input.programAddress ?? BALLISTA_ADDRESS)),
      inputs: input.inputs,
      accounts,
      batchRows,
      ...(input.batchInputs ? { batchInputs: input.batchInputs } : {}),
      ...(accountGroups ? { accountGroups } : {}),
      ...(input.postConditions ? { postConditions: input.postConditions } : {}),
    }),
  );
  return { ...instruction, accounts: withSigners(instruction, runBindings(input), 0) };
}

export async function buildKitCreateGrantInstruction(input: {
  owner: Address;
  ownerSigner?: TransactionSigner;
  ownerWritable?: boolean;
  payer?: Address;
  payerSigner?: TransactionSigner;
  templateAddress: Address;
  salt: number;
  grantId: number;
  flags?: number;
  autoCloseOnExhaust?: boolean;
  publicDelegate?: boolean;
  stateLength?: number;
  initialState?: Uint8Array;
  maxRuns?: number;
  expiryTs?: bigint | number;
  readySlot?: bigint | number;
  delegate?: Address;
  boundParams?: Uint8Array;
  boundParamsHash?: Uint8Array;
  feeTreasury?: Address;
  programAddress?: Address;
}): Promise<Instruction & InstructionWithSigners> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const encoder = getAddressEncoder();
  const [[vaultAddress], [feeConfigAddress]] = await Promise.all([
    findPolicyVaultAddress(input.owner, input.templateAddress, input.salt, programAddress),
    findFeeConfigAddress(programAddress),
  ]);
  const [grantAddress] = await findGrantAddress(vaultAddress, input.grantId, programAddress);
  const payer = input.payer ?? input.owner;
  const instruction = toKitInstruction(
    buildCreateGrantInstruction({
      programAddress: Uint8Array.from(encoder.encode(programAddress)),
      ownerAddress: Uint8Array.from(encoder.encode(input.owner)),
      ownerWritable: input.ownerWritable,
      payerAddress: Uint8Array.from(encoder.encode(payer)),
      templateAddress: Uint8Array.from(encoder.encode(input.templateAddress)),
      grantAddress: Uint8Array.from(encoder.encode(grantAddress)),
      feeConfigAddress: Uint8Array.from(encoder.encode(feeConfigAddress)),
      ...(input.feeTreasury !== undefined
        ? { feeTreasuryAddress: Uint8Array.from(encoder.encode(input.feeTreasury)) }
        : {}),
      salt: input.salt,
      grantId: input.grantId,
      flags: input.flags,
      autoCloseOnExhaust: input.autoCloseOnExhaust,
      publicDelegate: input.publicDelegate,
      stateLength: input.stateLength,
      initialState: input.initialState,
      maxRuns: input.maxRuns,
      expiryTs: input.expiryTs,
      readySlot: input.readySlot,
      ...(input.delegate !== undefined ? { delegate: Uint8Array.from(encoder.encode(input.delegate)) } : {}),
      boundParams: input.boundParams,
      boundParamsHash: input.boundParamsHash,
    }),
  );
  const signersByIndex = new Map<number, TransactionSigner>();
  if (input.ownerSigner) signersByIndex.set(0, input.ownerSigner);
  if (input.payerSigner) signersByIndex.set(1, input.payerSigner);
  else if (input.payer === undefined && input.ownerSigner) signersByIndex.set(1, input.ownerSigner);
  return attachPrefixSigners(instruction, signersByIndex);
}

export function buildKitRevokeGrantInstruction(input: {
  owner: Address;
  ownerSigner?: TransactionSigner;
  grantAddress: Address;
  programAddress?: Address;
}): Instruction & InstructionWithSigners {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const encoder = getAddressEncoder();
  const instruction = toKitInstruction(
    buildRevokeGrantInstruction({
      programAddress: Uint8Array.from(encoder.encode(programAddress)),
      ownerAddress: Uint8Array.from(encoder.encode(input.owner)),
      grantAddress: Uint8Array.from(encoder.encode(input.grantAddress)),
    }),
  );
  const signersByIndex = new Map<number, TransactionSigner>();
  if (input.ownerSigner) signersByIndex.set(0, input.ownerSigner);
  return attachPrefixSigners(instruction, signersByIndex);
}

export function buildKitCloseGrantInstruction(input: {
  authority: Address;
  authoritySigner?: TransactionSigner;
  grantAddress: Address;
  rentRecipient: Address;
  programAddress?: Address;
}): Instruction & InstructionWithSigners {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const encoder = getAddressEncoder();
  const instruction = toKitInstruction(
    buildCloseGrantInstruction({
      programAddress: Uint8Array.from(encoder.encode(programAddress)),
      authorityAddress: Uint8Array.from(encoder.encode(input.authority)),
      grantAddress: Uint8Array.from(encoder.encode(input.grantAddress)),
      rentRecipientAddress: Uint8Array.from(encoder.encode(input.rentRecipient)),
    }),
  );
  const signersByIndex = new Map<number, TransactionSigner>();
  if (input.authoritySigner) signersByIndex.set(0, input.authoritySigner);
  return attachPrefixSigners(instruction, signersByIndex);
}

export function buildKitRunAsGrantInstruction(
  input: KitRunBaseInput & {
    templateAddress: Address;
    grantAddress: Address;
    vaultAddress: Address;
    caller: Address;
    callerSigner?: TransactionSigner;
    callerWritable?: boolean;
    vaultWritable?: boolean;
    publicDelegate?: boolean;
    rentRecipient?: Address;
    boundParams?: Uint8Array;
  },
): Instruction & InstructionWithSigners {
  const { encoder, accounts, batchRows, accountGroups } = encodeKitBindings(input);
  const instruction = toKitInstruction(
    buildRunAsGrantInstruction({
      compiled: input.compiled,
      programAddress: Uint8Array.from(encoder.encode(input.programAddress ?? BALLISTA_ADDRESS)),
      templateAddress: Uint8Array.from(encoder.encode(input.templateAddress)),
      grantAddress: Uint8Array.from(encoder.encode(input.grantAddress)),
      vaultAddress: Uint8Array.from(encoder.encode(input.vaultAddress)),
      callerAddress: Uint8Array.from(encoder.encode(input.caller)),
      publicDelegate: input.publicDelegate,
      callerWritable: input.callerWritable,
      vaultWritable: input.vaultWritable,
      ...(input.rentRecipient !== undefined
        ? { rentRecipientAddress: Uint8Array.from(encoder.encode(input.rentRecipient)) }
        : {}),
      boundParams: input.boundParams,
      inputs: input.inputs,
      accounts,
      batchRows,
      ...(input.batchInputs ? { batchInputs: input.batchInputs } : {}),
      ...(accountGroups ? { accountGroups } : {}),
      ...(input.postConditions ? { postConditions: input.postConditions } : {}),
    }),
  );
  const prefixCount = input.rentRecipient !== undefined ? 5 : 4;
  const withRuntimeSigners = { ...instruction, accounts: withSigners(instruction, runBindings(input), prefixCount) };
  if (!input.callerSigner) return withRuntimeSigners;
  const signersByIndex = new Map<number, TransactionSigner>([[3, input.callerSigner]]);
  return attachPrefixSigners(withRuntimeSigners, signersByIndex);
}

export async function buildKitVaultOwnerInvokeInstruction(input: {
  owner: Address;
  ownerSigner?: TransactionSigner;
  ownerWritable?: boolean;
  policyTemplate: Address;
  salt: number;
  vaultAddress?: Address;
  vaultBump?: number;
  vaultWritable?: boolean;
  targetProgram: Address;
  cpiAccounts: readonly { address: Address; signer?: boolean; writable?: boolean; transactionSigner?: TransactionSigner }[];
  writableMask?: bigint;
  signerMask?: bigint;
  cpiData: Uint8Array;
  programAddress?: Address;
}): Promise<Instruction & InstructionWithSigners> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const encoder = getAddressEncoder();
  let vaultAddress = input.vaultAddress;
  let vaultBump = input.vaultBump;
  if (vaultAddress === undefined || vaultBump === undefined) {
    const [derived, bump] = await findPolicyVaultAddress(input.owner, input.policyTemplate, input.salt, programAddress);
    vaultAddress = vaultAddress ?? derived;
    vaultBump = vaultBump ?? bump;
  }
  const instruction = toKitInstruction(
    buildVaultOwnerInvokeInstruction({
      programAddress: Uint8Array.from(encoder.encode(programAddress)),
      ownerAddress: Uint8Array.from(encoder.encode(input.owner)),
      ownerWritable: input.ownerWritable,
      vaultAddress: Uint8Array.from(encoder.encode(vaultAddress)),
      vaultWritable: input.vaultWritable,
      targetProgramAddress: Uint8Array.from(encoder.encode(input.targetProgram)),
      policyTemplate: Uint8Array.from(encoder.encode(input.policyTemplate)),
      salt: input.salt,
      vaultBump,
      writableMask: input.writableMask,
      signerMask: input.signerMask,
      cpiData: input.cpiData,
      cpiAccounts: input.cpiAccounts.map((acc) => ({
        address: Uint8Array.from(encoder.encode(acc.address)),
        signer: acc.signer ?? false,
        writable: acc.writable ?? false,
      })),
    }),
  );
  const signersByIndex = new Map<number, TransactionSigner>();
  if (input.ownerSigner) signersByIndex.set(0, input.ownerSigner);
  input.cpiAccounts.forEach((acc, i) => {
    if (acc.transactionSigner) signersByIndex.set(3 + i, acc.transactionSigner);
  });
  return attachPrefixSigners(instruction, signersByIndex);
}

export async function buildKitInitFeeConfigInstruction(input: {
  upgradeAuthority: Address;
  upgradeAuthoritySigner?: TransactionSigner;
  upgradeAuthorityWritable?: boolean;
  payer?: Address;
  payerSigner?: TransactionSigner;
  programData?: Address;
  authority?: Address;
  treasury: Address;
  templateFeeLamports?: bigint | number;
  grantFeeLamports?: bigint | number;
  flags?: number;
  freezeAuthority?: boolean;
  programAddress?: Address;
}): Promise<Instruction & InstructionWithSigners> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const payer = input.payer ?? input.upgradeAuthority;
  const encoder = getAddressEncoder();
  const [[feeConfigAddress], derivedProgramData] = await Promise.all([
    findFeeConfigAddress(programAddress),
    input.programData !== undefined
      ? Promise.resolve(input.programData)
      : findProgramDataAddress(programAddress).then(([addr]) => addr),
  ]);
  const instruction = toKitInstruction(
    buildInitFeeConfigInstruction({
      programAddress: Uint8Array.from(encoder.encode(programAddress)),
      upgradeAuthorityAddress: Uint8Array.from(encoder.encode(input.upgradeAuthority)),
      upgradeAuthorityWritable: input.upgradeAuthorityWritable,
      payerAddress: Uint8Array.from(encoder.encode(payer)),
      programDataAddress: Uint8Array.from(encoder.encode(derivedProgramData)),
      feeConfigAddress: Uint8Array.from(encoder.encode(feeConfigAddress)),
      ...(input.authority !== undefined ? { authority: Uint8Array.from(encoder.encode(input.authority)) } : {}),
      treasury: Uint8Array.from(encoder.encode(input.treasury)),
      templateFeeLamports: input.templateFeeLamports,
      grantFeeLamports: input.grantFeeLamports,
      flags: input.flags,
      freezeAuthority: input.freezeAuthority,
    }),
  );
  const signersByIndex = new Map<number, TransactionSigner>();
  if (input.upgradeAuthoritySigner) signersByIndex.set(0, input.upgradeAuthoritySigner);
  if (input.payerSigner) signersByIndex.set(1, input.payerSigner);
  else if (input.payer === undefined && input.upgradeAuthoritySigner) signersByIndex.set(1, input.upgradeAuthoritySigner);
  return attachPrefixSigners(instruction, signersByIndex);
}

export async function buildKitUpdateFeeConfigInstruction(input: {
  authority: Address;
  authoritySigner?: TransactionSigner;
  authorityWritable?: boolean;
  newAuthority?: Address;
  newTreasury: Address;
  templateFeeLamports: bigint | number;
  grantFeeLamports: bigint | number;
  flags?: number;
  freezeAuthority?: boolean;
  programAddress?: Address;
}): Promise<Instruction & InstructionWithSigners> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const encoder = getAddressEncoder();
  const [feeConfigAddress] = await findFeeConfigAddress(programAddress);
  const instruction = toKitInstruction(
    buildUpdateFeeConfigInstruction({
      programAddress: Uint8Array.from(encoder.encode(programAddress)),
      authorityAddress: Uint8Array.from(encoder.encode(input.authority)),
      authorityWritable: input.authorityWritable,
      feeConfigAddress: Uint8Array.from(encoder.encode(feeConfigAddress)),
      ...(input.newAuthority !== undefined
        ? { newAuthority: Uint8Array.from(encoder.encode(input.newAuthority)) }
        : {}),
      newTreasury: Uint8Array.from(encoder.encode(input.newTreasury)),
      templateFeeLamports: input.templateFeeLamports,
      grantFeeLamports: input.grantFeeLamports,
      flags: input.flags,
      freezeAuthority: input.freezeAuthority,
    }),
  );
  const signersByIndex = new Map<number, TransactionSigner>();
  if (input.authoritySigner) signersByIndex.set(0, input.authoritySigner);
  return attachPrefixSigners(instruction, signersByIndex);
}

function attachPrefixSigners(
  instruction: Instruction,
  signersByIndex: ReadonlyMap<number, TransactionSigner>,
): Instruction & InstructionWithSigners {
  return {
    ...instruction,
    accounts: (instruction.accounts ?? []).map((meta, index) => {
      const signer = signersByIndex.get(index);
      if (!signer) return meta;
      if (signer.address !== meta.address) {
        throw new TypeError(`Signer at account index ${index} is ${signer.address}, not ${meta.address}`);
      }
      if (meta.role !== AccountRole.READONLY_SIGNER && meta.role !== AccountRole.WRITABLE_SIGNER) {
        throw new TypeError(`Account at index ${index} is not a signer role`);
      }
      return { ...meta, role: meta.role, signer };
    }),
  };
}

function runBindings(input: {
  compiled: CompiledTemplate;
  accounts: Readonly<Record<string, KitAccountBinding>>;
  batchRows?: readonly Readonly<Record<string, KitAccountBinding>>[];
  accountGroups?: Readonly<Record<string, readonly KitAccountBinding[]>>;
}): { name: string; binding: KitAccountBinding }[] {
  const { compiled } = input;
  return [
    ...compiled.fixedAccountOrder.map((name) => ({ name, binding: input.accounts[name]! })),
    ...(input.batchRows ?? []).flatMap((row, index) =>
      compiled.batchAccountOrder.map((name) => ({ name: `${name} in row ${index}`, binding: row[name]! })),
    ),
    ...compiled.accountGroupOrder.flatMap((group) =>
      (input.accountGroups?.[group] ?? []).map((binding) => ({ name: `a member of ${group}`, binding })),
    ),
  ];
}

function withSigners(
  instruction: Instruction,
  bindings: readonly { name: string; binding: KitAccountBinding }[],
  accountOffset: number,
): NonNullable<(Instruction & InstructionWithSigners)['accounts']> {
  return (instruction.accounts ?? []).map((meta, index) => {
    const bound = index < accountOffset ? undefined : bindings[index - accountOffset];
    const signer = bound?.binding.signer;
    if (!bound || !signer) return meta;
    if (signer.address !== bound.binding.address) {
      throw new TypeError(`The signer for ${bound.name} is ${signer.address}, not the bound ${bound.binding.address}`);
    }
    if (meta.role !== AccountRole.READONLY_SIGNER && meta.role !== AccountRole.WRITABLE_SIGNER) {
      throw new TypeError(`The template does not declare ${bound.name} a signer, so it cannot carry one`);
    }
    return { ...meta, role: meta.role, signer };
  });
}

export async function buildKitCreateTemplateInstruction(input: {
  compiled: CompiledTemplate;
  creator: Address;
  templateId: number;
  immutable?: boolean;
  feeTreasury?: Address;
  programAddress?: Address;
}): Promise<Instruction> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const [[templateAddress], [feeConfigAddress]] = await Promise.all([
    getTemplateAddress(input.creator, input.templateId, programAddress),
    findFeeConfigAddress(programAddress),
  ]);
  return {
    programAddress,
    accounts: [
      { address: input.creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddress, role: AccountRole.WRITABLE },
      { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
      { address: feeConfigAddress, role: AccountRole.READONLY },
      ...(input.feeTreasury !== undefined ? [{ address: input.feeTreasury, role: AccountRole.WRITABLE }] : []),
    ],
    data: encodeCreateTemplate(input.compiled, input.templateId, { immutable: input.immutable }),
  };
}

export async function buildKitBeginTemplateInstruction(input: {
  compiled: CompiledTemplate;
  creator: Address;
  templateId: number;
  immutable?: boolean;
  programAddress?: Address;
}): Promise<Instruction> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const [templateAddress] = await getTemplateAddress(input.creator, input.templateId, programAddress);
  return {
    programAddress,
    accounts: [
      { address: input.creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddress, role: AccountRole.WRITABLE },
      { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
    ],
    data: encodeBeginTemplate(input.compiled, input.templateId, { immutable: input.immutable }),
  };
}

export async function buildKitWriteTemplateChunkInstruction(input: {
  creator: Address;
  templateId: number;
  offset: number;
  bytes: Uint8Array;
  programAddress?: Address;
}): Promise<Instruction> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const [templateAddress] = await getTemplateAddress(input.creator, input.templateId, programAddress);
  return {
    programAddress,
    accounts: [
      { address: input.creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddress, role: AccountRole.WRITABLE },
    ],
    data: encodeWriteTemplateChunk(input.offset, input.bytes),
  };
}

export async function buildKitFinalizeTemplateInstruction(input: {
  creator: Address;
  templateId: number;
  feeTreasury?: Address;
  programAddress?: Address;
}): Promise<Instruction> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const [[templateAddress], [feeConfigAddress]] = await Promise.all([
    getTemplateAddress(input.creator, input.templateId, programAddress),
    findFeeConfigAddress(programAddress),
  ]);
  return {
    programAddress,
    accounts: [
      { address: input.creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddress, role: AccountRole.WRITABLE },
      { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
      { address: feeConfigAddress, role: AccountRole.READONLY },
      ...(input.feeTreasury !== undefined ? [{ address: input.feeTreasury, role: AccountRole.WRITABLE }] : []),
    ],
    data: encodeFinalizeTemplate(),
  };
}

export async function buildKitCancelTemplateInstruction(input: {
  creator: Address;
  templateId: number;
  programAddress?: Address;
}): Promise<Instruction> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const [templateAddress] = await getTemplateAddress(input.creator, input.templateId, programAddress);
  return {
    programAddress,
    accounts: [
      { address: input.creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddress, role: AccountRole.WRITABLE },
    ],
    data: encodeCancelTemplate(),
  };
}

export async function buildKitCloseTemplateInstruction(input: {
  creator: Address;
  templateId: number;
  programAddress?: Address;
}): Promise<Instruction> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const [templateAddress] = await getTemplateAddress(input.creator, input.templateId, programAddress);
  return {
    programAddress,
    accounts: [
      { address: input.creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddress, role: AccountRole.WRITABLE },
    ],
    data: encodeCloseTemplate(),
  };
}

export async function buildKitTemplateUploadPlan(input: {
  compiled: CompiledTemplate;
  creator: Address;
  templateId: number;
  immutable?: boolean;
  feeTreasury?: Address;
  programAddress?: Address;
  maxInstructionDataBytes?: number;
  transactionMessage?: SizeableTransactionMessage;
}): Promise<KitTemplateUploadPlan> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const [[templateAddress, bump], [feeConfigAddress]] = await Promise.all([
    getTemplateAddress(input.creator, input.templateId, programAddress),
    findFeeConfigAddress(programAddress),
  ]);
  const immutable = input.immutable ?? false;
  let plan: TemplateUploadPlan;

  if (input.transactionMessage) {
    // 1B disc + 2B template_id + 1B flags + 32B payload_hash = 36B header.
    const oneShotDataLen = input.compiled.bytes.length + 36;
    const oneShot = planTemplateUpload(input.compiled, input.templateId, {
      maxInstructionDataBytes: oneShotDataLen,
      immutable,
    });
    const createInstruction = buildUploadInstruction(
      oneShot.instructions[0]!,
      programAddress,
      input.creator,
      templateAddress,
      feeConfigAddress,
      input.feeTreasury,
    );
    const fitsMaxData =
      input.maxInstructionDataBytes === undefined || oneShotDataLen <= input.maxInstructionDataBytes;
    if (fitsMaxData && measureInstructionInTransaction(input.transactionMessage, createInstruction).fits) {
      plan = oneShot;
    } else {
      const largestWrite = findLargestWriteInstructionData(
        input.transactionMessage,
        programAddress,
        input.creator,
        templateAddress,
        feeConfigAddress,
      );
      const maxInstructionDataBytes =
        input.maxInstructionDataBytes !== undefined
          ? Math.min(largestWrite, input.maxInstructionDataBytes)
          : largestWrite;
      plan = planTemplateUpload(input.compiled, input.templateId, {
        maxInstructionDataBytes,
        immutable,
        forceChunked: true,
      });
    }
  } else {
    plan = planTemplateUpload(input.compiled, input.templateId, {
      maxInstructionDataBytes: input.maxInstructionDataBytes,
      immutable,
    });
  }

  return mapUploadPlan(
    plan,
    programAddress,
    input.creator,
    templateAddress,
    bump,
    feeConfigAddress,
    input.feeTreasury,
  );
}

export async function buildKitResumeTemplateUploadPlan(input: {
  compiled: CompiledTemplate;
  account: DecodedTemplateAccount | Uint8Array;
  creator: Address;
  templateId: number;
  feeTreasury?: Address;
  programAddress?: Address;
  maxInstructionDataBytes?: number;
  transactionMessage?: SizeableTransactionMessage;
}): Promise<KitTemplateUploadPlan> {
  const programAddress = input.programAddress ?? BALLISTA_ADDRESS;
  const [[templateAddress, bump], [feeConfigAddress]] = await Promise.all([
    getTemplateAddress(input.creator, input.templateId, programAddress),
    findFeeConfigAddress(programAddress),
  ]);
  const maxInstructionDataBytes = input.transactionMessage
    ? (() => {
        const largestWrite = findLargestWriteInstructionData(
          input.transactionMessage,
          programAddress,
          input.creator,
          templateAddress,
          feeConfigAddress,
        );
        return input.maxInstructionDataBytes !== undefined
          ? Math.min(largestWrite, input.maxInstructionDataBytes)
          : largestWrite;
      })()
    : input.maxInstructionDataBytes;
  const plan = resumeTemplateUpload(input.compiled, input.account, { maxInstructionDataBytes });
  return mapUploadPlan(
    plan,
    programAddress,
    input.creator,
    templateAddress,
    bump,
    feeConfigAddress,
    input.feeTreasury,
  );
}

export function measureTransactionMessage(transactionMessage: SizeableTransactionMessage): {
  size: number;
  limit: number;
  fits: boolean;
} {
  const size = getTransactionMessageSize(transactionMessage);
  const limit = getTransactionMessageSizeLimit(transactionMessage);
  return { size, limit, fits: size <= limit };
}

export function measureInstructionInTransaction(
  transactionMessage: SizeableTransactionMessage,
  instruction: Instruction,
): { size: number; limit: number; fits: boolean } {
  return measureTransactionMessage(appendTransactionMessageInstruction(instruction, transactionMessage));
}

function mapUploadPlan(
  plan: TemplateUploadPlan,
  programAddress: Address,
  creator: Address,
  templateAddress: Address,
  bump: number,
  feeConfigAddress: Address,
  feeTreasury?: Address,
): KitTemplateUploadPlan {
  return {
    mode: plan.mode,
    templateAddress,
    bump,
    immutable: plan.immutable,
    instructions: plan.instructions.map((upload) => ({
      kind: upload.kind,
      offset: upload.offset,
      instruction: buildUploadInstruction(
        upload,
        programAddress,
        creator,
        templateAddress,
        feeConfigAddress,
        feeTreasury,
      ),
    })),
    payloadLength: plan.payloadLength,
    payloadHash: plan.payloadHash,
  };
}

function buildUploadInstruction(
  upload: UploadInstruction,
  programAddress: Address,
  creator: Address,
  templateAddress: Address,
  feeConfigAddress: Address,
  feeTreasury?: Address,
): Instruction {
  if (upload.kind === 'create' || upload.kind === 'finalize') {
    const accounts = [
      { address: creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddress, role: AccountRole.WRITABLE },
      { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
      { address: feeConfigAddress, role: AccountRole.READONLY },
      ...(feeTreasury !== undefined ? [{ address: feeTreasury, role: AccountRole.WRITABLE }] : []),
    ];
    return { programAddress, accounts, data: upload.data };
  }
  const accounts =
    upload.kind === 'begin'
      ? [
          { address: creator, role: AccountRole.WRITABLE_SIGNER },
          { address: templateAddress, role: AccountRole.WRITABLE },
          { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
        ]
      : [
          { address: creator, role: AccountRole.WRITABLE_SIGNER },
          { address: templateAddress, role: AccountRole.WRITABLE },
        ];
  return { programAddress, accounts, data: upload.data };
}

function findLargestWriteInstructionData(
  transactionMessage: SizeableTransactionMessage,
  programAddress: Address,
  creator: Address,
  templateAddress: Address,
  feeConfigAddress: Address,
): number {
  let low = 64;
  let high = getTransactionMessageSizeLimit(transactionMessage);
  let best = 0;
  while (low <= high) {
    const middle = Math.floor((low + high) / 2);
    const upload: UploadInstruction = {
      kind: 'write',
      offset: 0,
      data: encodeWriteTemplateChunk(0, new Uint8Array(middle - 5)),
    };
    const instruction = buildUploadInstruction(
      upload,
      programAddress,
      creator,
      templateAddress,
      feeConfigAddress,
    );
    if (measureInstructionInTransaction(transactionMessage, instruction).fits) {
      best = middle;
      low = middle + 1;
    } else {
      high = middle - 1;
    }
  }
  if (best < 64) throw new RangeError('The base transaction message leaves no room for an upload chunk');
  return best;
}

function accountRole(signer: boolean, writable: boolean): AccountRole {
  if (signer) return writable ? AccountRole.WRITABLE_SIGNER : AccountRole.READONLY_SIGNER;
  return writable ? AccountRole.WRITABLE : AccountRole.READONLY;
}

function validateTemplateId(templateId: number): void {
  validateU16(templateId, 'Template ID');
}

function validateU16(value: number, label: string): void {
  if (!Number.isInteger(value) || value < 0 || value > 0xffff) {
    throw new RangeError(`${label} must be an unsigned 16-bit integer`);
  }
}
