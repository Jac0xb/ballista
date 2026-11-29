import { encodeBase58 } from './base58.js';
import { GRANT_EMIT_ORIGIN_LENGTH, INLINE_EMIT_ORIGIN } from './wire.js';

/** The `BEV2` run event's exact byte length: `BEV2` (4) + ver (1) + origin (1) + rows (1) + expanded (1) + executed (8) + origin_id (32) = 48 bytes. */
export const RUN_EVENT_LENGTH = 48;

/** ASCII `BEV2`, the run event's first four bytes. */
const RUN_EVENT_MAGIC = [0x42, 0x45, 0x56, 0x32] as const;

export const RUN_EVENT_ORIGIN_STORED = 0;
export const RUN_EVENT_ORIGIN_INLINE = 1;
export const RUN_EVENT_ORIGIN_GRANT = 2;

/** Ballista's `BEV2` run event, logged when `emitEvent: true` after a successful run. */
export interface RunEvent {
  /** Bytecode / event version (`2`). */
  version: number;
  /** Whether the run executed a stored template (`stored`), ephemeral bytecode (`inline`), or a PolicyVault grant (`grant`). */
  origin: 'stored' | 'inline' | 'grant';
  /** The batch rows the run was given (`0..=64`). A `repeat` loop's passes are not counted. */
  iterations: number;
  /** The invokes the run reached, counting each loop pass (`0..=64`). */
  expanded: number;
  /** Bit `n` is set if reached invoke `n` ran, and clear if its `when` skipped it. */
  executed: bigint;
  /** Raw 32-byte `origin_id` (`template.address()` when stored, `[0;32]`/hash when inline, `grant_pda.address()` when grant). */
  originId: Uint8Array;
  /** The stored template account address (base58), set when `origin === 'stored'`. */
  templateAddress?: string;
  /** The `GrantAccount` PDA address (base58), set when `origin === 'grant'`. */
  grantAddress?: string;
}

/** A template-attributed `OP_EMIT` data log (2 slices: `[origin, payload]`). */
export interface EmitEvent {
  /** Whether the emit came from a stored template (`stored`), `RunInline` (`inline`), or `RunAsGrant` (`grant`). */
  origin: 'stored' | 'inline' | 'grant';
  /** The stored template account address (base58), set when `origin === 'stored'` or `origin === 'grant'`. */
  templateAddress?: string;
  /** The `GrantAccount` PDA address (base58), set when `origin === 'grant'`. */
  grantAddress?: string;
  /** The emitted payload bytes (starting with the template's 4+ byte non-`BEV` literal tag). */
  data: Uint8Array;
}

/**
 * Decodes Ballista's `BEV2` run event from one `Program data:` field: exactly 48 bytes starting
 * with `BEV2` and version `2`. Returns `undefined` for any other bytes.
 */
export function decodeRunEvent(data: Uint8Array): RunEvent | undefined {
  if (
    data.length !== RUN_EVENT_LENGTH ||
    !RUN_EVENT_MAGIC.every((byte, index) => data[index] === byte) ||
    data[4] !== 2
  ) {
    return undefined;
  }
  const originByte = data[5]!;
  let origin: 'stored' | 'inline' | 'grant';
  if (originByte === RUN_EVENT_ORIGIN_STORED) origin = 'stored';
  else if (originByte === RUN_EVENT_ORIGIN_INLINE) origin = 'inline';
  else if (originByte === RUN_EVENT_ORIGIN_GRANT) origin = 'grant';
  else return undefined;

  const originId = data.slice(16, RUN_EVENT_LENGTH);
  return {
    version: data[4]!,
    origin,
    iterations: data[6]!,
    expanded: data[7]!,
    executed: new DataView(data.buffer, data.byteOffset, data.byteLength).getBigUint64(8, true),
    originId,
    ...(origin === 'stored' ? { templateAddress: encodeBase58(originId) } : {}),
    ...(origin === 'grant' ? { grantAddress: encodeBase58(originId) } : {}),
  };
}

/**
 * Decodes Ballista's template-attributed 2-slice `OP_EMIT` log line (`[origin, payload]`), where
 * `origin` is:
 * - 32 bytes (`template.address()`) for `Run` / `RunChecked`
 * - 6 bytes (`"INLINE"`) for `RunInline`
 * - 64 bytes (`template.address()[32] || grant_pda.address()[32]`) for `RunAsGrant`
 */
