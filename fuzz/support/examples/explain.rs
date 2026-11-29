//! Prints a `BVM2` payload the way the harness sees it, for triage:
//!
//!     cargo run --release --manifest-path fuzz/support/Cargo.toml \
//!         --example explain -- [--structured] FILE

use std::{env, fs};

use ballista_common::template::{
    disassemble, ProgramView, TemplateError, BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE,
};
use ballista_fuzz_support::{
    ceiling, checker,
    model::{unpack_b4, word_len, Program},
    structured,
};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let structured_input = args.iter().any(|arg| arg == "--structured");
    let path = args.iter().find(|arg| !arg.starts_with("--")).expect("FILE");
    let data = fs::read(path).expect("a file");
    let bytes = if structured_input {
        structured::build(&data).expect("builds").0
    } else {
        data
    };
    println!("{} bytes", bytes.len());
    match Program::decode(&bytes) {
        Ok(program) => {
            let h = &program.header;
            println!(
                "header: magic={:?} v={} flags={:#x} fixed={} stride={} rows={}..={} inputs={}+{} \
                 groups={} banks=({}/{},{}/{},{}/{},{}/{}) consts={} words={} cpis={} pubkeys={}",
                h.magic,
                h.version,
                h.flags,
                h.fixed_accounts,
                h.batch_stride,
                h.min_rows,
                h.max_rows,
                h.fixed_inputs,
                h.row_inputs,
                h.account_groups,
                h.regs_w64,
                h.carry_limit_w64,
                h.regs_w128,
                h.carry_limit_w128,
                h.regs_pk,
                h.carry_limit_pk,
                h.regs_bytes,
                h.carry_limit_bytes,
                h.const_u64_count,
                h.code_word_count,
                h.cpi_count,
                h.pubkey_count,
            );
            for (index, account) in program.accounts.iter().enumerate() {
                println!("  account {index}: {account:?}");
            }
            for (index, input) in program.inputs.iter().enumerate() {
                println!("  input {index}: {input:?}");
            }
            for (index, c) in program.consts_u64.iter().enumerate() {
                println!("  const {index}: {c:#x}");
            }
            let mut pc = 0;
            while pc < program.code.len() {
                let w0 = program.code[pc];
                let len = word_len(w0).unwrap_or(1).min(program.code.len() - pc);
                let (op, f1, f2, f3) = unpack_b4(w0);
                println!("  {pc:4}: op={op:2} b4=({f1:3},{f2:3},{f3:3}) words={:08x?}", &program.code[pc..pc + len]);
                pc += len;
            }
            for (index, cpi) in program.cpis.iter().enumerate() {
                println!("  cpi {index}: {cpi:?}");
            }
            for (index, record) in program.cpi_accounts.iter().enumerate() {
                println!("  cpi account {index}: {record:?}");
            }
            for (index, segment) in program.segments.iter().enumerate() {
                println!("  segment {index}: {segment:?}");
            }
            println!(
                "  {} pubkeys, blob {} bytes",
                program.pubkeys.len(),
                program.blob.len()
            );
            let parsed = ProgramView::parse(&bytes);
            let verified = parsed.and_then(|v| v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None));
            println!("verify(0):  {verified:?}");
            let (effective_flags, effective_manifest) = match verified {
                Ok(m) => (0, Ok(m)),
                Err(TemplateError::VaultPolicyNotEligible(_)) => {
                    let imm = parsed.and_then(|v| {
                        v.verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
                    });
                    println!("verify(IMM): {imm:?}");
                    (TEMPLATE_FLAG_IMMUTABLE, imm)
                }
                Err(e) => (0, Err(e)),
            };
            if let (Ok(view), Ok(manifest)) = (parsed, effective_manifest) {
                println!("disassembly:\n{}", disassemble(&view, Some(&manifest)));
            }
            println!("ceiling: {:?}", ceiling::check(&program));
            println!(
                "checker: {:?}",
                checker::check(&program, bytes.len(), &BALLISTA_PROGRAM_ADDRESS, effective_flags)
            );
        }
        Err(error) => println!("does not decode: {error:?}"),
    }
}
