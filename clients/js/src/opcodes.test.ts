/**
 * The compiler's opcode table and wire limits mirror `common/src/template/wire.rs` and
 * `common/src/template/account.rs`. This pairs every Rust constant with its TypeScript equivalent
 * so any drift between Rust and TypeScript fails immediately.
 */
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { expect, test } from 'vitest';

import { RUN_EVENT_LENGTH } from './events.js';
import {
  GRANT_ACCOUNT_HEADER_LENGTH,
  MAX_BOUND_PARAMS_BYTES,
  MAX_CODE_WORDS,
  MAX_CONSTS_U64,
  MAX_CPI_ACCOUNTS,
  MAX_CPI_DATA_LENGTH,
  MAX_CPI_DESCRIPTORS,
  MAX_DISC_LEN,
  MAX_EXPANDED_CPIS,
  MAX_GRANT_STATE_LENGTH,
  MAX_IF_DEPTH,
  MAX_INLINE_PAYLOAD_LENGTH,
  MAX_INPUT_BYTES,
  MAX_LOOPS,
  MAX_MERKLE_DEPTH,
  MAX_OUTPUT_SEGMENTS,
  MAX_POST_CONDITIONS,
  MAX_PUBKEYS,
  MAX_REGS_BYTES,
  MAX_REGS_PK,
  MAX_REGS_W128,
  MAX_REGS_W64,
  MAX_RETURN_DATA_LENGTH,
  MAX_RUNTIME_ACCOUNTS,
  MAX_SHA256_SEGMENTS,
  MAX_TEMPLATE_PAYLOAD_LENGTH,
  MAX_TRAILER_BYTES,
  MAX_VM_INSTRUCTIONS,
  MAX_WORST_CASE_VM_CU,
  MIN_EMIT_TAG_LENGTH,
  RUN_EVENT_TAG_FAMILY,
  TEMPLATE_ACCOUNT_HEADER_LENGTH,
  opcode,
} from './wire.js';

const wire = readFileSync(
  fileURLToPath(new URL('../../../common/src/template/wire.rs', import.meta.url)),
  'utf8',
);
const accountRs = readFileSync(
  fileURLToPath(new URL('../../../common/src/template/account.rs', import.meta.url)),
  'utf8',
);
const rust = new Map(
  [...wire.matchAll(/pub const (OP_[A-Z0-9_]+): u8 = (\d+);/g)].map(([, name, value]) => [
    name!,
    Number(value),
  ]),
);

const rustName: Record<keyof typeof opcode, string> = {
  loadInput: 'OP_LOAD_INPUT',
  const: 'OP_CONST',
  move: 'OP_MOVE',
  alu64: 'OP_ALU_64',
  alu128: 'OP_ALU_128',
  mulDiv: 'OP_MUL_DIV',
  pow10: 'OP_POW10',
  signedDelta: 'OP_SIGNED_DELTA',
  cmp64: 'OP_CMP_64',
  cmp128: 'OP_CMP_128',
  eqFixed: 'OP_EQ_FIXED',
  select: 'OP_SELECT',
  require: 'OP_REQUIRE',
  if: 'OP_IF',
  else: 'OP_ELSE',
  endif: 'OP_ENDIF',
  forEach: 'OP_FOREACH',
  repeat: 'OP_REPEAT',
  breakIf: 'OP_BREAK_IF',
  accountMeta: 'OP_ACCOUNT_META',
  readAccount: 'OP_READ_ACCOUNT',
  revalidateAccount: 'OP_REVALIDATE_ACCOUNT',
  readBytes: 'OP_READ_BYTES',
  sliceBytes: 'OP_SLICE_BYTES',
  bytesLen: 'OP_BYTES_LEN',
  captureReturnData: 'OP_CAPTURE_RETURN_DATA',
  sha256: 'OP_SHA256',
  verifyMerkle: 'OP_VERIFY_MERKLE',
  derivePda: 'OP_DERIVE_PDA',
  createPda: 'OP_CREATE_PDA',
  clock: 'OP_CLOCK',
  ixMeta: 'OP_IX_META',
  ixRead: 'OP_IX_READ',
  invoke: 'OP_INVOKE',
  guardSignerGroup: 'OP_GUARD_SIGNER_GROUP',
  emit: 'OP_EMIT',
  setReturnData: 'OP_SET_RETURN_DATA',
  invokeVaultSigned: 'OP_INVOKE_VAULT_SIGNED',
  readBoundParam: 'OP_READ_BOUND_PARAM',
  readGrantState: 'OP_READ_GRANT_STATE',
  writeGrantState: 'OP_WRITE_GRANT_STATE',
  dutchBounty: 'OP_DUTCH_BOUNTY',
};

test('every BVM2 opcode (1..=42) has the same number in Rust and TypeScript', () => {
  expect(Object.keys(rustName)).toHaveLength(42);
  for (const [key, name] of Object.entries(rustName) as [keyof typeof opcode, string][]) {
    expect(rust.get(name), `${key} ↔ ${name}`).toBe(opcode[key]);
  }
  expect([...rust.keys()].sort()).toEqual(Object.values(rustName).sort());
});

