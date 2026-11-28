/**
 * Paste & Decode pipeline: hex / base64 text → raw `BVM2` bytecode, a 128-byte-header
 * `TemplateAccount`, a `GrantAccount` (200–328 B), or a `FeeConfig` account (88 B).
 */

import { disassembleTemplate } from './bvm2/disassemble.js';
import { parseBytesText, type TextEncodingKind } from './bvm2/textbytes.js';
import { decodePostConditionTrailer, type PostCondition } from './bvm2/trailer.js';
import { type VerifyResult, verifyProgram } from './bvm2/verify.js';
import {
  type CapabilityManifest,
  decodeFeeConfigAccount,
  type DecodedFeeConfigAccount,
  decodeGrantAccount,
  type DecodedGrantAccount,
  detectTemplatePayload,
  looksLikeFeeConfigAccount,
  looksLikeGrantAccount,
  type TemplateAccountHeader,
} from './bvm2/wire.js';
import { CAP_IMMUTABLE, CAP_VAULT_ELIGIBLE, TEMPLATE_FLAG_IMMUTABLE } from './bvm2/constants.js';
import { decompileBvm2ToGraph } from './graph/decompiler.js';
import type { StudioGraph } from './graph/types.js';
import { explainTemplate } from './nl/explain.js';
import type { NaturalLanguageReport } from './nl/types.js';

export interface DecodeResult {
  ok: boolean;
  error?: string;
  encoding: TextEncodingKind;
  payloadKind: 'program' | 'templateAccount' | 'grantAccount' | 'feeConfig';
  rawBytes: Uint8Array;
  program: Uint8Array;
  header?: TemplateAccountHeader;
  grantAccount?: DecodedGrantAccount;
  feeConfig?: DecodedFeeConfigAccount;
  headerIssues: string[];
  verify?: VerifyResult;
  manifest?: CapabilityManifest;
  disassembly?: string;
  postConditions?: PostCondition[];
  trailerBytes?: Uint8Array;
  trailerError?: string;
  report?: NaturalLanguageReport;
  /** Decompiles the payload into an editable graph (throws if the bytes cannot be parsed). */
  toGraph: () => StudioGraph;
}

export function decodeBytesText(text: string): { bytes: Uint8Array; encoding: TextEncodingKind; error?: string } {
  return parseBytesText(text);
}

