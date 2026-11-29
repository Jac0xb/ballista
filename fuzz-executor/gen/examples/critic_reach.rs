//! Reachability summary for the `BVM2` executor fuzz generator.

use std::collections::BTreeMap;

use ballista_common::kernel::instruction_word_len;
use ballista_common::template::*;
use ballista_fuzz_gen::scenario::generate_scenario;
use ballista_fuzz_gen::source::{Gen, SplitMix64};
use ballista_fuzz_gen::template::{generate_template, World};

const OPCODES: &[(u8, &str)] = &[
    (OP_LOAD_INPUT, "LOAD_INPUT"),
    (OP_CONST, "CONST"),
    (OP_MOVE, "MOVE"),
    (OP_ALU_64, "ALU_64"),
    (OP_ALU_128, "ALU_128"),
    (OP_MUL_DIV, "MUL_DIV"),
    (OP_POW10, "POW10"),
    (OP_SIGNED_DELTA, "SIGNED_DELTA"),
    (OP_CMP_64, "CMP_64"),
    (OP_CMP_128, "CMP_128"),
    (OP_EQ_FIXED, "EQ_FIXED"),
    (OP_SELECT, "SELECT"),
    (OP_REQUIRE, "REQUIRE"),
    (OP_IF, "IF"),
    (OP_ELSE, "ELSE"),
    (OP_ENDIF, "ENDIF"),
    (OP_FOREACH, "FOREACH"),
    (OP_REPEAT, "REPEAT"),
    (OP_BREAK_IF, "BREAK_IF"),
    (OP_ACCOUNT_META, "ACCOUNT_META"),
    (OP_READ_ACCOUNT, "READ_ACCOUNT"),
    (OP_REVALIDATE_ACCOUNT, "REVALIDATE_ACCOUNT"),
    (OP_READ_BYTES, "READ_BYTES"),
    (OP_SLICE_BYTES, "SLICE_BYTES"),
    (OP_BYTES_LEN, "BYTES_LEN"),
    (OP_CAPTURE_RETURN_DATA, "CAPTURE_RETURN_DATA"),
    (OP_SHA256, "SHA256"),
    (OP_VERIFY_MERKLE, "VERIFY_MERKLE"),
    (OP_DERIVE_PDA, "DERIVE_PDA"),
    (OP_CREATE_PDA, "CREATE_PDA"),
    (OP_CLOCK, "CLOCK"),
    (OP_IX_META, "IX_META"),
    (OP_IX_READ, "IX_READ"),
    (OP_INVOKE, "INVOKE"),
    (OP_GUARD_SIGNER_GROUP, "GUARD_SIGNER_GROUP"),
    (OP_EMIT, "EMIT"),
    (OP_SET_RETURN_DATA, "SET_RETURN_DATA"),
];

#[derive(Default)]
struct Tally {
    payloads: usize,
    verified: usize,
    opcode_templates: BTreeMap<u8, usize>,
    max: BTreeMap<&'static str, u64>,
}

impl Tally {
    fn max(&mut self, key: &'static str, value: u64) {
        let entry = self.max.entry(key).or_default();
        *entry = (*entry).max(value);
    }

    fn payload(&mut self, bytes: &[u8]) {
        self.payloads += 1;
        let Ok(view) = ProgramView::parse(bytes) else { return };
        let Ok(manifest) = view.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None) else { return };
        self.verified += 1;
        let header = view.header;
        self.max("payload bytes", bytes.len() as u64);
        self.max("code words", view.code.len() as u64);
        self.max("regs_w64", header.regs_w64() as u64);
        self.max("regs_w128", header.regs_w128() as u64);
        self.max("regs_pk", header.regs_pk() as u64);
        self.max("regs_bytes", header.regs_bytes() as u64);
        self.max("worst_case_vm_cu", manifest.worst_case_vm_cu() as u64);
        self.max("max_expanded_cpis", manifest.max_expanded_cpis as u64);

        let mut seen = [false; 64];
        let mut pc = 0;
        while pc < view.code.len() {
            let w0 = u32::from_le_bytes(view.code[pc]);
            let op = (w0 & 0xFF) as usize;
            if op < seen.len() {
                seen[op] = true;
            }
            let Some(wlen) = instruction_word_len(w0) else { break };
            pc += wlen;
        }
        for &(op, _) in OPCODES {
            if seen[op as usize] {
                *self.opcode_templates.entry(op).or_default() += 1;
            }
        }
    }

    fn print(&self) {
        println!("== BVM2 fuzz-executor/gen: {} payloads, {} verified", self.payloads, self.verified);
        let never: Vec<&str> = OPCODES
            .iter()
            .filter(|(op, _)| !self.opcode_templates.contains_key(op))
            .map(|(_, name)| *name)
            .collect();
        println!("opcodes never produced: {} of {}: {never:?}", never.len(), OPCODES.len());
        for (k, v) in &self.max {
            println!("  max {k}: {v}");
        }
    }
}

fn main() {
    let n: u64 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1_000);
    let world = World::new(BALLISTA_PROGRAM_ADDRESS, [0x9b; 32], TOKEN_PROGRAM_ADDRESS);
    let mut tally = Tally::default();
    let mut fell_back = 0usize;
    for seed in 0..n {
        let mut source = SplitMix64::new(seed);
        let mut gen = Gen::new(&mut source);
        let plan = generate_template(&mut gen, &world);
        fell_back += usize::from(plan.fell_back);
        tally.payload(&plan.bytes);
        let _scenario = generate_scenario(&mut gen, &world, &plan, [0x7e; 32]);
    }
    tally.print();
    println!("  generator fallbacks: {fell_back}");
}