export function decodeEmitEvent(fields: readonly Uint8Array[]): EmitEvent | undefined {
  if (fields.length !== 2) return undefined;
  const [originSlice, payload] = fields;
  if (!originSlice || !payload) return undefined;
  if (originSlice.length === 32) {
    return {
      origin: 'stored',
      templateAddress: encodeBase58(originSlice),
      data: payload,
    };
  }
  if (originSlice.length === GRANT_EMIT_ORIGIN_LENGTH) {
    return {
      origin: 'grant',
      templateAddress: encodeBase58(originSlice.subarray(0, 32)),
      grantAddress: encodeBase58(originSlice.subarray(32, 64)),
      data: payload,
    };
  }
  if (
    originSlice.length === INLINE_EMIT_ORIGIN.length &&
    INLINE_EMIT_ORIGIN.every((byte, index) => originSlice[index] === byte)
  ) {
    return {
      origin: 'inline',
      data: payload,
    };
  }
  return undefined;
}

/** One `Program data:` log line and the program that logged it. */
export interface ProgramData {
  /** The program that logged the line: the innermost invocation open around it. */
  program: string;
  /** That invocation's stack height: 1 for a transaction's own instruction, 2 for a program it calls. */
  height: number;
  /** The invocation's number, counting the transaction's invocations from 0 in log order. */
  invocation: number;
  /** The line's fields, base64-decoded. `OP_EMIT` logs 2 fields (`[origin, data]`); `BEV2` logs 1 field. */
  fields: Uint8Array[];
}

export type DecodedBallistaLog =
  | { kind: 'runEvent'; event: RunEvent }
  | { kind: 'emit'; emit: EmitEvent };

/** Decodes a Ballista `Program data:` line as either a `BEV2` run event (1 field) or a 2-slice `OP_EMIT`. */
export function decodeBallistaProgramData(fields: readonly Uint8Array[]): DecodedBallistaLog | undefined {
  if (fields.length === 1) {
    const event = decodeRunEvent(fields[0]!);
    return event ? { kind: 'runEvent', event } : undefined;
  }
  if (fields.length === 2) {
    const emit = decodeEmitEvent(fields);
    return emit ? { kind: 'emit', emit } : undefined;
  }
  return undefined;
}

const INVOKE = /^Program ([1-9A-HJ-NP-Za-km-z]{32,44}) invoke \[(\d+)\]$/;
const END = /^Program ([1-9A-HJ-NP-Za-km-z]{32,44}) (?:success$|failed: )/;
const DATA = 'Program data: ';

/**
 * Every `Program data:` line in a transaction's logs, with the program that logged it.
 */
export function parseProgramData(logs: readonly string[]): ProgramData[] {
  const stack: { program: string; invocation: number }[] = [];
  const lines: ProgramData[] = [];
  let invocations = 0;
  for (const line of logs) {
    if (line.startsWith(DATA)) {
      const open = stack.at(-1);
      if (!open) throw new TypeError(`${JSON.stringify(line)} is outside every invocation`);
      const fields = line.slice(DATA.length).split(' ').map(decodeBase64);
      lines.push({ program: open.program, height: stack.length, invocation: open.invocation, fields });
      continue;
    }
    const invoke = INVOKE.exec(line);
    if (invoke) {
      if (Number(invoke[2]) !== stack.length + 1) throw new TypeError(`${JSON.stringify(line)} skips a level`);
      stack.push({ program: invoke[1]!, invocation: invocations });
      invocations += 1;
      continue;
    }
    const end = END.exec(line);
    if (end) {
      if (stack.at(-1)?.program !== end[1]) {
        throw new TypeError(`${JSON.stringify(line)} ends an invocation that is not the innermost open one`);
      }
      stack.pop();
    }
  }
  return lines;
}

function decodeBase64(field: string): Uint8Array {
  let binary: string;
  try {
    binary = atob(field);
  } catch {
    throw new TypeError(`${JSON.stringify(field)} is not base64`);
  }
  return Uint8Array.from(binary, (character) => character.charCodeAt(0));
}
