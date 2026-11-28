//! Deterministic human-readable `BVM2` disassembler and `CapabilityManifest` formatter.
//!
//! Matches `clients/js/src/disassemble.ts` (`disassembleTemplate`) byte-for-byte.

use alloc::{format, string::String, vec::Vec};
use core::fmt::Write;

use crate::kernel::instruction_word_len;

use super::*;

const BASE58_ALPHABET: &[u8; 58] =
    b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// Deterministic Bitcoin/Solana Base58 encoder for 32-byte public keys (no external dependency).
pub fn encode_base58(bytes: &[u8; 32]) -> String {
    let mut digits = [0u8; 45];
    let mut len = 0usize;
    for &byte in bytes {
        let mut carry = byte as u32;
        for d in &mut digits[..len] {
            carry += (*d as u32) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits[len] = (carry % 58) as u8;
            len += 1;
            carry /= 58;
        }
    }
    let leading_zeros = bytes.iter().take_while(|&&b| b == 0).count();
    let mut out = String::with_capacity(leading_zeros + len);
    for _ in 0..leading_zeros {
        out.push('1');
    }
    for &d in digits[..len].iter().rev() {
        out.push(BASE58_ALPHABET[d as usize] as char);
    }
    out
}

/// Formats a [`CapabilityManifest`] into its canonical single-line summary comment.
pub fn format_manifest(manifest: &CapabilityManifest) -> String {
    let mut hash_hex = String::with_capacity(64);
    for b in &manifest.callee_set_hash {
        let _ = write!(hash_hex, "{b:02x}");
    }
    format!(
        "; MANIFEST caps=0x{:08x} wc_cu={} max_cpis={} max_cpi_accts={} callees={} hash={}",
        manifest.cap_flags(),
        manifest.worst_case_vm_cu(),
        manifest.max_expanded_cpis,
        manifest.max_cpi_accounts,
        manifest.pinned_callee_count,
        hash_hex,
    )
}