test("an emit's tag rule and run event size are the same in Rust and TypeScript", () => {
  const family = /pub const RUN_EVENT_TAG_FAMILY: \[u8; \d+\] = \*b"([^"]*)";/.exec(wire)?.[1];
  const minimum = /pub const MIN_EMIT_TAG_LEN: usize = (\d+);/.exec(wire)?.[1];
  const eventLen = /pub const RUN_EVENT_LEN: usize = (\d+);/.exec(wire)?.[1];
  expect(family, 'RUN_EVENT_TAG_FAMILY in wire.rs').toBeDefined();
  expect(minimum, 'MIN_EMIT_TAG_LEN in wire.rs').toBeDefined();
  expect(eventLen, 'RUN_EVENT_LEN in wire.rs').toBeDefined();
  expect(new TextEncoder().encode(family)).toEqual(RUN_EVENT_TAG_FAMILY);
  expect(Number(minimum)).toBe(MIN_EMIT_TAG_LENGTH);
  expect(Number(eventLen)).toBe(RUN_EVENT_LENGTH);
});

test('every BVM2 wire limit matches common/src/template/wire.rs and account.rs', () => {
  const of = (name: string) => {
    const raw = new RegExp(`pub const ${name}: (?:usize|u32) = ([\\d_]+);`).exec(wire)?.[1];
    expect(raw, `${name} in wire.rs`).toBeDefined();
    return Number(raw!.replaceAll('_', ''));
  };
  expect(MAX_TEMPLATE_PAYLOAD_LENGTH).toBe(of('MAX_TEMPLATE_PAYLOAD_LEN'));
  expect(MAX_INLINE_PAYLOAD_LENGTH).toBe(of('MAX_INLINE_PAYLOAD_LEN'));
  expect(MAX_RUNTIME_ACCOUNTS).toBe(of('MAX_RUNTIME_ACCOUNTS'));
  expect(MAX_INPUT_BYTES).toBe(of('MAX_INPUT_BYTES'));
  expect(MAX_REGS_W64).toBe(of('MAX_REGS_W64'));
  expect(MAX_REGS_W128).toBe(of('MAX_REGS_W128'));
  expect(MAX_REGS_PK).toBe(of('MAX_REGS_PK'));
  expect(MAX_REGS_BYTES).toBe(of('MAX_REGS_BYTES'));
  expect(MAX_CONSTS_U64).toBe(of('MAX_CONSTS_U64'));
  expect(MAX_PUBKEYS).toBe(of('MAX_PUBKEYS'));
  expect(MAX_CODE_WORDS).toBe(of('MAX_CODE_WORDS'));
  expect(MAX_VM_INSTRUCTIONS).toBe(of('MAX_VM_INSTRUCTIONS'));
  expect(MAX_CPI_DESCRIPTORS).toBe(of('MAX_CPI_DESCRIPTORS'));
  expect(MAX_EXPANDED_CPIS).toBe(of('MAX_EXPANDED_CPIS'));
  expect(MAX_CPI_ACCOUNTS).toBe(of('MAX_CPI_ACCOUNTS'));
  expect(MAX_CPI_DATA_LENGTH).toBe(of('MAX_CPI_DATA_LEN'));
  expect(MAX_LOOPS).toBe(of('MAX_LOOPS'));
  expect(MAX_IF_DEPTH).toBe(of('MAX_IF_DEPTH'));
  expect(MAX_WORST_CASE_VM_CU).toBe(of('MAX_WORST_CASE_VM_CU'));
  expect(MAX_RETURN_DATA_LENGTH).toBe(of('MAX_RETURN_DATA_LEN'));
  expect(MAX_MERKLE_DEPTH).toBe(of('MAX_MERKLE_DEPTH'));
  expect(MAX_DISC_LEN).toBe(of('MAX_DISC_LEN'));
  expect(MAX_POST_CONDITIONS).toBe(of('MAX_POST_CONDITIONS'));
  expect(MAX_TRAILER_BYTES).toBe(of('MAX_TRAILER_BYTES'));
  expect(MAX_SHA256_SEGMENTS).toBe(of('MAX_SHA256_SEGMENTS'));
  expect(MAX_OUTPUT_SEGMENTS).toBe(of('MAX_OUTPUT_SEGMENTS'));
  expect(GRANT_ACCOUNT_HEADER_LENGTH).toBe(200);
  expect(MAX_GRANT_STATE_LENGTH).toBe(128);
  expect(MAX_BOUND_PARAMS_BYTES).toBe(1_024);
  expect(accountRs).toContain(`assert!(TEMPLATE_ACCOUNT_HEADER_LEN == ${TEMPLATE_ACCOUNT_HEADER_LENGTH})`);
});