/** Decodes pasted template / GrantAccount / FeeConfig text (and an optional trailer) into a full verification + NL result. */
export function decodePastedTemplate(text: string, trailerText?: string): DecodeResult {
  const parsed = parseBytesText(text);
  const base = {
    encoding: parsed.encoding,
    rawBytes: parsed.bytes,
    headerIssues: [] as string[],
  };
  if (parsed.encoding === 'empty' || parsed.encoding === 'invalid') {
    return {
      ...base,
      ok: false,
      error:
        parsed.encoding === 'empty'
          ? 'Paste BVM2 bytecode, a TemplateAccount, a GrantAccount (200–328 B), or a FeeConfig (88 B) as hex or base64.'
          : (parsed.error ?? 'Not hex or base64'),
      payloadKind: 'program',
      program: new Uint8Array(0),
      toGraph: () => {
        throw new Error('Nothing to decompile');
      },
    };
  }
  if (looksLikeFeeConfigAccount(parsed.bytes)) {
    const feeConfig = decodeFeeConfigAccount(parsed.bytes);
    return {
      ...base,
      ok: feeConfig.issues.length === 0,
      error: feeConfig.issues.length > 0 ? feeConfig.issues.join('; ') : undefined,
      payloadKind: 'feeConfig',
      program: new Uint8Array(0),
      feeConfig,
      headerIssues: feeConfig.issues,
      toGraph: () => {
        throw new Error('FeeConfig holds protocol fee parameters, not BVM2 program code');
      },
    };
  }
  if (looksLikeGrantAccount(parsed.bytes)) {
    const grantAccount = decodeGrantAccount(parsed.bytes);
    return {
      ...base,
      ok: grantAccount.issues.length === 0,
      error: grantAccount.issues.length > 0 ? grantAccount.issues.join('; ') : undefined,
      payloadKind: 'grantAccount',
      program: new Uint8Array(0),
      grantAccount,
      headerIssues: grantAccount.issues,
      toGraph: () => {
        throw new Error('GrantAccount holds policy grant parameters/state, not BVM2 program code');
      },
    };
  }
  const det = detectTemplatePayload(parsed.bytes);
  let postConditions: PostCondition[] | undefined;
  let trailerBytes: Uint8Array | undefined;
  let trailerError: string | undefined;
  if (trailerText && trailerText.trim()) {
    const t = parseBytesText(trailerText);
    if (t.encoding === 'invalid') trailerError = t.error ?? 'Trailer is neither hex nor base64';
    else {
      try {
        postConditions = decodePostConditionTrailer(t.bytes);
        trailerBytes = t.bytes;
      } catch (e) {
        trailerError = (e as Error).message;
      }
    }
  }
  // Mutability lives in the CreateTemplate flags (the 128-byte header), not in the bytecode: for
  // bare BVM2 verify with flags 0 so CAP_IMMUTABLE is never fabricated, and report it as unknown.
  // If a bare Policy Vault template fails *only* because bare bytecode omits CAP_IMMUTABLE,
  // preview its verification assuming immutable creation while keeping mutability = 'unknown'.
  const templateFlags = det.header ? det.header.flags & TEMPLATE_FLAG_IMMUTABLE : undefined;
  let verify = verifyProgram(det.program, { templateFlags: templateFlags ?? 0 });
  if (
    templateFlags === undefined &&
    !verify.ok &&
    verify.error?.name === 'VaultPolicyNotEligible' &&
    verify.error.context === CAP_IMMUTABLE
  ) {
    const preview = verifyProgram(det.program, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
    if (preview.ok && preview.manifest) {
      verify = {
        ...preview,
        manifest: {
          ...preview.manifest,
          capFlags: (preview.manifest.capFlags & ~(CAP_IMMUTABLE | CAP_VAULT_ELIGIBLE)) >>> 0,
        },
      };
    }
  }
  let disassembly: string | undefined;
  if (verify.parsed) {
    try {
      disassembly = disassembleTemplate(verify.parsed, verify.manifest);
    } catch {
      disassembly = undefined;
    }
  }
  const report = explainTemplate({ bytes: det.program, header: det.header, templateFlags, postConditions, trailer: trailerBytes, title: det.kind === 'templateAccount' ? 'Decoded TemplateAccount' : 'Decoded BVM2 Template' });
  const issues = [...det.headerIssues];
  if (det.header && verify.manifest) {
    const stored = det.header.manifest;
    if (det.header.state === 1 && (stored.capFlags !== verify.manifest.capFlags || stored.worstCaseVmCu !== verify.manifest.worstCaseVmCu)) {
      issues.push(`Stored manifest (caps 0x${stored.capFlags.toString(16)}, ${stored.worstCaseVmCu} CU) differs from the recomputed one (caps 0x${verify.manifest.capFlags.toString(16)}, ${verify.manifest.worstCaseVmCu} CU)`);
    }
  }
  return {
    ...base,
    ok: verify.ok,
    error: verify.ok ? undefined : verify.error?.message,
    payloadKind: det.kind,
    program: det.program,
    header: det.header,
    headerIssues: issues,
    verify,
    manifest: verify.manifest,
    disassembly,
    postConditions,
    trailerBytes,
    trailerError,
    report,
    toGraph: () =>
      decompileBvm2ToGraph(det.program, {
        header: det.header,
        immutable: templateFlags === undefined ? true : templateFlags !== 0,
        postConditions,
        name: det.kind === 'templateAccount' ? 'Decoded TemplateAccount' : 'Decoded BVM2 Template',
      }),
  };
}