/// Disassembles a `BVM2` [`ProgramView`] (with optional [`CapabilityManifest`]) into canonical
/// deterministic UTF-8 text with `\n` line endings, matching `disassembleTemplate` byte-for-byte.
pub fn disassemble(program: &ProgramView<'_>, manifest: Option<&CapabilityManifest>) -> String {
    let mut out = String::new();
    let h = program.header;

    let _ = writeln!(
        out,
        "; BVM2 v{} flags=0x{:02x} banks(w64={}/carry={}, w128={}/carry={}, pk={}/carry={}, bytes={}/carry={}) batch(stride={}, min={}, max={}) groups={}",
        h.version(),
        h.flags(),
        h.regs_w64(),
        h.carry_limit_w64(),
        h.regs_w128(),
        h.carry_limit_w128(),
        h.regs_pk(),
        h.carry_limit_pk(),
        h.regs_bytes(),
        h.carry_limit_bytes(),
        h.batch_stride(),
        h.batch_min_iterations(),
        h.batch_max_iterations(),
        h.account_group_count(),
    );

    if let Some(m) = manifest {
        out.push_str(&format_manifest(m));
        out.push('\n');
    }

    out.push_str("ACCOUNTS:\n");
    let fixed = h.fixed_account_count();
    for (idx, c) in program.accounts.iter().enumerate() {
        let name = if idx < fixed {
            format!("a{idx}")
        } else {
            format!("r{}", idx - fixed)
        };
        let flags_str = fmt_account_flags(c.flags);
        let _ = write!(out, "  {name}: flags={flags_str}");
        if c.address_index != NO_INDEX {
            let _ = write!(out, " addr=pk{}", c.address_index);
        }
        if c.owner_a_index != NO_INDEX {
            if c.owner_b_index != NO_INDEX {
                let _ = write!(out, " owners=[pk{},pk{}]", c.owner_a_index, c.owner_b_index);
            } else {
                let _ = write!(out, " owners=[pk{}]", c.owner_a_index);
            }
        }
        if c.min_data_len() > 0 {
            let _ = write!(out, " min_len={}", c.min_data_len());
        }
        if c.disc_len() > 0 {
            let _ = write!(out, " disc@{}=", c.disc_offset());
            let start = c.disc_blob_offset();
            let end = start.saturating_add(c.disc_len()).min(program.blob.len());
            for b in &program.blob[start.min(end)..end] {
                let _ = write!(out, "{b:02x}");
            }
        }
        out.push('\n');
    }

    out.push_str("INPUTS:\n");
    let fixed_in = h.fixed_input_count();
    for (idx, inp) in program.inputs.iter().enumerate() {
        let name = if idx < fixed_in {
            format!("i{idx}")
        } else {
            format!("ri{}", idx - fixed_in)
        };
        let ty = fmt_input_type(inp);
        let _ = writeln!(out, "  {name}: {ty}");
    }

    out.push_str("CONSTS:\n");
    for (idx, c) in program.consts_u64.iter().enumerate() {
        let _ = writeln!(out, "  c{idx} = 0x{:x}", c.value());
    }

    out.push_str("PUBKEYS:\n");
    for (idx, pk) in program.pubkeys.iter().enumerate() {
        let _ = writeln!(out, "  pk{idx} = {}", encode_base58(&pk.bytes));
    }

    out.push_str("CODE:\n");
    let mut loop_ends: Vec<usize> = Vec::new();
    let mut indent_level = 0usize;
    let mut pc = 0usize;
    while pc < program.code.len() {
        while loop_ends.last().is_some_and(|&end| pc >= end) {
            loop_ends.pop();
            indent_level = indent_level.saturating_sub(1);
        }
        let w0 = u32::from_le_bytes(program.code[pc]);
        let op = (w0 & 0xFF) as u8;
        let word_len = instruction_word_len(w0)
            .filter(|&len| pc + len <= program.code.len())
            .unwrap_or(1);
        let w1 = if word_len >= 2 {
            u32::from_le_bytes(program.code[pc + 1])
        } else {
            0
        };
        let w2 = if word_len >= 3 {
            u32::from_le_bytes(program.code[pc + 2])
        } else {
            0
        };

        if matches!(op, OP_ELSE | OP_ENDIF) {
            indent_level = indent_level.saturating_sub(1);
        }

        let _ = write!(out, "  {pc:04}: ");
        for _ in 0..indent_level {
            out.push_str("  ");
        }
        out.push_str(&format_instruction(program, w0, w1, w2));
        out.push('\n');

        let (_, _, f2, f3) = unpack_b4(w0);
        match op {
            OP_IF | OP_ELSE => {
                indent_level += 1;
            }
            OP_FOREACH => {
                let body = u16::from_le_bytes([f2, f3]) as usize;
                loop_ends.push(pc.saturating_add(1).saturating_add(body));
                indent_level += 1;
            }
            OP_REPEAT => {
                let (b0, b1, _, _) = unpack_b4(w1);
                let body = u16::from_le_bytes([b0, b1]) as usize;
                loop_ends.push(pc.saturating_add(2).saturating_add(body));
                indent_level += 1;
            }
            _ => {}
        }

        pc += word_len;
    }

    out.push_str("CPIS:\n");
    for (idx, cpi) in program.cpis.iter().enumerate() {
        let group_str = match cpi.account_group() {
            Some(g) => format!("g{g}"),
            None => String::from("none"),
        };
        let _ = write!(
            out,
            "  cpi{idx}: prog={} group={group_str} max_data={} accounts=[",
            fmt_acct_ref(cpi.program_account),
            cpi.max_data_len()
        );
        let a_start = cpi.account_start();
        let a_end = a_start
            .saturating_add(cpi.account_len as usize)
            .min(program.cpi_accounts.len());
        for (i, rec) in program.cpi_accounts[a_start.min(a_end)..a_end]
            .iter()
            .enumerate()
        {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{}({})",
                fmt_acct_ref(rec.account),
                fmt_account_flags(rec.flags)
            );
        }
        out.push_str("] segments=[");
        let s_start = cpi.segment_start();
        let s_end = s_start
            .saturating_add(cpi.segment_len as usize)
            .min(program.data_segments.len());
        for (i, seg) in program.data_segments[s_start.min(s_end)..s_end]
            .iter()
            .enumerate()
        {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&fmt_segment(seg));
        }
        out.push_str("]\n");
    }

    out
}

fn fmt_account_flags(flags: u8) -> String {
    let mut parts = Vec::new();
    if (flags & ACCOUNT_SIGNER) != 0 {
        parts.push("S");
    }
    if (flags & ACCOUNT_VAULT_SIGNER) != 0 {
        parts.push("VS");
    }
    if (flags & ACCOUNT_WRITABLE) != 0 {
        parts.push("W");
    }
    if (flags & ACCOUNT_DYNAMIC_WRITABLE) != 0 {
        parts.push("DW");
    }
    if (flags & ACCOUNT_STRICT_READONLY) != 0 {
        parts.push("SRO");
    }
    if (flags & ACCOUNT_EXECUTABLE) != 0 {
        parts.push("X");
    }
    if parts.is_empty() {
        String::from("-")
    } else {
        parts.join("|")
    }
}

fn fmt_input_type(inp: &InputDescriptor) -> String {
    match inp.input_type {
        INPUT_BOOL => String::from("bool"),
        INPUT_U8 => String::from("u8"),
        INPUT_U16 => String::from("u16"),
        INPUT_U32 => String::from("u32"),
        INPUT_I32 => String::from("i32"),
        INPUT_U64 => String::from("u64"),
        INPUT_I64 => String::from("i64"),
        INPUT_U128 => String::from("u128"),
        INPUT_PUBKEY => String::from("pubkey"),
        INPUT_BYTES => format!("bytes({})", inp.max_len()),
        other => format!("type{other}"),
    }
}

