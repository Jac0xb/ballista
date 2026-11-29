/** Parses pasted hex / base64 text into bytes. */
import { base64Decode, hexDecode, isBase64, isHex } from './crypto.js';

export type TextEncodingKind = 'hex' | 'base64' | 'empty' | 'invalid';

export function parseBytesText(text: string): { bytes: Uint8Array; encoding: TextEncodingKind; error?: string } {
  const t = text.trim().replace(/^["'`]|["'`]$/g, '');
  if (t.length === 0) return { bytes: new Uint8Array(0), encoding: 'empty' };
  try {
    if (isHex(t)) return { bytes: hexDecode(t), encoding: 'hex' };
    if (isBase64(t)) return { bytes: base64Decode(t), encoding: 'base64' };
  } catch (e) {
    return { bytes: new Uint8Array(0), encoding: 'invalid', error: (e as Error).message };
  }
  return { bytes: new Uint8Array(0), encoding: 'invalid', error: 'Input is neither hex nor base64' };
}
