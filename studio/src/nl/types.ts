/** Structured natural-language signing report types. */

import type { CapabilityManifest, TemplateAccountHeader } from '../bvm2/wire.js';
import type { PostCondition } from '../bvm2/trailer.js';
import type { CompileNaming, CompileResult } from '../graph/compiler.js';
import type { StudioGraph } from '../graph/types.js';

export type Severity = 'CRITICAL' | 'HIGH' | 'MEDIUM' | 'INFO';

export interface RiskWarning {
  id: string;
  severity: Severity;
  title: string;
  /** Exploit-oriented explanation of what could go wrong. */
  detail: string;
  remediation: string;
  /** Canvas nodes to highlight when the warning is clicked. */
  nodeIds?: string[];
  /** Bytecode program counters (word offsets) involved. */
  pcs?: number[];
}

export type ScoreStatus = 'pass' | 'warn' | 'fail' | 'info';

export interface ScoreCard {
  id: string;
  title: string;
  status: ScoreStatus;
  /** Short headline value, e.g. `5 / 5 pinned` or `8,730 / 400,000 CU`. */
  value: string;
  detail: string;
  /** Optional 0..1 meter fill (e.g. CU usage). */
  meter?: number;
  nodeIds?: string[];
}

export interface SquadsReadiness {
  status: 'READY' | 'CAUTION' | 'UNSAFE';
  /** Recommended `RunChecked.required_cap_flags` (guarantee bits actually set). */
  requiredCapFlags: number;
  requiredCapFlagsHex: string;
  payloadHashHex: string;
  reasons: string[];
}

export type WalkthroughKind =
  | 'setup'
  | 'input'
  | 'read'
  | 'math'
  | 'guard'
  | 'branch'
  | 'loop'
  | 'cpi'
  | 'security'
  | 'output'
  | 'trailer'
  | 'info';

export interface WalkthroughStep {
  /** Hierarchical number, e.g. `4`, `4.1`, `4.1.2`. */
  number: string;
  kind: WalkthroughKind;
  text: string;
  pc?: number;
  nodeIds?: string[];
  severity?: Severity;
  children?: WalkthroughStep[];
}

export interface AccountExplanation {
  slot: string;
  name: string;
  role: string;
  flags: string[];
  pins: string[];
  knownAs?: string;
}

export interface PostConditionExplanation {
  index: number;
  kind: PostCondition['kind'];
  wireKind: string;
  account: string;
  text: string;
  recordBytes: number;
}

export type Mutability = 'immutable' | 'closable' | 'unknown';

export type ExecutionMode = 'inline' | 'single-tx' | 'chunked' | 'too-large';

export interface NaturalLanguageReport {
  title: string;
  ok: boolean;
  /** Present when the bytecode failed to parse / verify. */
  error?: string;
  executiveSummary: string;
  signers: string[];
  /** PolicyVault PDA signer slots (`ACCOUNT_VAULT_SIGNER`), if any. */
  vaultSigners: string[];
  /** True when `CAP_VAULT_ELIGIBLE` is satisfied (all 6 Strict Vault Gate requirements). */
  vaultEligible: boolean;
  /** True when the template uses Phase 2 vault signing, grant state/params, or Dutch bounty. */
  usesVaultFeatures: boolean;
  pinnedPrograms: { name: string; address: string }[];
  unpinnedPrograms: string[];
  payloadBytes: number;
  executionMode: ExecutionMode;
  executionModeLabel: string;
  /** `true` only when the template is known to be immutable. */
  immutable: boolean;
  /** `unknown` for bare bytecode: mutability lives in the CreateTemplate flags / account header. */
  mutability: Mutability;
  /** `OP_REQUIRE`s before the first CPI (all of them when there are no CPIs). */
  preChecks: number;
  /** `OP_REQUIRE`s after the first CPI. */
  postChecks: number;
  manifest?: CapabilityManifest;
  capFlagsHex: string;
  payloadHashHex: string;
  calleeSetHashHex: string;
  scorecard: ScoreCard[];
  squads: SquadsReadiness;
  warnings: RiskWarning[];
  walkthrough: WalkthroughStep[];
  accounts: AccountExplanation[];
  postConditions: PostConditionExplanation[];
  trailerBytes?: number;
  trailerHex?: string;
  counts: { critical: number; high: number; medium: number; info: number };
}

/** Everything `explainTemplate` can consume. */
export interface ExplainOptions {
  graph?: StudioGraph;
  /** Pre-computed compile result for `graph` (avoids recompiling). */
  compile?: CompileResult;
  /** Raw `BVM2` bytecode or a full `TemplateAccount` (bytes, hex or base64). */
  bytes?: Uint8Array | string;
  header?: TemplateAccountHeader;
  manifest?: CapabilityManifest;
  postConditions?: PostCondition[];
  /** Encoded trailer (bytes / hex / base64). */
  trailer?: Uint8Array | string;
  nodePcMap?: Record<string, number[]>;
  naming?: Partial<CompileNaming>;
  /** Template flags (immutability) when only raw bytecode is known. */
  templateFlags?: number;
  title?: string;
}

export type ExplainInput = StudioGraph | Uint8Array | string | ExplainOptions;
