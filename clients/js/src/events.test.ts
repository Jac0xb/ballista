import { address, getAddressDecoder, getAddressEncoder } from '@solana/kit';
import { describe, expect, test } from 'vitest';

import { decodeBase58, encodeBase58 } from './base58.js';
import {
  BALLISTA_PROGRAM_ADDRESS,
  INLINE_EMIT_ORIGIN,
  RUN_EVENT_LENGTH,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  decodeBallistaProgramData,
  decodeEmitEvent,
  decodeRunEvent,
  parseProgramData,
} from './index.js';

const JUPITER = 'JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4';
const base64 = (bytes: Uint8Array) => Buffer.from(bytes).toString('base64');

/** A BVM2 48-byte `BEV2` run event. */
function runEvent(
  origin: 'stored' | 'inline' | 'grant',
  iterations: number,
  expanded: number,
  executed: bigint,
  originId: Uint8Array,
): Uint8Array {
  const event = new Uint8Array(RUN_EVENT_LENGTH);
  event.set(new TextEncoder().encode('BEV2'));
  event[4] = 2;
  event[5] = origin === 'grant' ? 2 : origin === 'inline' ? 1 : 0;
  event[6] = iterations;
  event[7] = expanded;
  new DataView(event.buffer).setBigUint64(8, executed, true);
  event.set(originId, 16);
  return event;
}

describe('base58', () => {
  test('matches Kit for addresses with and without leading zero bytes', () => {
    for (const text of [
      BALLISTA_PROGRAM_ADDRESS,
      '11111111111111111111111111111111',
      'Sysvar1nstructions1111111111111111111111111',
      'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA',
      JUPITER,
    ]) {
      const bytes = Uint8Array.from(getAddressEncoder().encode(address(text)));
      expect(decodeBase58(text)).toEqual(bytes);
      expect(encodeBase58(bytes)).toBe(text);
    }
    expect(encodeBase58(Uint8Array.of(0, 0, 1))).toBe('112');
    expect(() => decodeBase58('0OIl')).toThrow(TypeError);
  });
});

describe('the BEV2 run event', () => {
  test('decodes stored template run events', () => {
    const executed = (1n << 63n) | 0b101n;
    const event = decodeRunEvent(runEvent('stored', 3, 64, executed, TOKEN_PROGRAM_ADDRESS_BYTES));
    expect(event).toEqual({
      version: 2,
      origin: 'stored',
      iterations: 3,
      expanded: 64,
      executed,
      originId: TOKEN_PROGRAM_ADDRESS_BYTES,
      templateAddress: 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA',
    });
    expect(event?.templateAddress).toBe(getAddressDecoder().decode(TOKEN_PROGRAM_ADDRESS_BYTES));
  });

  test('decodes inline template run events with payload hash as originId', () => {
    const payloadHash = new Uint8Array(32).fill(0xab);
    const event = decodeRunEvent(runEvent('inline', 0, 1, 1n, payloadHash));
    expect(event).toEqual({
      version: 2,
      origin: 'inline',
      iterations: 0,
      expanded: 1,
      executed: 1n,
      originId: payloadHash,
      templateAddress: undefined,
    });
  });

  test('decodes a field that sits inside a larger buffer', () => {
    const padded = new Uint8Array(RUN_EVENT_LENGTH + 5);
    padded.set(runEvent('stored', 1, 2, 3n, new Uint8Array(32).fill(9)), 5);
    expect(decodeRunEvent(padded.subarray(5))).toMatchObject({ version: 2, iterations: 1, expanded: 2, executed: 3n });
  });

  test('is undefined for non-48B, BEV1, bad version, or bad origin', () => {
    const event = runEvent('stored', 0, 0, 0n, new Uint8Array(32));
    expect(decodeRunEvent(event.subarray(0, RUN_EVENT_LENGTH - 1))).toBeUndefined();
    expect(decodeRunEvent(Uint8Array.of(...event, 0))).toBeUndefined();
    const bev1 = event.slice();
    bev1[3] = 0x31;
    expect(decodeRunEvent(bev1)).toBeUndefined();
    const badVersion = event.slice();
    badVersion[4] = 1;
    expect(decodeRunEvent(badVersion)).toBeUndefined();
    const badOrigin = event.slice();
    badOrigin[5] = 3;
    expect(decodeRunEvent(badOrigin)).toBeUndefined();
    const emit = new Uint8Array(RUN_EVENT_LENGTH);
    emit.set(new TextEncoder().encode('PAID'));
    expect(decodeRunEvent(emit)).toBeUndefined();
  });
});