fn fmt_reg(bank: u8, reg: u8) -> String {
    match bank {
        BANK_W64 => format!("w{reg}"),
        BANK_W128 => format!("q{reg}"),
        BANK_PK => format!("k{reg}"),
        _ => format!("b{reg}"),
    }
}

fn fmt_acct_ref(r: u8) -> String {
    if (r & ITERATION_ACCOUNT_BIT) == 0 {
        format!("a{r}")
    } else {
        format!("r{}", r & !ITERATION_ACCOUNT_BIT)
    }
}

fn fmt_input_ref(r: u8) -> String {
    if (r & ITERATION_INPUT_BIT) == 0 {
        format!("i{r}")
    } else {
        format!("ri{}", r & !ITERATION_INPUT_BIT)
    }
}

fn fmt_read_kind_upper(kind: u8) -> &'static str {
    match kind {
        READ_BOOL => "BOOL",
        READ_U8 => "U8",
        READ_U16 => "U16",
        READ_U32 => "U32",
        READ_I32 => "I32",
        READ_U64 => "U64",
        READ_I64 => "I64",
        READ_U128 => "U128",
        READ_I128 => "I128",
        READ_PUBKEY => "PUBKEY",
        READ_BYTES => "BYTES",
        _ => "UNKNOWN",
    }
}

fn read_kind_dst_bank(kind: u8) -> u8 {
    match kind {
        READ_U128 | READ_I128 => BANK_W128,
        READ_PUBKEY => BANK_PK,
        READ_BYTES => BANK_BYTES,
        _ => BANK_W64,
    }
}

fn fmt_segment(seg: &DataSegment) -> String {
    match seg.kind {
        DATA_LITERAL => format!("lit({}+{})", seg.offset(), seg.len()),
        DATA_REG_U8 => format!("u8(w{})", seg.register),
        DATA_REG_U16 => format!("u16(w{})", seg.register),
        DATA_REG_U32 => format!("u32(w{})", seg.register),
        DATA_REG_I32 => format!("i32(w{})", seg.register),
        DATA_REG_U64 => format!("u64(w{})", seg.register),
        DATA_REG_I64 => format!("i64(w{})", seg.register),
        DATA_REG_U128 => format!("u128(q{})", seg.register),
        DATA_REG_I128 => format!("i128(q{})", seg.register),
        DATA_REG_PUBKEY => format!("pk(k{})", seg.register),
        DATA_REG_BOOL => format!("bool(w{})", seg.register),
        DATA_REG_BYTES => format!("bytes(b{})", seg.register),
        other => format!("seg?{other}"),
    }
}

fn fmt_cmp_cc(cc: u8) -> &'static str {
    match cc {
        CMP_EQ => "EQ",
        CMP_NE => "NE",
        CMP_LT => "LT",
        CMP_LTE => "LTE",
        CMP_GT => "GT",
        CMP_GTE => "GTE",
        _ => "?",
    }
}

fn format_instruction(program: &ProgramView<'_>, w0: u32, w1: u32, w2: u32) -> String {
    let (op, _, _, _) = unpack_b4(w0);
    match op {
        OP_LOAD_INPUT..=OP_SELECT => format_alu_and_cmp(program, w0, w1),
        OP_REQUIRE..=OP_ACCOUNT_META => format_control_and_meta(w0, w1),
        OP_READ_ACCOUNT..=OP_IX_READ => format_reads_and_crypto(w0, w1),
        OP_INVOKE..=OP_DUTCH_BOUNTY => format_cpi_output_and_vault(w0, w1, w2),
        _ => format!("UNKNOWN_{op}"),
    }
}

