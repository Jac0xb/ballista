//! Structure-aware mutations of a decoded `BVM2` payload.
//!
//! Each mutation edits a field, table record, instruction word sequence, or control-flow block,
//! then synchronizes header counts and precomputed section offsets so most mutated payloads still
//! parse cleanly and force the verifier to exercise its rules.

use arbitrary::Unstructured;

use crate::{
    checker::{op, INSTRUCTIONS_SYSVAR, NONE, ROW_BIT, SYSTEM_PROGRAM},
    model::{
        pack_b4, pack_r3, unpack_b4, word_len, Account, Cpi, CpiAccount, Input as ModelInput,
        Program, Segment,
    },
};

/// A stream of choices: libFuzzer's seed in the custom mutator, input bytes in `structured`.
pub trait Source {
    fn word(&mut self) -> u64;

    /// A number below `bound`, or 0 when `bound` is 0.
    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.word() % bound as u64) as usize
        }
    }

    fn byte(&mut self) -> u8 {
        self.word() as u8
    }

    /// True `numerator` times in `denominator`.
    fn chance(&mut self, numerator: usize, denominator: usize) -> bool {
        self.below(denominator) < numerator
    }

    fn pick<T: Copy>(&mut self, options: &[T]) -> Option<T> {
        (!options.is_empty()).then(|| options[self.below(options.len())])
    }
}

/// xorshift64*, seeded by libFuzzer.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9e37_79b9_7f4a_7c15 | 1)
    }
}