describe('template-attributed 2-slice OP_EMIT and Program data lines', () => {
  test('decodes stored and inline 2-slice emit events', () => {
    const payload = new TextEncoder().encode('PAID1234');
    const stored = decodeEmitEvent([TOKEN_PROGRAM_ADDRESS_BYTES, payload]);
    expect(stored).toEqual({
      origin: 'stored',
      templateAddress: 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA',
      data: payload,
    });

    const inline = decodeEmitEvent([INLINE_EMIT_ORIGIN, payload]);
    expect(inline).toEqual({
      origin: 'inline',
      data: payload,
    });

    // Rejects wrong field counts or invalid origin tag.
    expect(decodeEmitEvent([payload])).toBeUndefined();
    expect(decodeEmitEvent([Uint8Array.of(1, 2, 3), payload])).toBeUndefined();
  });

  test('decodeBallistaProgramData separates BEV2 events and 2-slice emits across nested invocations', () => {
    const template = new Uint8Array(32).fill(7);
    const paid = new TextEncoder().encode('PAID1234');
    const inlinePayload = new TextEncoder().encode('INLN9999');
    const logs = [
      `Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`,
      `Program ${JUPITER} invoke [2]`,
      `Program data: ${base64(Uint8Array.of(1, 2, 3))}`,
      `Program ${JUPITER} success`,
      `Program data: ${base64(template)} ${base64(paid)}`,
      `Program data: ${base64(runEvent('stored', 1, 2, 0b11n, template))}`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} success`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`,
      `Program data: ${base64(INLINE_EMIT_ORIGIN)} ${base64(inlinePayload)}`,
      `Program data: ${base64(runEvent('inline', 0, 0, 0n, new Uint8Array(32).fill(5)))}`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} success`,
    ];
    const events = [];
    const emits = [];
    for (const line of parseProgramData(logs)) {
      if (line.program !== BALLISTA_PROGRAM_ADDRESS) continue;
      const decoded = decodeBallistaProgramData(line.fields);
      if (decoded?.kind === 'runEvent') events.push(decoded.event);
      else if (decoded?.kind === 'emit') emits.push(decoded.emit);
    }
    expect(events).toHaveLength(2);
    expect(events[0]?.templateAddress).toBe(encodeBase58(template));
    expect(events[1]?.origin).toBe('inline');
    expect(emits).toHaveLength(2);
    expect(emits[0]).toEqual({ origin: 'stored', templateAddress: encodeBase58(template), data: paid });
    expect(emits[1]).toEqual({ origin: 'inline', data: inlinePayload });
  });

  test('parseProgramData tracks nested invoke stack and rejects malformed logs', () => {
    const truncated = [
      `Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`,
      'Program data: UEFJRA==',
      `Program ${JUPITER} invoke [2]`,
      'Log truncated',
    ];
    expect(parseProgramData(truncated)).toEqual([
      { program: BALLISTA_PROGRAM_ADDRESS, height: 1, invocation: 0, fields: [new TextEncoder().encode('PAID')] },
    ]);
    expect(() => parseProgramData(['Program data: AQI='])).toThrow(/outside every invocation/);
    expect(() => parseProgramData([`Program ${JUPITER} invoke [2]`])).toThrow(/skips a level/);
    expect(() =>
      parseProgramData([`Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`, `Program ${JUPITER} success`]),
    ).toThrow(/not the innermost/);
    expect(() =>
      parseProgramData([`Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`, 'Program data: !!!']),
    ).toThrow(/not base64/);
  });
});