#[inline(never)]
fn format_alu_and_cmp(program: &ProgramView<'_>, w0: u32, w1: u32) -> String {
    let (op, f1, f2, f3) = unpack_b4(w0);
    let (_, dst, a, b, sub) = unpack_r3(w0);
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);

    match op {
        OP_LOAD_INPUT => {
            let bank = program
                .input_descriptor(f2, true)
                .and_then(|d| input_type_reg_type(d.input_type))
                .map_or(BANK_W64, RegType::bank);
            format!("LOAD_INPUT {}, {}", fmt_reg(bank, f1), fmt_input_ref(f2))
        }
        OP_CONST => match f1 {
            CONST_BOOL => format!("CONST_BOOL w{f2}, {}", f3 != 0),
            CONST_U64 => format!("CONST_U64 w{f2}, c{f3}"),
            CONST_I64 => format!("CONST_I64 w{f2}, c{f3}"),
            CONST_PUBKEY => format!("CONST_PUBKEY k{f2}, pk{f3}"),
            CONST_U128 => {
                let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                format!("CONST_U128 q{f2}, blob[{off}..{}]", off + len)
            }
            CONST_I128 => {
                let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                format!("CONST_I128 q{f2}, blob[{off}..{}]", off + len)
            }
            CONST_BYTES => {
                let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                format!("CONST_BYTES b{f2}, blob[{off}..{}]", off + len)
            }
            _ => format!("CONST_{f1} {f2}, {f3}"),
        },
        OP_MOVE => format!("MOVE {}, {}", fmt_reg(f1, f2), fmt_reg(f1, f3)),
        OP_ALU_64 => {
            let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
            let alu_op = sub & ALU_SUB_MASK;
            let (name, is_signed, is_unary) = match alu_op {
                ALU64_ADD_U64 => ("ADD_U64", false, false),
                ALU64_SUB_U64 => ("SUB_U64", false, false),
                ALU64_MUL_U64 => ("MUL_U64", false, false),
                ALU64_DIV_U64 => ("DIV_U64", false, false),
                ALU64_REM_U64 => ("REM_U64", false, false),
                ALU64_MIN_U64 => ("MIN_U64", false, false),
                ALU64_MAX_U64 => ("MAX_U64", false, false),
                ALU64_SHL_U64 => ("SHL_U64", false, false),
                ALU64_SHR_U64 => ("SHR_U64", false, false),
                ALU64_BIT_AND_U64 => ("BIT_AND_U64", false, false),
                ALU64_BIT_OR_U64 => ("BIT_OR_U64", false, false),
                ALU64_BIT_XOR_U64 => ("BIT_XOR_U64", false, false),
                ALU64_ADD_I64 => ("ADD_I64", true, false),
                ALU64_SUB_I64 => ("SUB_I64", true, false),
                ALU64_MUL_I64 => ("MUL_I64", true, false),
                ALU64_DIV_I64 => ("DIV_I64", true, false),
                ALU64_REM_I64 => ("REM_I64", true, false),
                ALU64_MIN_I64 => ("MIN_I64", true, false),
                ALU64_MAX_I64 => ("MAX_I64", true, false),
                ALU64_BOOL_AND => ("BOOL_AND", false, false),
                ALU64_BOOL_OR => ("BOOL_OR", false, false),
                ALU64_BOOL_NOT => ("BOOL_NOT", false, true),
                ALU64_CAST_U64_TO_I64 => ("CAST_U64_TO_I64", false, true),
                ALU64_CAST_I64_TO_U64 => ("CAST_I64_TO_U64", false, true),
                ALU64_NEG_I64 => ("NEG_I64", true, true),
                ALU64_ABS_I64 => ("ABS_I64", true, true),
                _ => return format!("ALU64_{alu_op} w{dst}, w{a}, w{b}"),
            };
            if is_unary {
                format!("{name} w{dst}, w{a}")
            } else if imm {
                if is_signed {
                    format!("{name} w{dst}, w{a}, {}", w1 as i32)
                } else {
                    format!("{name} w{dst}, w{a}, {w1}")
                }
            } else {
                format!("{name} w{dst}, w{a}, w{b}")
            }
        }
        OP_ALU_128 => {
            let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
            let alu_op = sub & ALU_SUB_MASK;
            let (name, dst_bank, a_bank, b_bank, is_signed, is_unary) = match alu_op {
                ALU128_ADD_U128 => ("ADD_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_SUB_U128 => ("SUB_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_MUL_U128 => ("MUL_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_DIV_U128 => ("DIV_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_REM_U128 => ("REM_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_MIN_U128 => ("MIN_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_MAX_U128 => ("MAX_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_SHL_U128 => ("SHL_U128", BANK_W128, BANK_W128, BANK_W64, false, false),
                ALU128_SHR_U128 => ("SHR_U128", BANK_W128, BANK_W128, BANK_W64, false, false),
                ALU128_BIT_AND_U128 => ("BIT_AND_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_BIT_OR_U128 => ("BIT_OR_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_BIT_XOR_U128 => ("BIT_XOR_U128", BANK_W128, BANK_W128, BANK_W128, false, false),
                ALU128_ADD_I128 => ("ADD_I128", BANK_W128, BANK_W128, BANK_W128, true, false),
                ALU128_SUB_I128 => ("SUB_I128", BANK_W128, BANK_W128, BANK_W128, true, false),
                ALU128_MUL_I128 => ("MUL_I128", BANK_W128, BANK_W128, BANK_W128, true, false),
                ALU128_DIV_I128 => ("DIV_I128", BANK_W128, BANK_W128, BANK_W128, true, false),
                ALU128_REM_I128 => ("REM_I128", BANK_W128, BANK_W128, BANK_W128, true, false),
                ALU128_MIN_I128 => ("MIN_I128", BANK_W128, BANK_W128, BANK_W128, true, false),
                ALU128_MAX_I128 => ("MAX_I128", BANK_W128, BANK_W128, BANK_W128, true, false),
                ALU128_CAST_U64_TO_U128 => ("CAST_U64_TO_U128", BANK_W128, BANK_W64, BANK_W64, false, true),
                ALU128_CAST_I64_TO_U128 => ("CAST_I64_TO_U128", BANK_W128, BANK_W64, BANK_W64, false, true),
                ALU128_CAST_U64_TO_I128 => ("CAST_U64_TO_I128", BANK_W128, BANK_W64, BANK_W64, false, true),
                ALU128_CAST_I64_TO_I128 => ("CAST_I64_TO_I128", BANK_W128, BANK_W64, BANK_W64, false, true),
                ALU128_CAST_U128_TO_U64 => ("CAST_U128_TO_U64", BANK_W64, BANK_W128, BANK_W64, false, true),
                ALU128_CAST_U128_TO_I64 => ("CAST_U128_TO_I64", BANK_W64, BANK_W128, BANK_W64, false, true),
                ALU128_CAST_I128_TO_I64 => ("CAST_I128_TO_I64", BANK_W64, BANK_W128, BANK_W64, false, true),
                ALU128_CAST_I128_TO_U64 => ("CAST_I128_TO_U64", BANK_W64, BANK_W128, BANK_W64, false, true),
                ALU128_CAST_U128_TO_I128 => ("CAST_U128_TO_I128", BANK_W128, BANK_W128, BANK_W128, false, true),
                ALU128_CAST_I128_TO_U128 => ("CAST_I128_TO_U128", BANK_W128, BANK_W128, BANK_W128, false, true),
                ALU128_NEG_I128 => ("NEG_I128", BANK_W128, BANK_W128, BANK_W128, true, true),
                ALU128_ABS_I128 => ("ABS_I128", BANK_W128, BANK_W128, BANK_W128, true, true),
                _ => return format!("ALU128_{alu_op} q{dst}, q{a}, q{b}"),
            };
            if is_unary {
                format!("{name} {}, {}", fmt_reg(dst_bank, dst), fmt_reg(a_bank, a))
            } else if imm {
                if is_signed {
                    format!(
                        "{name} {}, {}, {}",
                        fmt_reg(dst_bank, dst),
                        fmt_reg(a_bank, a),
                        w1 as i32
                    )
                } else {
                    format!(
                        "{name} {}, {}, {w1}",
                        fmt_reg(dst_bank, dst),
                        fmt_reg(a_bank, a)
                    )
                }
            } else {
                format!(
                    "{name} {}, {}, {}",
                    fmt_reg(dst_bank, dst),
                    fmt_reg(a_bank, a),
                    fmt_reg(b_bank, b)
                )
            }
        }
        OP_MUL_DIV => {
            let is_u128 = (f1 & MUL_DIV_FLAG_IS_U128) != 0;
            let round_up = (f1 & MUL_DIV_FLAG_ROUND_UP) != 0;
            let bank = if is_u128 { BANK_W128 } else { BANK_W64 };
            let name = match (is_u128, round_up) {
                (false, false) => "MUL_DIV_U64",
                (false, true) => "MUL_DIV_CEIL_U64",
                (true, false) => "MUL_DIV_U128",
                (true, true) => "MUL_DIV_CEIL_U128",
            };
            format!(
                "{name} {}, {}, {}, {}",
                fmt_reg(bank, f2),
                fmt_reg(bank, f3),
                fmt_reg(bank, w1_0),
                fmt_reg(bank, w1_1)
            )
        }
        OP_POW10 => {
            if f1 == POW10_FLAG_U64 {
                format!("POW10_U64 w{f2}, w{f3}")
            } else {
                format!("POW10_U128 q{f2}, w{f3}")
            }
        }
        OP_SIGNED_DELTA => match sub {
            DELTA_U64_TO_I64 => format!("SIGNED_DELTA_U64_I64 w{dst}, w{a}, w{b}"),
            DELTA_U64_TO_I128 => format!("SIGNED_DELTA_U64_I128 q{dst}, w{a}, w{b}"),
            DELTA_I64_TO_I128 => format!("SIGNED_DELTA_I64_I128 q{dst}, w{a}, w{b}"),
            _ => format!("SIGNED_DELTA_U128_I128 q{dst}, q{a}, q{b}"),
        },
        OP_CMP_64 => {
            let cc = fmt_cmp_cc(sub & CMP_CC_MASK);
            let signed = (sub & CMP_FLAG_SIGNED) != 0;
            let is_bool = (sub & CMP_FLAG_BOOL) != 0;
            let imm = (sub & CMP_FLAG_IMM_RHS) != 0;
            let suffix = if is_bool {
                "BOOL"
            } else if signed {
                "I64"
            } else {
                "U64"
            };
            if imm {
                if signed {
                    format!("CMP_{cc}_{suffix} w{dst}, w{a}, {}", w1 as i32)
                } else {
                    format!("CMP_{cc}_{suffix} w{dst}, w{a}, {w1}")
                }
            } else {
                format!("CMP_{cc}_{suffix} w{dst}, w{a}, w{b}")
            }
        }
        OP_CMP_128 => {
            let cc = fmt_cmp_cc(sub & CMP_CC_MASK);
            let signed = (sub & CMP_FLAG_SIGNED) != 0;
            let imm = (sub & CMP_FLAG_IMM_RHS) != 0;
            let suffix = if signed { "I128" } else { "U128" };
            if imm {
                if signed {
                    format!("CMP_{cc}_{suffix} w{dst}, q{a}, {}", w1 as i32)
                } else {
                    format!("CMP_{cc}_{suffix} w{dst}, q{a}, {w1}")
                }
            } else {
                format!("CMP_{cc}_{suffix} w{dst}, q{a}, q{b}")
            }
        }
        OP_EQ_FIXED => {
            let is_bytes = (sub & EQ_FIXED_FLAG_BYTES) != 0;
            let is_ne = (sub & EQ_FIXED_FLAG_NE) != 0;
            let op_name = if is_ne { "NE" } else { "EQ" };
            let (ty, bank) = if is_bytes {
                ("BYTES", BANK_BYTES)
            } else {
                ("PK", BANK_PK)
            };
            format!(
                "{op_name}_{ty} w{dst}, {}, {}",
                fmt_reg(bank, a),
                fmt_reg(bank, b)
            )
        }
        OP_SELECT => format!(
            "SELECT {}, w{f3}, {}, {}",
            fmt_reg(f1, f2),
            fmt_reg(f1, w1_0),
            fmt_reg(f1, w1_1)
        ),
        _ => format!("UNKNOWN_{op}"),
    }
}

#[inline(never)]
fn format_control_and_meta(w0: u32, w1: u32) -> String {
    let (op, f1, f2, f3) = unpack_b4(w0);
    let (w1_0, w1_1, _, _) = unpack_b4(w1);

    match op {
        OP_REQUIRE => format!("REQUIRE w{f1}"),
        OP_IF => format!("IF w{f1}, skip={}", u16::from_le_bytes([f2, f3])),
        OP_ELSE => format!("ELSE skip={}", u16::from_le_bytes([f2, f3])),
        OP_ENDIF => String::from("ENDIF"),
        OP_FOREACH => format!("FOREACH words={}", u16::from_le_bytes([f2, f3])),
        OP_REPEAT => format!(
            "REPEAT w{f1}, max={f2}, words={}",
            u16::from_le_bytes([w1_0, w1_1])
        ),
        OP_BREAK_IF => format!("BREAK_IF w{f1}"),
        OP_ACCOUNT_META => match f1 {
            META_KEY => format!("ACCOUNT_KEY k{f2}, {}", fmt_acct_ref(f3)),
            META_OWNER => format!("ACCOUNT_OWNER k{f2}, {}", fmt_acct_ref(f3)),
            META_LAMPORTS => format!("ACCOUNT_LAMPORTS w{f2}, {}", fmt_acct_ref(f3)),
            META_DATA_LEN => format!("ACCOUNT_DATA_LEN w{f2}, {}", fmt_acct_ref(f3)),
            META_IS_EMPTY => format!("ACCOUNT_IS_EMPTY w{f2}, {}", fmt_acct_ref(f3)),
            META_IS_WRITABLE => format!("ACCOUNT_IS_WRITABLE w{f2}, {}", fmt_acct_ref(f3)),
            META_LOOP_INDEX => format!("LOOP_INDEX w{f2}"),
            META_GROUP_LEN => format!("GROUP_LEN w{f2}, g{f3}"),
            META_GRANT_OWNER => format!("GRANT_OWNER k{f2}"),
            META_GRANT_DELEGATE => format!("GRANT_DELEGATE k{f2}"),
            META_GRANT_CALLER => format!("GRANT_CALLER k{f2}"),
            META_GRANT_READY_SLOT => format!("GRANT_READY_SLOT w{f2}"),
            META_GRANT_EXPIRY_TS => format!("GRANT_EXPIRY_TS w{f2}"),
            META_GRANT_RUNS_USED => format!("GRANT_RUNS_USED w{f2}"),
            META_GRANT_MAX_RUNS => format!("GRANT_MAX_RUNS w{f2}"),
            _ => format!("ACCOUNT_META_{f1} w{f2}, {}", fmt_acct_ref(f3)),
        },
        _ => format!("UNKNOWN_{op}"),
    }
}

#[inline(never)]
fn format_reads_and_crypto(w0: u32, w1: u32) -> String {
    let (op, f1, f2, f3) = unpack_b4(w0);
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);

    match op {
        OP_READ_ACCOUNT => {
            let kind = f1 & READ_KIND_MASK;
            let dyn_off = (f1 & READ_FLAG_DYN_OFFSET) != 0;
            let dyn_len = (f1 & READ_FLAG_DYN_LEN) != 0;
            let off_s = if dyn_off {
                format!("w{w1_0}")
            } else {
                format!("{}", u16::from_le_bytes([w1_0, w1_1]))
            };
            if kind == READ_BYTES {
                let len_s = if dyn_len {
                    format!("w{w1_2}")
                } else {
                    format!("{}", u16::from_le_bytes([w1_2, w1_3]))
                };
                format!(
                    "READ_ACCOUNT_BYTES b{f2}, {}, off={off_s}, len={len_s}",
                    fmt_acct_ref(f3)
                )
            } else {
                format!(
                    "READ_ACCOUNT_{} {}, {}, off={off_s}",
                    fmt_read_kind_upper(kind),
                    fmt_reg(read_kind_dst_bank(kind), f2),
                    fmt_acct_ref(f3)
                )
            }
        }
        OP_REVALIDATE_ACCOUNT => format!("REVALIDATE_ACCOUNT {}", fmt_acct_ref(f1)),
        OP_READ_BYTES => {
            let kind = f1 & READ_KIND_MASK;
            let dyn_off = (f1 & READ_FLAG_DYN_OFFSET) != 0;
            let off_s = if dyn_off {
                format!("w{w1_0}")
            } else {
                format!("{}", u16::from_le_bytes([w1_0, w1_1]))
            };
            format!(
                "READ_BYTES_{} {}, b{f3}, off={off_s}",
                fmt_read_kind_upper(kind),
                fmt_reg(read_kind_dst_bank(kind), f2)
            )
        }
        OP_SLICE_BYTES => {
            let dyn_off = (f1 & SLICE_FLAG_DYN_OFFSET) != 0;
            let dyn_len = (f1 & SLICE_FLAG_DYN_LEN) != 0;
            let off_s = if dyn_off {
                format!("w{w1_0}")
            } else {
                format!("{}", u16::from_le_bytes([w1_0, w1_1]))
            };
            let len_s = if dyn_len {
                format!("w{w1_2}")
            } else {
                format!("{}", u16::from_le_bytes([w1_2, w1_3]))
            };
            format!("SLICE_BYTES b{f2}, b{f3}, off={off_s}, len={len_s}")
        }
        OP_BYTES_LEN => format!("BYTES_LEN w{f1}, b{f2}"),
        OP_CAPTURE_RETURN_DATA => {
            if f2 == NO_INDEX {
                format!("CAPTURE_RETURN_DATA b{f1}, prog=last")
            } else {
                format!("CAPTURE_RETURN_DATA b{f1}, prog={}", fmt_acct_ref(f2))
            }
        }
        OP_SHA256 => {
            let start = u16::from_le_bytes([w1_0, w1_1]) as usize;
            format!("SHA256 k{f1}, segs[{start}..{}]", start + f2 as usize)
        }
        OP_VERIFY_MERKLE => {
            let mode = if (f1 & MERKLE_FLAG_POSITIONAL) != 0 {
                "positional"
            } else {
                "sorted"
            };
            format!("VERIFY_MERKLE({mode}) w{f2}, leaf=k{f3}, root=k{w1_0}, proof=b{w1_1}")
        }
        OP_DERIVE_PDA => {
            let start = u16::from_le_bytes([w1_0, w1_1]) as usize;
            format!(
                "DERIVE_PDA k{f2}, prog={}, seeds[{start}..{}]",
                fmt_acct_ref(f3),
                start + w1_2 as usize
            )
        }
        OP_CREATE_PDA => {
            let start = u16::from_le_bytes([w1_0, w1_1]) as usize;
            format!(
                "CREATE_PDA k{f2}, prog={}, seeds[{start}..{}], bump=w{w1_3}",
                fmt_acct_ref(f3),
                start + w1_2 as usize
            )
        }
        OP_CLOCK => match f1 {
            CLOCK_SLOT => format!("CLOCK_SLOT w{f2}"),
            CLOCK_UNIX_TIMESTAMP => format!("CLOCK_UNIX_TIMESTAMP w{f2}"),
            CLOCK_EPOCH => format!("CLOCK_EPOCH w{f2}"),
            _ => format!("CLOCK_{f1} w{f2}"),
        },
        OP_IX_META => {
            let sysvar = fmt_acct_ref(f3);
            match f1 {
                IX_META_COUNT => format!("IX_COUNT w{f2}, {sysvar}"),
                IX_META_CURRENT_IDX => format!("IX_CURRENT_IDX w{f2}, {sysvar}"),
                IX_META_PROGRAM => format!("IX_PROGRAM k{f2}, {sysvar}, ix=w{w1_0}"),
                IX_META_ACCT_COUNT => format!("IX_ACCT_COUNT w{f2}, {sysvar}, ix=w{w1_0}"),
                IX_META_ACCT_KEY => {
                    format!("IX_ACCT_KEY k{f2}, {sysvar}, ix=w{w1_0}, pos=w{w1_1}")
                }
                IX_META_ACCT_FLAGS => {
                    format!("IX_ACCT_FLAGS w{f2}, {sysvar}, ix=w{w1_0}, pos=w{w1_1}")
                }
                IX_META_DATA_LEN => format!("IX_DATA_LEN w{f2}, {sysvar}, ix=w{w1_0}"),
                _ => format!("IX_IX_META_{f1} w{f2}, {sysvar}, ix=w{w1_0}"),
            }
        }
        OP_IX_READ => {
            let kind = f1 & READ_KIND_MASK;
            let dyn_len = (f1 & READ_FLAG_DYN_LEN) != 0;
            let sysvar = fmt_acct_ref(f3);
            if kind == READ_BYTES {
                let len_s = if dyn_len {
                    format!("w{w1_2}")
                } else {
                    format!("{}", u16::from_le_bytes([w1_2, w1_3]))
                };
                format!("IX_READ_BYTES b{f2}, {sysvar}, ix=w{w1_0}, off=w{w1_1}, len={len_s}")
            } else {
                format!(
                    "IX_READ_{} {}, {sysvar}, ix=w{w1_0}, off=w{w1_1}",
                    fmt_read_kind_upper(kind),
                    fmt_reg(read_kind_dst_bank(kind), f2)
                )
            }
        }
        _ => format!("UNKNOWN_{op}"),
    }
}

#[inline(never)]
fn format_cpi_output_and_vault(w0: u32, w1: u32, w2: u32) -> String {
    let (op, f1, f2, f3) = unpack_b4(w0);
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);

    match op {
        OP_INVOKE => {
            if f2 == NO_INDEX {
                format!("INVOKE cpi{f1}")
            } else {
                format!("INVOKE cpi{f1}, when=w{f2}")
            }
        }
        OP_GUARD_SIGNER_GROUP => {
            let mask = (w1 as u64) | ((w2 as u64) << 32);
            let mut flags = Vec::new();
            if (f1 & GUARD_FLAG_REQUIRE_SORTED_UNIQUE) != 0 {
                flags.push("sorted_unique");
            }
            if (f1 & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) != 0 {
                flags.push("allow_signer_writable");
            }
            if flags.is_empty() {
                format!(
                    "GUARD_SIGNER_GROUP g{f2}, signer={}, allowed=0x{mask:x}",
                    fmt_acct_ref(f3)
                )
            } else {
                format!(
                    "GUARD_SIGNER_GROUP g{f2}, signer={}, allowed=0x{mask:x}, flags={}",
                    fmt_acct_ref(f3),
                    flags.join("|")
                )
            }
        }
        OP_EMIT => {
            let start = u16::from_le_bytes([w1_0, w1_1]) as usize;
            format!("EMIT segs[{start}..{}]", start + f2 as usize)
        }
        OP_SET_RETURN_DATA => {
            let start = u16::from_le_bytes([w1_0, w1_1]) as usize;
            format!("SET_RETURN_DATA segs[{start}..{}]", start + f2 as usize)
        }
        OP_INVOKE_VAULT_SIGNED => {
            if f2 == NO_INDEX {
                format!("INVOKE_VAULT_SIGNED cpi{f1}")
            } else {
                format!("INVOKE_VAULT_SIGNED cpi{f1}, when=w{f2}")
            }
        }
        OP_READ_BOUND_PARAM => {
            let kind = f1 & READ_KIND_MASK;
            let dyn_off = (f1 & READ_FLAG_DYN_OFFSET) != 0;
            let dyn_len = (f1 & READ_FLAG_DYN_LEN) != 0;
            let off_s = if dyn_off {
                format!("w{w1_0}")
            } else {
                format!("{}", u16::from_le_bytes([w1_0, w1_1]))
            };
            if kind == READ_BYTES {
                let len_s = if dyn_len {
                    format!("w{w1_2}")
                } else {
                    format!("{}", u16::from_le_bytes([w1_2, w1_3]))
                };
                format!("READ_BOUND_PARAM_BYTES b{f2}, off={off_s}, len={len_s}")
            } else {
                format!(
                    "READ_BOUND_PARAM_{} {}, off={off_s}",
                    fmt_read_kind_upper(kind),
                    fmt_reg(read_kind_dst_bank(kind), f2)
                )
            }
        }
        OP_READ_GRANT_STATE => {
            let off = u16::from_le_bytes([w1_0, w1_1]);
            format!(
                "READ_GRANT_STATE_{} {}, off={off}",
                fmt_read_kind_upper(f1),
                fmt_reg(read_kind_dst_bank(f1), f2)
            )
        }
        OP_WRITE_GRANT_STATE => {
            let off = u16::from_le_bytes([w1_0, w1_1]);
            format!(
                "WRITE_GRANT_STATE_{} off={off}, {}",
                fmt_read_kind_upper(f1),
                fmt_reg(read_kind_dst_bank(f1), f2)
            )
        }
        OP_DUTCH_BOUNTY => {
            if (f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) != 0 {
                format!("DUTCH_BOUNTY w{f2}, min=w{f3}, max=w{w1_0}, dur=w{w1_1}, ready=w{w1_2}")
            } else {
                format!("DUTCH_BOUNTY w{f2}, min=w{f3}, max=w{w1_0}, dur=w{w1_1}, ready=grant")
            }
        }
        _ => format!("UNKNOWN_{op}"),
    }
}