impl Source for Rng {
    fn word(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

/// Input bytes read through `arbitrary`. Zero once exhausted so every stream terminates.
pub struct Input<'a, 'b>(pub &'b mut Unstructured<'a>);

impl Source for Input<'_, '_> {
    fn word(&mut self) -> u64 {
        if self.0.is_empty() {
            return 0;
        }
        self.0.arbitrary::<u64>().unwrap_or(0)
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound <= 1 || self.0.is_empty() {
            return 0;
        }
        self.0.int_in_range(0..=bound - 1).unwrap_or(0)
    }

    fn byte(&mut self) -> u8 {
        self.0.arbitrary::<u8>().unwrap_or(0)
    }
}

const MAX_ACCOUNTS: usize = 72;
const MAX_CODE_WORDS: usize = 1_040;
const MAX_TABLE: usize = 300;
const MAX_PUBKEYS: usize = 130;
const MAX_CONSTS: usize = 130;
const MAX_BLOB: usize = 3_000;

/// Instruction boundaries `(pc, word_len)` walked sequentially through `p.code`.
fn instruction_spans(code: &[u32]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut pc = 0;
    while pc < code.len() {
        let len = word_len(code[pc]).unwrap_or(1).min(code.len() - pc);
        spans.push((pc, len));
        pc += len;
    }
    spans
}

fn reg_in_bank(p: &Program, bank: u8, s: &mut impl Source) -> u8 {
    let count = p.header.regs_for_bank(bank);
    match s.below(10) {
        0 => NONE,
        1 => count as u8,
        2 => s.byte(),
        _ => s.below(count.max(1)) as u8,
    }
}

pub fn account_ref(p: &Program, s: &mut impl Source) -> u8 {
    let fixed = p.fixed_count();
    let stride = p.stride();
    match s.below(10) {
        0 => NONE,
        1 => fixed as u8,
        2 => ROW_BIT | stride as u8,
        3 => s.byte(),
        4..=5 if stride > 0 => ROW_BIT | s.below(stride) as u8,
        _ => s.below(fixed.max(1)) as u8,
    }
}

/// Synthesizes a 1-, 2-, or 3-word `BVM2` instruction.
fn synth_instruction(p: &Program, s: &mut impl Source) -> Vec<u32> {
    let opcode = if s.chance(1, 32) {
        s.pick(&[0u8, 43, 44, 0xFF]).unwrap_or(0)
    } else {
        1 + s.below(42) as u8
    };
    let w64 = |s: &mut _| reg_in_bank(p, 0, s);
    let w128 = |s: &mut _| reg_in_bank(p, 1, s);
    let pk = |s: &mut _| reg_in_bank(p, 2, s);
    let bytes = |s: &mut _| reg_in_bank(p, 3, s);

    match opcode {
        op::LOAD_INPUT => {
            let inp = if s.chance(1, 3) {
                ROW_BIT | s.below(p.header.row_inputs as usize + 1) as u8
            } else {
                s.below(p.header.fixed_inputs as usize + 1) as u8
            };
            vec![pack_b4(opcode, w64(s), inp, 0)]
        }
        op::CONST => match s.below(7) as u8 {
            0 => vec![pack_b4(opcode, 0, w64(s), s.below(3) as u8)],
            k @ (1 | 2) => vec![pack_b4(
                opcode,
                k,
                w64(s),
                s.below(p.consts_u64.len() + 1) as u8,
            )],
            3 => vec![pack_b4(
                opcode,
                3,
                pk(s),
                s.below(p.pubkeys.len() + 1) as u8,
            )],
            k @ (4 | 5) => {
                let off = (s.below(p.blob.len() + 1) as u16).to_le_bytes();
                let len = 16u16.to_le_bytes();
                vec![
                    pack_b4(opcode, k, w128(s), 0),
                    pack_b4(off[0], off[1], len[0], len[1]),
                ]
            }
            _ => {
                let off = (s.below(p.blob.len() + 1) as u16).to_le_bytes();
                let len = (s.below(33) as u16).to_le_bytes();
                vec![
                    pack_b4(opcode, 6, bytes(s), 0),
                    pack_b4(off[0], off[1], len[0], len[1]),
                ]
            }
        },
        op::MOVE => {
            let bank = s.below(4) as u8;
            vec![pack_b4(
                opcode,
                bank,
                reg_in_bank(p, bank, s),
                reg_in_bank(p, bank, s),
            )]
        }
        op::ALU_64 => {
            let sub = s.below(26) as u8;
            let imm = sub < 19 && s.chance(1, 3);
            let dst = w64(s) & 0x3F;
            let a = w64(s) & 0x3F;
            let b = if imm || sub >= 21 { 0 } else { w64(s) & 0x3F };
            if imm {
                vec![pack_r3(opcode, dst, a, 0, sub | 0x20), s.word() as u32]
            } else {
                vec![pack_r3(opcode, dst, a, b, sub)]
            }
        }
        op::ALU_128 => {
            let sub = s.below(31) as u8;
            let imm = sub < 19 && s.chance(1, 3);
            let dst = w128(s) & 0x3F;
            let a = w128(s) & 0x3F;
            let b = if imm || sub >= 19 { 0 } else { w128(s) & 0x3F };
            if imm {
                vec![pack_r3(opcode, dst, a, 0, sub | 0x20), s.word() as u32]
            } else {
                vec![pack_r3(opcode, dst, a, b, sub)]
            }
        }
        op::MUL_DIV => {
            let flags = s.below(4) as u8;
            let bank = if flags & 2 != 0 { 1 } else { 0 };
            vec![
                pack_b4(opcode, flags, reg_in_bank(p, bank, s), reg_in_bank(p, bank, s)),
                pack_b4(reg_in_bank(p, bank, s), reg_in_bank(p, bank, s), 0, 0),
            ]
        }
        op::POW10 => vec![pack_b4(opcode, s.below(2) as u8, w64(s), w64(s))],
        op::SIGNED_DELTA => {
            let mode = s.below(4) as u8;
            vec![pack_r3(opcode, w64(s) & 0x3F, w64(s) & 0x3F, w64(s) & 0x3F, mode)]
        }
        op::CMP_64 | op::CMP_128 => {
            let sub = (s.below(6) as u8) | if s.chance(1, 2) { 0x08 } else { 0 };
            let imm = s.chance(1, 3);
            let dst = w64(s) & 0x3F;
            let bank = if opcode == op::CMP_64 { 0 } else { 1 };
            let a = reg_in_bank(p, bank, s) & 0x3F;
            if imm {
                vec![pack_r3(opcode, dst, a, 0, sub | 0x20), s.word() as u32]
            } else {
                let b = reg_in_bank(p, bank, s) & 0x3F;
                vec![pack_r3(opcode, dst, a, b, sub)]
            }
        }
        op::EQ_FIXED => {
            let sub = s.below(4) as u8;
            let bank = if sub & 1 != 0 { 3 } else { 2 };
            vec![pack_r3(
                opcode,
                w64(s) & 0x3F,
                reg_in_bank(p, bank, s) & 0x3F,
                reg_in_bank(p, bank, s) & 0x3F,
                sub,
            )]
        }
        op::SELECT => {
            let bank = s.below(4) as u8;
            vec![
                pack_b4(opcode, bank, reg_in_bank(p, bank, s), w64(s)),
                pack_b4(reg_in_bank(p, bank, s), reg_in_bank(p, bank, s), 0, 0),
            ]
        }
        op::REQUIRE | op::BREAK_IF => vec![pack_b4(opcode, w64(s), 0, 0)],
        op::IF => {
            let skip = (3 + s.below(4) as u16).to_le_bytes();
            vec![pack_b4(opcode, w64(s), skip[0], skip[1])]
        }
        op::ELSE => {
            let skip = (3 + s.below(4) as u16).to_le_bytes();
            vec![pack_b4(opcode, 0, skip[0], skip[1])]
        }
        op::ENDIF => vec![pack_b4(opcode, 0, 0, 0)],
        op::FOREACH => {
            let body = (1 + s.below(4) as u16).to_le_bytes();
            vec![pack_b4(opcode, 0, body[0], body[1])]
        }
        op::REPEAT => {
            let body = (1 + s.below(4) as u16).to_le_bytes();
            vec![
                pack_b4(opcode, w64(s), 1 + s.below(5) as u8, 0),
                pack_b4(body[0], body[1], 0, 0),
            ]
        }
        op::ACCOUNT_META => {
            let sub = s.below(15) as u8;
            let arg = match sub {
                6 | 8..=14 => 0,
                7 => s.below(p.header.account_groups as usize + 1) as u8,
                _ => account_ref(p, s),
            };
            let dst = if sub <= 1 || matches!(sub, 8..=10) {
                pk(s)
            } else {
                w64(s)
            };
            vec![pack_b4(opcode, sub, dst, arg)]
        }
        op::READ_ACCOUNT => {
            let kind = s.below(11) as u8;
            let dyn_off = s.chance(1, 3);
            let sub = kind | if dyn_off { 0x80 } else { 0 };
            let acct = account_ref(p, s);
            let w1 = if kind == 10 {
                let len = (1 + s.below(16) as u16).to_le_bytes();
                if dyn_off {
                    pack_b4(w64(s), 0, len[0], len[1])
                } else {
                    pack_b4(0, 0, len[0], len[1])
                }
            } else if dyn_off {
                pack_b4(w64(s), 0, 0, 0)
            } else {
                pack_b4(s.below(32) as u8, 0, 0, 0)
            };
            vec![pack_b4(opcode, sub, w64(s), acct), w1]
        }
        op::REVALIDATE_ACCOUNT => vec![pack_b4(opcode, account_ref(p, s), 0, 0)],
        op::READ_BYTES => {
            let kind = s.below(10) as u8;
            vec![
                pack_b4(opcode, kind, w64(s), bytes(s)),
                pack_b4(s.below(16) as u8, 0, 0, 0),
            ]
        }
        op::SLICE_BYTES => vec![
            pack_b4(opcode, 0, bytes(s), bytes(s)),
            pack_b4(0, 0, s.below(16) as u8, 0),
        ],
        op::BYTES_LEN => vec![pack_b4(opcode, w64(s), bytes(s), 0)],
        op::CAPTURE_RETURN_DATA => {
            let prog = if s.chance(1, 2) { NONE } else { account_ref(p, s) };
            vec![pack_b4(opcode, bytes(s), prog, 0)]
        }
        op::SHA256 => {
            let start = (s.below(p.segments.len() + 1) as u16).to_le_bytes();
            vec![
                pack_b4(opcode, pk(s), 1 + s.below(3) as u8, 0),
                pack_b4(start[0], start[1], 0, 0),
            ]
        }
        op::VERIFY_MERKLE => vec![
            pack_b4(opcode, s.below(2) as u8, w64(s), pk(s)),
            pack_b4(pk(s), bytes(s), 0, 0),
        ],
        op::DERIVE_PDA => {
            let start = (s.below(p.segments.len() + 1) as u16).to_le_bytes();
            vec![
                pack_b4(opcode, 0, pk(s), account_ref(p, s)),
                pack_b4(start[0], start[1], 1 + s.below(3) as u8, 0),
            ]
        }
        op::CREATE_PDA => {
            let start = (s.below(p.segments.len() + 1) as u16).to_le_bytes();
            vec![
                pack_b4(opcode, 0, pk(s), account_ref(p, s)),
                pack_b4(start[0], start[1], 1 + s.below(3) as u8, w64(s)),
            ]
        }
        op::CLOCK => vec![pack_b4(opcode, s.below(3) as u8, w64(s), 0)],
        op::IX_META => vec![
            pack_b4(opcode, s.below(7) as u8, w64(s), account_ref(p, s)),
            pack_b4(w64(s), w64(s), 0, 0),
        ],
        op::IX_READ => vec![
            pack_b4(opcode, s.below(11) as u8, w64(s), account_ref(p, s)),
            pack_b4(w64(s), w64(s), 0, 0),
        ],
        op::INVOKE | op::INVOKE_VAULT_SIGNED => {
            let cpi = s.below(p.cpis.len() + 1) as u8;
            let cond = if s.chance(1, 2) { NONE } else { w64(s) };
            vec![pack_b4(opcode, cpi, cond, 0)]
        }
        op::GUARD_SIGNER_GROUP => vec![
            pack_b4(
                opcode,
                s.below(4) as u8,
                s.below(p.header.account_groups as usize + 1) as u8,
                account_ref(p, s),
            ),
            s.word() as u32,
            s.word() as u32,
        ],
        op::EMIT | op::SET_RETURN_DATA => {
            let start = (s.below(p.segments.len() + 1) as u16).to_le_bytes();
            vec![
                pack_b4(opcode, 0, 1 + s.below(3) as u8, 0),
                pack_b4(start[0], start[1], 0, 0),
            ]
        }
        op::READ_BOUND_PARAM => {
            let kind = s.below(11) as u8;
            let dyn_off = s.chance(1, 3);
            let dyn_len = kind == 10 && s.chance(1, 3);
            let sub = kind | if dyn_off { 0x80 } else { 0 } | if dyn_len { 0x40 } else { 0 };
            let dst = match kind {
                7 | 8 => w128(s),
                9 => pk(s),
                10 => bytes(s),
                _ => w64(s),
            };
            let (o0, o1) = if dyn_off {
                (w64(s), 0)
            } else {
                let [a, b] = (s.below(64) as u16).to_le_bytes();
                (a, b)
            };
            let (l0, l1) = if kind != 10 {
                (0, 0)
            } else if dyn_len {
                (w64(s), 0)
            } else {
                let [a, b] = (1 + s.below(32) as u16).to_le_bytes();
                (a, b)
            };
            vec![pack_b4(opcode, sub, dst, 0), pack_b4(o0, o1, l0, l1)]
        }
        op::READ_GRANT_STATE | op::WRITE_GRANT_STATE => {
            let kind = s.below(10) as u8;
            let reg = match kind {
                7 | 8 => w128(s),
                9 => pk(s),
                _ => w64(s),
            };
            let [o0, o1] = (s.below(128) as u16).to_le_bytes();
            vec![pack_b4(opcode, kind, reg, 0), pack_b4(o0, o1, 0, 0)]
        }
        op::DUTCH_BOUNTY => {
            let explicit = s.chance(1, 2);
            let flags = u8::from(explicit);
            let ready = if explicit { w64(s) } else { 0 };
            vec![
                pack_b4(opcode, flags, w64(s), w64(s)),
                pack_b4(w64(s), w64(s), ready, 0),
            ]
        }
        _ => vec![pack_b4(opcode, s.byte(), s.byte(), s.byte())],
    }
}

fn code_word_field(p: &mut Program, s: &mut impl Source) {
    if p.code.is_empty() {
        return;
    }
    let idx = s.below(p.code.len());
    match s.below(5) {
        0 => {
            // Mutate a byte within a code word.
            let mut bytes = p.code[idx].to_le_bytes();
            bytes[s.below(4)] = s.byte();
            p.code[idx] = u32::from_le_bytes(bytes);
        }
        1 => p.code[idx] ^= 1u32 << s.below(32),
        2 => {
            // Replace an entire instruction at a boundary with a newly synthesized one.
            let spans = instruction_spans(&p.code);
            if let Some((pc, len)) = s.pick(&spans) {
                let replacement = synth_instruction(p, s);
                if p.code.len() - len + replacement.len() <= MAX_CODE_WORDS {
                    p.code.splice(pc..pc + len, replacement);
                }
            }
        }
        3 => {
            // Flip a byte by +/- 1.
            let mut bytes = p.code[idx].to_le_bytes();
            let pos = s.below(4);
            bytes[pos] = bytes[pos].wrapping_add(if s.chance(1, 2) { 1 } else { 255 });
            p.code[idx] = u32::from_le_bytes(bytes);
        }
        _ => {
            p.code[idx] = s.word() as u32;
        }
    }
}

fn insert_instr(p: &mut Program, s: &mut impl Source) {
    let spans = instruction_spans(&p.code);
    let at = if spans.is_empty() || s.chance(1, 4) {
        p.code.len()
    } else {
        spans[s.below(spans.len())].0
    };
    let words = synth_instruction(p, s);
    if p.code.len() + words.len() > MAX_CODE_WORDS {
        return;
    }
    p.code.splice(at..at, words);
}

fn delete_instr(p: &mut Program, s: &mut impl Source) {
    let spans = instruction_spans(&p.code);
    if spans.len() <= 1 {
        return;
    }
    let (pc, len) = spans[s.below(spans.len())];
    p.code.drain(pc..pc + len);
}

fn account_field(p: &mut Program, s: &mut impl Source) {
    if p.accounts.is_empty() {
        return;
    }
    let pubkeys = p.pubkeys.len();
    let blob = p.blob.len();
    let idx = s.below(p.accounts.len());
    let acct = &mut p.accounts[idx];
    match s.below(9) {
        0 => acct.flags ^= 1 << s.below(6),
        1 => acct.flags = s.byte(),
        2 => acct.address = if s.chance(1, 2) { NONE } else { s.below(pubkeys + 1) as u8 },
        3 => acct.owner_a = if s.chance(1, 2) { NONE } else { s.below(pubkeys + 1) as u8 },
        4 => acct.owner_b = if s.chance(1, 2) { NONE } else { s.below(pubkeys + 1) as u8 },
        5 => {
            acct.min_len = s
                .pick(&[0u32, 1, 8, 16, 32, 64, 82, 165, 1_024, u32::MAX])
                .unwrap_or(0)
        }
        6 => acct.disc_offset = s.below(64) as u16,
        7 => {
            acct.disc_blob_offset = s.below(blob + 1) as u16;
            acct.disc_len = s.below(10) as u8;
        }
        _ => acct.reserved[s.below(3)] = s.byte(),
    }
}

fn input_field(p: &mut Program, s: &mut impl Source) {
    if p.inputs.is_empty() {
        return;
    }
    let idx = s.below(p.inputs.len());
    let inp = &mut p.inputs[idx];
    match s.below(3) {
        0 => inp.input_type = s.below(12) as u8,
        1 => inp.reserved = s.byte(),
        _ => inp.max_len = s.pick(&[0u16, 1, 16, 64, 1_024, 1_025]).unwrap_or(0),
    }
}

fn cpi_field(p: &mut Program, s: &mut impl Source) {
    if p.cpis.is_empty() {
        return;
    }
    let groups = p.header.account_groups;
    let records = p.cpi_accounts.len();
    let segments = p.segments.len();
    let program = account_ref(p, s);
    let idx = s.below(p.cpis.len());
    let cpi = &mut p.cpis[idx];
    match s.below(8) {
        0 => cpi.program = program,
        1 => cpi.group = if s.chance(1, 2) { NONE } else { s.below(groups as usize + 1) as u8 },
        2 => cpi.account_start = s.below(records + 1) as u16,
        3 => cpi.account_len = s.pick(&[0u8, 1, 2, 3, 64, 65]).unwrap_or(1),
        4 => cpi.segment_start = s.below(segments + 1) as u16,
        5 => cpi.segment_len = s.below(4) as u8,
        6 => {
            cpi.max_data_len = match s.below(4) {
                0 => cpi.max_data_len.wrapping_add(1),
                1 => cpi.max_data_len.wrapping_sub(1),
                2 => 4_096,
                _ => 4_097,
            }
        }
        _ => cpi.reserved[s.below(2)] = s.byte(),
    }
}

fn cpi_account_field(p: &mut Program, s: &mut impl Source) {
    if p.cpi_accounts.is_empty() {
        return;
    }
    let account = account_ref(p, s);
    let idx = s.below(p.cpi_accounts.len());
    let rec = &mut p.cpi_accounts[idx];
    match s.below(5) {
        0 => rec.account = account,
        1 => rec.flags ^= 1 << s.below(6),
        2 => rec.flags = s.byte(),
        3 => rec.flags = 0x0A, // WRITABLE | DYNAMIC_WRITABLE conflict
        _ => rec.flags = 0x21, // SIGNER | VAULT_SIGNER conflict
    }
}

fn segment_field(p: &mut Program, s: &mut impl Source) {
    if p.segments.is_empty() {
        return;
    }
    let blob = p.blob.len();
    let reg = reg_in_bank(p, s.below(4) as u8, s);
    let idx = s.below(p.segments.len());
    let seg = &mut p.segments[idx];
    match s.below(6) {
        0 => seg.kind = s.below(13) as u8,
        1 => seg.register = reg,
        2 => seg.offset = s.below(blob + 1) as u16,
        3 => seg.len = s.pick(&[0u16, 1, 3, 4, 16, 32, 33]).unwrap_or(1),
        4 => seg.kind = if seg.kind == 0 { 1 + s.below(11) as u8 } else { 0 },
        _ => seg.register = NONE,
    }
}

fn header_field(p: &mut Program, s: &mut impl Source) {
    let h = &mut p.header;
    match s.below(13) {
        0 => h.regs_w64 = s.pick(&[0u8, 1, 32, 64, 65]).unwrap_or(1),
        1 => h.regs_w128 = s.pick(&[0u8, 1, 32, 33]).unwrap_or(1),
        2 => h.regs_pk = s.pick(&[0u8, 1, 32, 33]).unwrap_or(1),
        3 => h.regs_bytes = s.pick(&[0u8, 1, 32, 33]).unwrap_or(1),
        4 => h.carry_limit_w64 = s.below(h.regs_w64 as usize + 2) as u8,
        5 => h.carry_limit_w128 = s.below(h.regs_w128 as usize + 2) as u8,
        6 => h.carry_limit_pk = s.below(h.regs_pk as usize + 2) as u8,
        7 => h.carry_limit_bytes = s.below(h.regs_bytes as usize + 2) as u8,
        8 => h.max_rows = s.pick(&[0u8, 1, 2, 4, 16, 64, 65]).unwrap_or(1),
        9 => h.min_rows = s.below(h.max_rows as usize + 2) as u8,
        10 => h.flags ^= 1 << s.below(8),
        11 => h.account_groups = s.below(10) as u8,
        _ => h.batch_stride = s.below(p.accounts.len().min(17) + 1) as u8,
    }
}

fn add_or_pop_record(p: &mut Program, s: &mut impl Source) {
    match s.below(9) {
        0 if p.pubkeys.len() < MAX_PUBKEYS => {
            let key = match s.below(4) {
                0 => INSTRUCTIONS_SYSVAR,
                1 => SYSTEM_PROGRAM,
                _ => [s.byte(); 32],
            };
            p.pubkeys.push(key);
        }
        1 if p.consts_u64.len() < MAX_CONSTS => {
            p.consts_u64.push(s.word());
        }
        2 if p.accounts.len() < MAX_ACCOUNTS => {
            let pubkeys = p.pubkeys.len();
            let acct = Account {
                flags: [0, 1, 2, 4, 8, 16, 32][s.below(7)],
                address: if s.chance(1, 2) { NONE } else { s.below(pubkeys.max(1)) as u8 },
                owner_a: if s.chance(3, 4) { NONE } else { s.below(pubkeys.max(1)) as u8 },
                owner_b: NONE,
                min_len: s.pick(&[0u32, 8, 32, 165]).unwrap_or(0),
                disc_offset: 0,
                disc_blob_offset: 0,
                disc_len: 0,
                reserved: [0; 3],
            };
            let at = if s.chance(3, 4) {
                p.fixed_count()
            } else {
                p.accounts.len()
            };
            p.accounts.insert(at, acct);
        }
        3 if p.segments.len() < MAX_TABLE => {
            let seg = if s.chance(1, 2) {
                let offset = s.below(p.blob.len() + 1);
                let len = (1 + s.below(p.blob.len().saturating_sub(offset).max(1))).min(32);
                Segment {
                    kind: 0,
                    register: NONE,
                    offset: offset as u16,
                    len: len as u16,
                }
            } else {
                Segment {
                    kind: 1 + s.below(11) as u8,
                    register: reg_in_bank(p, s.below(4) as u8, s),
                    offset: 0,
                    len: 0,
                }
            };
            p.segments.push(seg);
        }
        4 if p.cpis.len() < 64 => {
            let records = p.cpi_accounts.len();
            let segments = p.segments.len();
            let a_start = s.below(records + 1);
            let s_start = s.below(segments + 1);
            let cpi = Cpi {
                program: account_ref(p, s),
                group: if s.chance(3, 4) {
                    NONE
                } else {
                    s.below(p.header.account_groups as usize + 1) as u8
                },
                account_start: a_start as u16,
                account_len: s.below(records - a_start + 1).min(4) as u8,
                segment_len: s.below(segments - s_start + 1).min(3) as u8,
                segment_start: s_start as u16,
                max_data_len: s.below(64) as u16,
                reserved: [0; 2],
            };
            p.cpis.push(cpi);
        }
        5 if p.cpi_accounts.len() < MAX_TABLE => {
            let rec = CpiAccount {
                account: account_ref(p, s),
                flags: [0, 1, 2, 3, 8, 9, 32, 34][s.below(8)],
            };
            p.cpi_accounts.push(rec);
        }
        6 if p.inputs.len() < 34 => {
            let input_type = 1 + s.below(10) as u8;
            let max_len = if input_type == 10 {
                1 + s.below(64) as u16
            } else {
                0
            };
            let inp = ModelInput {
                input_type,
                reserved: 0,
                max_len,
            };
            if s.chance(3, 4) {
                p.inputs.insert(p.header.fixed_inputs as usize, inp);
                p.header.fixed_inputs = p.header.fixed_inputs.saturating_add(1);
            } else {
                p.inputs.push(inp);
                p.header.row_inputs = p.header.row_inputs.saturating_add(1);
            }
        }
        7 if p.blob.len() < MAX_BLOB => {
            let len = 1 + s.below(16);
            for _ in 0..len {
                p.blob.push(s.byte());
            }
        }
        _ => match s.below(6) {
            0 => {
                p.pubkeys.pop();
            }
            1 => {
                p.consts_u64.pop();
            }
            2 => {
                p.segments.pop();
            }
            3 => {
                p.cpi_accounts.pop();
            }
            4 => {
                p.cpis.pop();
            }
            _ => {
                p.blob.pop();
            }
        },
    }
}

fn blob_field(p: &mut Program, s: &mut impl Source) {
    if p.blob.is_empty() {
        return;
    }
    let at = s.below(p.blob.len());
    match s.below(3) {
        0 if p.blob.len() >= at + 3 => p.blob[at..at + 3].copy_from_slice(b"BEV"),
        _ => p.blob[at] = s.byte(),
    }
}

fn control_flow_surgery(p: &mut Program, s: &mut impl Source) {
    let spans = instruction_spans(&p.code);
    let cf: Vec<(usize, u8)> = spans
        .iter()
        .filter_map(|&(pc, _)| {
            let opcode = unpack_b4(p.code[pc]).0;
            matches!(
                opcode,
                op::IF | op::ELSE | op::FOREACH | op::REPEAT | op::GUARD_SIGNER_GROUP
            )
            .then_some((pc, opcode))
        })
        .collect();
    let Some((pc, opcode)) = s.pick(&cf) else {
        return;
    };
    match opcode {
        op::IF | op::ELSE | op::FOREACH => {
            let (o, f1, f2, f3) = unpack_b4(p.code[pc]);
            let val = u16::from_le_bytes([f2, f3]);
            let next = if s.chance(1, 2) {
                val.wrapping_add(1)
            } else {
                val.wrapping_sub(1)
            };
            let [b0, b1] = next.to_le_bytes();
            p.code[pc] = pack_b4(o, f1, b0, b1);
        }
        op::REPEAT if pc + 1 < p.code.len() => {
            if s.chance(1, 2) {
                let (o, f1, _, f3) = unpack_b4(p.code[pc]);
                let max_passes = s.pick(&[0u8, 1, 2, 8, 64, 255]).unwrap_or(1);
                p.code[pc] = pack_b4(o, f1, max_passes, f3);
            } else {
                let (w0, w1, w2, w3) = unpack_b4(p.code[pc + 1]);
                let body = u16::from_le_bytes([w0, w1]).wrapping_add(if s.chance(1, 2) { 1 } else { u16::MAX });
                let [b0, b1] = body.to_le_bytes();
                p.code[pc + 1] = pack_b4(b0, b1, w2, w3);
            }
        }
        op::GUARD_SIGNER_GROUP if pc + 2 < p.code.len() => match s.below(3) {
            0 => p.code[pc + 1] ^= 1u32 << s.below(32),
            1 => p.code[pc + 2] ^= 1u32 << s.below(32),
            _ => {
                let (o, f1, f2, f3) = unpack_b4(p.code[pc]);
                p.code[pc] = pack_b4(o, f1 ^ (1 << s.below(4)), f2, f3);
            }
        },
        _ => {}
    }
}

/// Applies one random structure-aware mutation and synchronizes header counts & section offsets.
pub fn mutate(p: &mut Program, s: &mut impl Source) {
    match s.below(20) {
        0..=4 => code_word_field(p, s),
        5 => insert_instr(p, s),
        6 => delete_instr(p, s),
        7 => account_field(p, s),
        8 => input_field(p, s),
        9 => cpi_field(p, s),
        10 => cpi_account_field(p, s),
        11 | 12 => segment_field(p, s),
        13 => header_field(p, s),
        14 | 15 => add_or_pop_record(p, s),
        16 => blob_field(p, s),
        _ => control_flow_surgery(p, s),
    }
    p.sync_counts();
}
