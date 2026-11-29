//! Negative mutations for `BVM2`: take a verified program, break exactly one rule, and require
//! `ProgramView::verify` to reject the result with that rule's exact [`TemplateError`].

use ballista_common::template::{
    pack_r3, ProgramView, TemplateError, BALLISTA_PROGRAM_ADDRESS, CAP_IMMUTABLE,
    CAP_NO_CLOCK_BRANCH, CMP_EQ, CMP_FLAG_IMM_RHS, MAX_WORST_CASE_VM_CU, READ_U64,
    TEMPLATE_FLAG_IMMUTABLE,
};

use crate::{
    ceiling::{self, Site},
    checker::{
        self, limit, op, read_scalar_kind, Ty, DYNAMIC_WRITABLE, EXECUTABLE, NONE, ROW_BIT,
        SIGNER, STRICT_READONLY, VAULT_SIGNER, WRITABLE,
    },
    model::{pack_b4, unpack_b4, word_len, Cpi, CpiAccount, Program, Segment},
};

/// One broken rule: the mutated program, template flags under which it is checked, and the exact
/// error `verify` must return.
#[derive(Clone, Debug)]
pub struct Break {
    pub rule: &'static str,
    pub program: Program,
    pub template_flags: u8,
    pub expected: TemplateError,
}

const PER_KIND: usize = 6;

fn base_template_flags(program: &Program) -> u8 {
    let bytes = program.encode();
    match ProgramView::parse(&bytes).and_then(|v| v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None)) {
        Err(TemplateError::VaultPolicyNotEligible(_)) => TEMPLATE_FLAG_IMMUTABLE,
        _ => 0,
    }
}

/// Every single-rule break that applies to `program` (a verified `BVM2` program).
pub fn breaks(program: &Program) -> Vec<Break> {
    let base_flags = base_template_flags(program);
    let mut out = Vec::new();
    privilege(program, &mut out);
    record_flags(program, &mut out);
    undeclared_account(program, &mut out);
    undeclared_program(program, &mut out);
    undeclared_group(program, &mut out);
    cpi_count(program, &mut out);
    account_writability_conflict(program, &mut out);
    carry_limit_above_regs(program, &mut out);
    read_before_write(program, &mut out);
    type_mismatch(program, &mut out);
    if_empty_skip(program, &mut out);
    break_outside_loop(program, &mut out);
    ninth_loop(program, &mut out);
    read_bounds(program, &mut out);
    capture_return_data_without_invoke(program, &mut out);
    sysvar_pin(program, &mut out);
    emit_tag(program, &mut out);
    return_data_placement(program, &mut out);
    guard_signer_group_breaks(program, &mut out);
    group_len_undeclared(program, &mut out);
    unused_byte(program, &mut out);
    cpi_segment_fields(program, &mut out);
    unreferenced_tables(program, &mut out);
    excessive_wc_cu(program, &mut out);
    vault_signer_account_breaks(program, &mut out);
    vault_cpi_breaks(program, &mut out);
    vault_grant_state_breaks(program, &mut out);
    // All single-rule breaks above inherit `base_flags` so Phase 2 vault templates isolate the
    // exact broken rule instead of tripping `VaultPolicyNotEligible(CAP_IMMUTABLE)`.
    for b in &mut out {
        b.template_flags = base_flags;
    }
    strict_vault_gate_breaks(program, base_flags, &mut out);
    out
}

/// Runs one break and panics unless `verify` rejects it with `broken.expected`.
pub fn require_rejected(broken: &Break) {
    let bytes = broken.program.encode();
    match ProgramView::parse(&bytes).and_then(|view| {
        view.verify(&BALLISTA_PROGRAM_ADDRESS, broken.template_flags, None)
    }) {
        Ok(_) => panic!(
            "verify accepted a program with one rule broken ({}); expected {:?}",
            broken.rule, broken.expected
        ),
        Err(error) if error == broken.expected => {}
        Err(error) => panic!(
            "breaking {} made verify report {error:?}; expected {:?}",
            broken.rule, broken.expected
        ),
    }
}

/// Walks valid instruction boundaries `(pc, len, opcode, in_loop, if_depth)` through `program.code`.
#[derive(Clone, Copy)]
struct Span {
    pc: usize,
    len: usize,
    op: u8,
    site: Site,
    if_depth: usize,
}

fn walk_spans(program: &Program) -> Vec<Span> {
    let mut out = Vec::new();
    walk_spans_in(&program.code, 0, program.code.len(), Site::Root, 0, &mut out);
    out
}

fn walk_spans_in(
    code: &[u32],
    start: usize,
    end: usize,
    site: Site,
    base_if: usize,
    out: &mut Vec<Span>,
) {
    let mut targets: Vec<(usize, bool)> = Vec::new();
    let mut pc = start;
    while pc < end {
        let w0 = code[pc];
        let Some(len) = word_len(w0) else {
            break;
        };
        let next = pc + len;
        if next > end {
            break;
        }
        let (opcode, _, f2, f3) = unpack_b4(w0);
        let depth = base_if + targets.len();
        if let Some((target, in_else)) = targets.last_mut() {
            if pc == *target {
                if opcode == op::ELSE && !*in_else {
                    let skip = u16::from_le_bytes([f2, f3]) as usize;
                    *target = pc + skip - 1;
                    *in_else = true;
                    out.push(Span {
                        pc,
                        len,
                        op: opcode,
                        site,
                        if_depth: depth,
                    });
                    pc = next;
                    continue;
                } else if opcode == op::ENDIF {
                    targets.pop();
                    out.push(Span {
                        pc,
                        len,
                        op: opcode,
                        site,
                        if_depth: base_if + targets.len(),
                    });
                    pc = next;
                    continue;
                }
            }
        }
        out.push(Span {
            pc,
            len,
            op: opcode,
            site,
            if_depth: depth,
        });
        match opcode {
            op::IF => {
                let skip = u16::from_le_bytes([f2, f3]) as usize;
                targets.push((pc + skip - 1, false));
                pc = next;
            }
            op::FOREACH => {
                let body = u16::from_le_bytes([f2, f3]) as usize;
                let body_end = (next + body).min(end);
                walk_spans_in(code, next, body_end, Site::Foreach, depth, out);
                pc = body_end;
            }
            op::REPEAT => {
                let (w1_0, w1_1, _, _) = unpack_b4(code[pc + 1]);
                let body = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let body_end = (next + body).min(end);
                walk_spans_in(code, next, body_end, Site::Repeat, depth, out);
                pc = body_end;
            }
            _ => pc = next,
        }
    }
}

fn first_invoke_listing(program: &Program, index: usize) -> Option<(usize, Site, usize)> {
    ceiling::invoke_sites(program).into_iter().find_map(|(pc, site)| {
        let descriptor = unpack_b4(program.code[pc]).1 as usize;
        let cpi = program.cpis.get(descriptor)?;
        let start = cpi.account_start as usize;
        (start..start + cpi.account_len as usize)
            .contains(&index)
            .then_some((pc, site, descriptor))
    })
}

/// A CPI account record passed with a privilege its slot's declaration lacks.
fn privilege(program: &Program, out: &mut Vec<Break>) {
    let mut made = 0;
    for (index, record) in program.cpi_accounts.iter().enumerate() {
        let Some((pc, site, _)) = first_invoke_listing(program, index) else {
            continue;
        };
        let Some(declared) = ceiling::declared(program, record.account, site) else {
            continue;
        };
        let is_vault_invoke = unpack_b4(program.code[pc]).0 == op::INVOKE_VAULT_SIGNED;
        for (bit, rule) in [
            (SIGNER, "privilege-signer"),
            (WRITABLE, "privilege-writable"),
            (DYNAMIC_WRITABLE, "privilege-dynamic-writable"),
            (VAULT_SIGNER, "privilege-vault-signer"),
        ] {
            if bit == VAULT_SIGNER && !is_vault_invoke {
                continue;
            }
            if (declared & bit) != 0 || (record.flags & bit) != 0 || made >= PER_KIND {
                continue;
            }
            let mut broken = program.clone();
            // Keep WRITABLE/DYNAMIC_WRITABLE and SIGNER/VAULT_SIGNER mutually exclusive on the
            // record so we isolate the privilege-ceiling check rather than the invalid-flags check.
            if bit == WRITABLE {
                broken.cpi_accounts[index].flags &= !DYNAMIC_WRITABLE;
            } else if bit == DYNAMIC_WRITABLE {
                broken.cpi_accounts[index].flags &= !WRITABLE;
            } else if bit == SIGNER {
                broken.cpi_accounts[index].flags &= !VAULT_SIGNER;
            } else if bit == VAULT_SIGNER {
                broken.cpi_accounts[index].flags &= !SIGNER;
            }
            broken.cpi_accounts[index].flags |= bit;
            out.push(Break {
                rule,
                program: broken,
                template_flags: 0,
                expected: TemplateError::InvalidCpiAccount(index),
            });
            made += 1;
        }
    }
}

/// A CPI account record carrying `EXECUTABLE`, which no record may carry.
fn record_flags(program: &Program, out: &mut Vec<Break>) {
    let mut made = 0;
    for index in 0..program.cpi_accounts.len() {
        if made >= 2 {
            break;
        }
        let Some((pc, site, _)) = first_invoke_listing(program, index) else {
            continue;
        };
        let mut broken = program.clone();
        let rec = &mut broken.cpi_accounts[index];
        let declared = ceiling::declared(program, rec.account, site).unwrap_or(0);
        if declared & EXECUTABLE == 0 {
            let desc = unpack_b4(program.code[pc]).1 as usize;
            rec.account = program.cpis[desc].program;
            rec.flags = 0;
        }
        rec.flags |= EXECUTABLE;
        out.push(Break {
            rule: "record-flags",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidCpiAccount(index),
        });
        made += 1;
    }
}

/// A CPI account record naming one past the fixed accounts.
fn undeclared_account(program: &Program, out: &mut Vec<Break>) {
    let fixed = program.header.fixed_accounts;
    if fixed >= ROW_BIT {
        return;
    }
    let mut made = 0;
    for index in 0..program.cpi_accounts.len() {
        if first_invoke_listing(program, index).is_none() || made >= PER_KIND {
            continue;
        }
        let mut broken = program.clone();
        broken.cpi_accounts[index].account = fixed;
        out.push(Break {
            rule: "undeclared-account",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidCpiAccount(index),
        });
        made += 1;
    }
}

/// An invoked descriptor whose program account is undeclared.
fn undeclared_program(program: &Program, out: &mut Vec<Break>) {
    let fixed = program.header.fixed_accounts;
    if fixed >= ROW_BIT {
        return;
    }
    let mut seen = Vec::new();
    for (pc, _) in ceiling::invoke_sites(program) {
        let descriptor = unpack_b4(program.code[pc]).1 as usize;
        if seen.contains(&descriptor) || seen.len() >= PER_KIND {
            continue;
        }
        seen.push(descriptor);
        let mut broken = program.clone();
        broken.cpis[descriptor].program = fixed;
        out.push(Break {
            rule: "undeclared-program",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidCpi(descriptor),
        });
    }
}

/// An invoked descriptor forwarding one past the declared account groups.
fn undeclared_group(program: &Program, out: &mut Vec<Break>) {
    let groups = program.header.account_groups;
    if groups >= NONE {
        return;
    }
    if let Some(&(pc, _)) = ceiling::invoke_sites(program).first() {
        let descriptor = unpack_b4(program.code[pc]).1 as usize;
        let mut broken = program.clone();
        broken.cpis[descriptor].group = groups;
        out.push(Break {
            rule: "undeclared-group",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidCpi(descriptor),
        });
    }
}

/// Loop maximum raised until worst-case CPIs exceed 64.
fn cpi_count(program: &Program, out: &mut Vec<Break>) {
    let Ok(before) = ceiling::check(program) else {
        return;
    };
    let spans = walk_spans(program);
    let mut foreach_invokes = 0usize;
    for span in &spans {
        if span.op == op::REPEAT {
            let (opcode, f1, max_passes, f3) = unpack_b4(program.code[span.pc]);
            let (w1_0, w1_1, _, _) = unpack_b4(program.code[span.pc + 1]);
            let body_end = span.pc + 2 + u16::from_le_bytes([w1_0, w1_1]) as usize;
            let body_cpis = count_block_cpis(&program.code, span.pc + 2, body_end);
            if body_cpis > 0 && (max_passes as usize) < 255 {
                let others = before.worst_case_cpis.saturating_sub(body_cpis * max_passes as usize);
                let needed = (64usize.saturating_sub(others)) / body_cpis + 1;
                if needed > max_passes as usize && needed <= 255 {
                    let mut broken = program.clone();
                    broken.code[span.pc] = pack_b4(opcode, f1, needed as u8, f3);
                    out.push(Break {
                        rule: "cpi-count-repeat",
                        program: broken,
            template_flags: 0,
                        expected: TemplateError::ExcessiveCpiExpansion,
                    });
                }
            }
        } else if span.op == op::FOREACH {
            let (_, _, f2, f3) = unpack_b4(program.code[span.pc]);
            let body_end = span.pc + 1 + u16::from_le_bytes([f2, f3]) as usize;
            foreach_invokes += count_block_cpis(&program.code, span.pc + 1, body_end);
        }
    }

    let h = &program.header;
    let max = h.max_rows as usize;
    if foreach_invokes == 0 || max == 0 {
        return;
    }
    let others = before.worst_case_cpis.saturating_sub(foreach_invokes * max);
    let needed = (64usize.saturating_sub(others)) / foreach_invokes + 1;
    let fits = h.fixed_accounts as usize + h.batch_stride as usize * needed <= limit::RUNTIME_ACCOUNTS
        && h.fixed_inputs as usize + h.row_inputs as usize * needed <= limit::INPUT_VALUES;
    if needed > max && needed <= 255 && fits {
        let mut broken = program.clone();
        broken.header.max_rows = needed as u8;
        out.push(Break {
            rule: "cpi-count-foreach",
            program: broken,
            template_flags: 0,
            expected: TemplateError::ExcessiveCpiExpansion,
        });
    }
}

fn count_block_cpis(code: &[u32], start: usize, end: usize) -> usize {
    let mut stack: Vec<(usize, bool, usize, usize)> = Vec::new();
    let mut cur = 0usize;
    let mut pc = start;
    while pc < end {
        let w0 = code[pc];
        let Some(len) = word_len(w0) else {
            break;
        };
        let (opcode, _, f2, f3) = unpack_b4(w0);
        if let Some(top) = stack.last_mut() {
            if pc == top.0 {
                if opcode == op::ELSE && !top.1 {
                    let skip = u16::from_le_bytes([f2, f3]) as usize;
                    top.3 = cur;
                    top.1 = true;
                    top.0 = pc + skip - 1;
                    cur = 0;
                    pc += len;
                    continue;
                } else if opcode == op::ENDIF {
                    let (_, _, outer, then_c) = stack.pop().unwrap();
                    cur = outer + then_c.max(cur);
                    pc += len;
                    continue;
                }
            }
        }
        match opcode {
            op::IF => {
                let skip = u16::from_le_bytes([f2, f3]) as usize;
                stack.push((pc + skip - 1, false, cur, 0));
                cur = 0;
            }
            op::INVOKE | op::INVOKE_VAULT_SIGNED => cur += 1,
            _ => {}
        }
        pc += len;
    }
    cur
}

/// Mutually exclusive writability flags set simultaneously on account 0.
fn account_writability_conflict(program: &Program, out: &mut Vec<Break>) {
    if program.accounts.is_empty() {
        return;
    }
    let mut broken = program.clone();
    broken.accounts[0].flags |= WRITABLE | STRICT_READONLY;
    out.push(Break {
        rule: "account-writability-conflict",
        program: broken,
            template_flags: 0,
        expected: TemplateError::InvalidAccountConstraint(0),
    });
}

/// `carry_limit_w64` raised above `regs_w64`.
fn carry_limit_above_regs(program: &Program, out: &mut Vec<Break>) {
    if program.header.regs_w64 as usize >= limit::REGS_W64 {
        return;
    }
    let mut broken = program.clone();
    let bad = broken.header.regs_w64 + 1;
    broken.header.carry_limit_w64 = bad;
    out.push(Break {
        rule: "carry-limit-above-regs",
        program: broken,
            template_flags: 0,
        expected: TemplateError::InvalidCarry(bad),
    });
}

/// `OP_REQUIRE` inserted at pc 0 before anything initializes `w64[0]`.
fn read_before_write(program: &Program, out: &mut Vec<Break>) {
    if program.header.regs_w64 == 0
        || program.code.len() + 1 > limit::CODE_WORDS
        || program.encode().len() + 4 > limit::PAYLOAD
    {
        return;
    }
    let mut broken = program.clone();
    broken.code.insert(0, pack_b4(op::REQUIRE, 0, 0, 0));
    broken.sync_counts();
    out.push(Break {
        rule: "read-before-write",
        program: broken,
            template_flags: 0,
        expected: TemplateError::RegisterNotInitialized(0),
    });
}

/// A root `OP_REQUIRE` (at `if_depth == 0`) pointed at a `w64` register holding `U64` or `I64`.
fn type_mismatch(program: &Program, out: &mut Vec<Break>) {
    let mut made = 0;
    for span in walk_spans(program) {
        if span.op != op::REQUIRE || span.site != Site::Root || span.if_depth != 0 || made >= 2 {
            continue;
        }
        let Some(env) = checker::root_env_before(program, span.pc) else {
            continue;
        };
        let Some(reg) = env
            .w64
            .iter()
            .position(|slot| slot.is_some_and(|s| matches!(s.ty, Ty::U64 | Ty::I64)))
        else {
            continue;
        };
        let mut broken = program.clone();
        broken.code[span.pc] = pack_b4(op::REQUIRE, reg as u8, 0, 0);
        out.push(Break {
            rule: "type-mismatch",
            program: broken,
            template_flags: 0,
            expected: TemplateError::TypeMismatch,
        });
        made += 1;
    }
}

/// An `OP_IF` with `skip = 2` (empty `then` body).
fn if_empty_skip(program: &Program, out: &mut Vec<Break>) {
    let Some(span) = walk_spans(program).into_iter().find(|s| s.op == op::IF) else {
        return;
    };
    let (opcode, cond, _, _) = unpack_b4(program.code[span.pc]);
    let [s0, s1] = 2u16.to_le_bytes();
    let mut broken = program.clone();
    broken.code[span.pc] = pack_b4(opcode, cond, s0, s1);
    out.push(Break {
        rule: "if-empty-skip",
        program: broken,
            template_flags: 0,
        expected: TemplateError::InvalidBranch(span.pc),
    });
}

/// `OP_BREAK_IF` inserted at pc 0 outside any loop.
fn break_outside_loop(program: &Program, out: &mut Vec<Break>) {
    if program.code.len() + 1 > limit::CODE_WORDS || program.encode().len() + 4 > limit::PAYLOAD {
        return;
    }
    let mut broken = program.clone();
    broken.code.insert(0, pack_b4(op::BREAK_IF, 0, 0, 0));
    broken.sync_counts();
    out.push(Break {
        rule: "break-outside-loop",
        program: broken,
            template_flags: 0,
        expected: TemplateError::InvalidLoop(0),
    });
}

/// `REPEAT` loops appended at the end of root until there are nine.
fn ninth_loop(program: &Program, out: &mut Vec<Break>) {
    let spans = walk_spans(program);
    let loops = spans
        .iter()
        .filter(|s| matches!(s.op, op::FOREACH | op::REPEAT))
        .count();
    let missing = 9usize.saturating_sub(loops);
    let regs = program.header.regs_w64 as usize;
    if missing == 0
        || regs + 2 > limit::REGS_W64
        || program.code.len() + 4 * missing > limit::CODE_WORDS
        || spans.len() + 3 * missing > limit::VM_INSTRUCTIONS
        || program.encode().len() + 16 * missing > limit::PAYLOAD
    {
        return;
    }
    let mut broken = program.clone();
    let count = regs as u8;
    let scratch = (regs + 1) as u8;
    broken.header.regs_w64 += 2;
    let mut ninth = 0;
    for _ in 0..missing {
        // Initialize `count` before each loop because `count >= carry_limit_w64` is cleared on
        // every loop exit.
        broken.code.push(pack_b4(op::CLOCK, 0, count, 0));
        ninth = broken.code.len();
        broken.code.push(pack_b4(op::REPEAT, count, 1, 0));
        broken.code.push(pack_b4(1, 0, 0, 0));
        broken.code.push(pack_b4(op::CONST, 0, scratch, 1));
    }
    broken.sync_counts();
    out.push(Break {
        rule: "ninth-loop",
        program: broken,
            template_flags: 0,
        expected: TemplateError::InvalidLoop(ninth),
    });
}

/// A static-offset `OP_READ_ACCOUNT` moved one byte past `min_len`.
fn read_bounds(program: &Program, out: &mut Vec<Break>) {
    let fixed = program.header.fixed_accounts as usize;
    let mut made = 0;
    for span in walk_spans(program) {
        if span.op != op::READ_ACCOUNT || made >= 2 {
            continue;
        }
        let (_, sub_flags, _, acct_ref) = unpack_b4(program.code[span.pc]);
        let dyn_off = (sub_flags & 0x80) != 0;
        let dyn_len = (sub_flags & 0x40) != 0;
        if dyn_off || dyn_len {
            continue;
        }
        let kind = sub_flags & 0x0F;
        let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(program.code[span.pc + 1]);
        let width = if kind == 10 {
            u16::from_le_bytes([w1_2, w1_3]) as usize
        } else {
            let Some((_, w)) = read_scalar_kind(kind) else {
                continue;
            };
            w
        };
        let slot = if acct_ref & ROW_BIT == 0 {
            acct_ref as usize
        } else {
            fixed + (acct_ref & !ROW_BIT) as usize
        };
        let Some(account) = program.accounts.get(slot) else {
            continue;
        };
        let min_len = account.min_len as usize;
        if min_len < width {
            continue;
        }
        let bad_off = min_len - width + 1;
        let Ok(bad_off_u16) = u16::try_from(bad_off) else {
            continue;
        };
        let [o0, o1] = bad_off_u16.to_le_bytes();
        let _ = (w1_0, w1_1);
        let mut broken = program.clone();
        broken.code[span.pc + 1] = pack_b4(o0, o1, w1_2, w1_3);
        out.push(Break {
            rule: "read-bounds",
            program: broken,
            template_flags: 0,
            expected: TemplateError::ReadOutOfBounds(span.pc),
        });
        made += 1;
    }
}

/// `OP_CAPTURE_RETURN_DATA(0, NO_INDEX)` inserted at pc 0 before any `OP_INVOKE`.
fn capture_return_data_without_invoke(program: &Program, out: &mut Vec<Break>) {
    if program.code.len() + 1 > limit::CODE_WORDS || program.encode().len() + 4 > limit::PAYLOAD {
        return;
    }
    let mut broken = program.clone();
    broken
        .code
        .insert(0, pack_b4(op::CAPTURE_RETURN_DATA, 0, NONE, 0));
    broken.sync_counts();
    out.push(Break {
        rule: "capture-return-data-without-invoke",
        program: broken,
            template_flags: 0,
        expected: TemplateError::InvalidReturnData(0),
    });
}

/// Flip one bit of the pinned `INSTRUCTIONS_SYSVAR_ID` pubkey.
fn sysvar_pin(program: &Program, out: &mut Vec<Break>) {
    let Some(span) = walk_spans(program)
        .into_iter()
        .find(|s| matches!(s.op, op::IX_META | op::IX_READ))
    else {
        return;
    };
    let acct = unpack_b4(program.code[span.pc]).3 as usize;
    let Some(pin) = program.accounts.get(acct).map(|a| a.address as usize) else {
        return;
    };
    if pin >= program.pubkeys.len() {
        return;
    }
    let mut broken = program.clone();
    broken.pubkeys[pin][31] ^= 1;
    out.push(Break {
        rule: "sysvar-pin",
        program: broken,
            template_flags: 0,
        expected: TemplateError::InvalidIntrospection(span.pc),
    });
}

/// First `OP_EMIT`'s literal tag rewritten to begin with `BEV`.
fn emit_tag(program: &Program, out: &mut Vec<Break>) {
    let Some(span) = walk_spans(program).into_iter().find(|s| s.op == op::EMIT) else {
        return;
    };
    let (w1_0, w1_1, _, _) = unpack_b4(program.code[span.pc + 1]);
    let start = u16::from_le_bytes([w1_0, w1_1]) as usize;
    let Some(tag) = program.segments.get(start) else {
        return;
    };
    if tag.kind != 0 || tag.len < 4 {
        return;
    }
    let mut broken = program.clone();
    let at = tag.offset as usize;
    broken.blob[at..at + 3].copy_from_slice(b"BEV");
    out.push(Break {
        rule: "emit-tag",
        program: broken,
            template_flags: 0,
        expected: TemplateError::InvalidOutput(span.pc),
    });
}

/// `OP_SET_RETURN_DATA` inserted before the first root `OP_INVOKE` (at `if_depth == 0`) and at
/// the start of the first root-level loop body.
fn return_data_placement(program: &Program, out: &mut Vec<Break>) {
    let spans = walk_spans(program);
    if program.code.len() + 2 > limit::CODE_WORDS
        || spans.len() + 1 > limit::VM_INSTRUCTIONS
        || program.encode().len() + 16 > limit::PAYLOAD
        || spans.iter().any(|s| s.op == op::SET_RETURN_DATA)
    {
        return;
    }

    let make_with_output = |at: usize| -> Program {
        let mut broken = program.clone();
        if broken.blob.is_empty() {
            broken.blob.push(1);
        }
        let seg_idx = broken.segments.len() as u16;
        broken.segments.push(Segment {
            kind: 0,
            register: NONE,
            offset: 0,
            len: 1,
        });
        let [s0, s1] = seg_idx.to_le_bytes();
        broken.code.splice(
            at..at,
            [
                pack_b4(op::SET_RETURN_DATA, 0, 1, 0),
                pack_b4(s0, s1, 0, 0),
            ],
        );
        broken
    };

    if let Some(inv) = spans.iter().find(|s| {
        matches!(s.op, op::INVOKE | op::INVOKE_VAULT_SIGNED)
            && s.site == Site::Root
            && s.if_depth == 0
    }) {
        let mut broken = make_with_output(inv.pc);
        broken.sync_counts();
        out.push(Break {
            rule: "return-data-before-invoke",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidOutput(inv.pc + 2),
        });
    }

    if let Some(lp) = spans
        .iter()
        .find(|s| matches!(s.op, op::FOREACH | op::REPEAT) && s.site == Site::Root && s.if_depth == 0)
    {
        let body_start = lp.pc + lp.len;
        let mut broken = make_with_output(body_start);
        if lp.op == op::FOREACH {
            let (o, f1, f2, f3) = unpack_b4(broken.code[lp.pc]);
            let next_body = u16::from_le_bytes([f2, f3]) + 2;
            let [b0, b1] = next_body.to_le_bytes();
            broken.code[lp.pc] = pack_b4(o, f1, b0, b1);
        } else {
            let (w0, w1, w2, w3) = unpack_b4(broken.code[lp.pc + 1]);
            let next_body = u16::from_le_bytes([w0, w1]) + 2;
            let [b0, b1] = next_body.to_le_bytes();
            broken.code[lp.pc + 1] = pack_b4(b0, b1, w2, w3);
        }
        broken.sync_counts();
        out.push(Break {
            rule: "return-data-in-loop",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidOutput(body_start),
        });
    }
}

/// `OP_GUARD_SIGNER_GROUP` breaks: undeclared group, invalid flags, disallowed `allowed_mask` bit.
fn guard_signer_group_breaks(program: &Program, out: &mut Vec<Break>) {
    let Some(span) = walk_spans(program)
        .into_iter()
        .find(|s| s.op == op::GUARD_SIGNER_GROUP)
    else {
        return;
    };
    let (opcode, flags, group, signer) = unpack_b4(program.code[span.pc]);

    if program.header.account_groups < NONE {
        let mut broken = program.clone();
        broken.code[span.pc] = pack_b4(opcode, flags, program.header.account_groups, signer);
        out.push(Break {
            rule: "guard-undeclared-group",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidAccountGroup(span.pc),
        });
    }

    {
        let mut broken = program.clone();
        broken.code[span.pc] = pack_b4(opcode, flags | 0x04, group, signer);
        out.push(Break {
            rule: "guard-invalid-flags",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidFlags(span.pc),
        });
    }

    let total_declared = program.fixed_count() + program.stride();
    if total_declared < 64 {
        let mut broken = program.clone();
        broken.code[span.pc + 2] |= 1u32 << 31; // bit 63
        out.push(Break {
            rule: "guard-disallowed-mask",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidAccountGroup(span.pc),
        });
    }
}

/// `OP_ACCOUNT_META(META_GROUP_LEN)` pointed past declared groups.
fn group_len_undeclared(program: &Program, out: &mut Vec<Break>) {
    let Some(span) = walk_spans(program)
        .into_iter()
        .find(|s| s.op == op::ACCOUNT_META && unpack_b4(program.code[s.pc]).1 == 7)
    else {
        return;
    };
    if program.header.account_groups < NONE {
        let (opcode, sub, dst, _) = unpack_b4(program.code[span.pc]);
        let mut broken = program.clone();
        broken.code[span.pc] = pack_b4(opcode, sub, dst, program.header.account_groups);
        out.push(Break {
            rule: "group-len-undeclared",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidAccountGroup(span.pc),
        });
    }
}

/// Set an unused zero byte on an instruction word to `1`.
fn unused_byte(program: &Program, out: &mut Vec<Break>) {
    let mut made = 0;
    for span in walk_spans(program) {
        if made >= 3 {
            break;
        }
        let (o, f1, f2, f3) = unpack_b4(program.code[span.pc]);
        let mutated = match o {
            op::LOAD_INPUT
            | op::BYTES_LEN
            | op::CAPTURE_RETURN_DATA
            | op::INVOKE
            | op::INVOKE_VAULT_SIGNED
            | op::READ_GRANT_STATE
            | op::WRITE_GRANT_STATE
            | op::CLOCK => Some(pack_b4(o, f1, f2, 1)),
            op::REQUIRE | op::BREAK_IF | op::REVALIDATE_ACCOUNT => Some(pack_b4(o, f1, 1, f3)),
            op::ENDIF => Some(pack_b4(o, 1, f2, f3)),
            op::EMIT | op::SET_RETURN_DATA | op::DERIVE_PDA | op::CREATE_PDA => {
                Some(pack_b4(o, 1, f2, f3))
            }
            _ => None,
        };
        if let Some(word) = mutated {
            let mut broken = program.clone();
            broken.code[span.pc] = word;
            out.push(Break {
                rule: "unused-byte",
                program: broken,
            template_flags: 0,
                expected: TemplateError::InvalidInstruction(span.pc),
            });
            made += 1;
        }
    }
}

/// Non-canonical fields on invoked CPI data segments (literal register or register offset).
fn cpi_segment_fields(program: &Program, out: &mut Vec<Break>) {
    let (mut literal, mut register) = (false, false);
    for (pc, _) in ceiling::invoke_sites(program) {
        let desc = unpack_b4(program.code[pc]).1 as usize;
        let Some(cpi) = program.cpis.get(desc) else {
            continue;
        };
        let start = cpi.segment_start as usize;
        for index in start..start + cpi.segment_len as usize {
            let mut broken = program.clone();
            if broken.segments[index].kind == 0 && !literal {
                broken.segments[index].register = 0;
                out.push(Break {
                    rule: "cpi-segment-literal-register",
                    program: broken,
            template_flags: 0,
                    expected: TemplateError::InvalidDataSegment(index),
                });
                literal = true;
            } else if broken.segments[index].kind != 0 && !register {
                broken.segments[index].offset = 1;
                out.push(Break {
                    rule: "cpi-segment-register-fields",
                    program: broken,
            template_flags: 0,
                    expected: TemplateError::InvalidDataSegment(index),
                });
                register = true;
            }
        }
    }
}

/// Complete 5-table unreferenced-record breaks (`cpis`, `cpi_accounts` valid & `0xFF`,
/// `data_segments`, `consts_u64`, `pubkeys`).
fn unreferenced_tables(program: &Program, out: &mut Vec<Break>) {
    let cur_len = program.encode().len();
    let fixed = program.fixed_count();

    // 1. Unreferenced CpiDescriptor.
    if let Some(executable) = program.accounts[..fixed]
        .iter()
        .position(|a| a.flags & EXECUTABLE != 0)
    {
        if program.cpis.len() < limit::CPI_DESCRIPTORS && cur_len + 12 <= limit::PAYLOAD {
            let mut broken = program.clone();
            let idx = broken.cpis.len();
            broken.cpis.push(Cpi {
                program: executable as u8,
                group: NONE,
                account_start: 0,
                account_len: 0,
                segment_len: 0,
                segment_start: 0,
                max_data_len: 0,
                reserved: [0; 2],
            });
            broken.sync_counts();
            out.push(Break {
                rule: "unreferenced-cpi",
                program: broken,
            template_flags: 0,
                expected: TemplateError::InvalidCpi(idx),
            });
        }
    }

    // 2a. Unreferenced valid CpiAccountRecord.
    if fixed > 0 && cur_len + 2 <= limit::PAYLOAD {
        let mut broken = program.clone();
        let idx = broken.cpi_accounts.len();
        broken.cpi_accounts.push(CpiAccount {
            account: 0,
            flags: 0,
        });
        broken.sync_counts();
        out.push(Break {
            rule: "unreferenced-cpi-account",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidCpiAccount(idx),
        });
    }

    // 2b. Dead unreferenced CpiAccountRecord with `0xFF` (pins the BVM1 checker blind spot!).
    if cur_len + 2 <= limit::PAYLOAD {
        let mut broken = program.clone();
        let idx = broken.cpi_accounts.len();
        broken.cpi_accounts.push(CpiAccount {
            account: 0xFF,
            flags: 0,
        });
        broken.sync_counts();
        out.push(Break {
            rule: "unreferenced-cpi-account-ff",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidCpiAccount(idx),
        });
    }

    // 3. Unreferenced DataSegment.
    if cur_len + 7 <= limit::PAYLOAD {
        let mut broken = program.clone();
        if broken.blob.is_empty() {
            broken.blob.push(0xAA);
        }
        let idx = broken.segments.len();
        broken.segments.push(Segment {
            kind: 0,
            register: NONE,
            offset: 0,
            len: 1,
        });
        broken.sync_counts();
        out.push(Break {
            rule: "unreferenced-segment",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidDataSegment(idx),
        });
    }

    // 4. Unreferenced ConstU64.
    if program.consts_u64.len() < limit::CONSTS_U64 && cur_len + 8 <= limit::PAYLOAD {
        let mut broken = program.clone();
        let idx = broken.consts_u64.len();
        broken.consts_u64.push(0xDEAD_BEEF_CAFE_BABE);
        broken.sync_counts();
        out.push(Break {
            rule: "unreferenced-const",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidConst(idx),
        });
    }

    // 5. Unreferenced PubkeyRecord.
    if program.pubkeys.len() < limit::PUBKEYS && cur_len + 32 <= limit::PAYLOAD {
        let mut broken = program.clone();
        let idx = broken.pubkeys.len();
        broken.pubkeys.push([0x42; 32]);
        broken.sync_counts();
        out.push(Break {
            rule: "unreferenced-pubkey",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidPubkey(idx),
        });
    }
}

/// Push static WC-CU past `400_000` with a 100-pass `REPEAT` containing `OP_DERIVE_PDA` (5,000 CU).
fn excessive_wc_cu(program: &Program, out: &mut Vec<Break>) {
    let spans = walk_spans(program);
    let loops = spans
        .iter()
        .filter(|s| matches!(s.op, op::FOREACH | op::REPEAT))
        .count();
    let fixed = program.fixed_count();
    let Some(exec_acct) = program.accounts[..fixed]
        .iter()
        .position(|a| a.flags & EXECUTABLE != 0)
    else {
        return;
    };
    if loops >= limit::LOOPS
        || program.header.regs_w64 as usize >= limit::REGS_W64
        || program.header.regs_pk as usize >= limit::REGS_PK
        || program.code.len() + 5 > limit::CODE_WORDS
        || spans.len() + 3 > limit::VM_INSTRUCTIONS
        || program.encode().len() + 32 > limit::PAYLOAD
    {
        return;
    }
    let mut broken = program.clone();
    if broken.blob.is_empty() {
        broken.blob.push(b'x');
    }
    let seg_idx = broken.segments.len() as u16;
    broken.segments.push(Segment {
        kind: 0,
        register: NONE,
        offset: 0,
        len: 1,
    });
    let cnt = broken.header.regs_w64;
    let dst_pk = broken.header.regs_pk;
    broken.header.regs_w64 += 1;
    broken.header.regs_pk += 1;
    let [s0, s1] = seg_idx.to_le_bytes();
    broken.code.push(pack_b4(op::CLOCK, 0, cnt, 0));
    broken.code.push(pack_b4(op::REPEAT, cnt, 100, 0));
    broken.code.push(pack_b4(2, 0, 0, 0));
    broken
        .code
        .push(pack_b4(op::DERIVE_PDA, 0, dst_pk, exec_acct as u8));
    broken.code.push(pack_b4(s0, s1, 1, 0));
    broken.sync_counts();
    out.push(Break {
        rule: "excessive-wc-cu",
        program: broken,
        template_flags: 0,
        expected: TemplateError::ExcessiveComputeUnits,
    });
}

/// Phase 2 `ACCOUNT_VAULT_SIGNER` constraint breaks: row-scoped, combined with `SIGNER`, or
/// combined with `EXECUTABLE`.
fn vault_signer_account_breaks(program: &Program, out: &mut Vec<Break>) {
    let fixed = program.fixed_count();
    if program.header.batch_stride > 0 && fixed < program.accounts.len() {
        let mut broken = program.clone();
        broken.accounts[fixed].flags = VAULT_SIGNER;
        out.push(Break {
            rule: "vault-signer-on-row",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidAccountConstraint(fixed),
        });
    }
    if fixed > 0 {
        let mut broken = program.clone();
        broken.accounts[0].flags = VAULT_SIGNER | SIGNER;
        out.push(Break {
            rule: "vault-signer-with-signer",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidAccountConstraint(0),
        });

        let mut broken = program.clone();
        broken.accounts[0].flags = VAULT_SIGNER | EXECUTABLE;
        out.push(Break {
            rule: "vault-signer-with-executable",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidAccountConstraint(0),
        });
    }
}

/// Phase 2 vault CPI breaks: `VAULT_SIGNER` on plain `OP_INVOKE`, `OP_INVOKE_VAULT_SIGNED`
/// without any `VAULT_SIGNER` record, and `SIGNER | VAULT_SIGNER` conflict on a CPI account record.
fn vault_cpi_breaks(program: &Program, out: &mut Vec<Break>) {
    let sites = ceiling::invoke_sites(program);

    // 1. `ACCOUNT_VAULT_SIGNER` on a plain `OP_INVOKE`.
    for &(pc, _) in &sites {
        let (opcode, desc_idx, _, _) = unpack_b4(program.code[pc]);
        if opcode != op::INVOKE {
            continue;
        }
        let Some(cpi) = program.cpis.get(desc_idx as usize) else {
            continue;
        };
        let start = cpi.account_start as usize;
        let end = start + cpi.account_len as usize;
        if let Some(rec_idx) = (start..end).find(|&idx| {
            first_invoke_listing(program, idx).is_some_and(|(first_pc, _, _)| first_pc == pc)
        }) {
            let mut broken = program.clone();
            broken.cpi_accounts[rec_idx].flags =
                (broken.cpi_accounts[rec_idx].flags & !SIGNER) | VAULT_SIGNER;
            out.push(Break {
                rule: "vault-signer-on-plain-invoke",
                program: broken,
                template_flags: 0,
                expected: TemplateError::InvalidCpiAccount(rec_idx),
            });
            break;
        }
    }

    // 2. `OP_INVOKE_VAULT_SIGNED` stripped of all `ACCOUNT_VAULT_SIGNER` records, and
    // 3. `ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER` conflict on one of its records.
    for &(pc, _) in &sites {
        let (opcode, desc_idx, _, _) = unpack_b4(program.code[pc]);
        if opcode != op::INVOKE_VAULT_SIGNED {
            continue;
        }
        let desc = desc_idx as usize;
        let Some(cpi) = program.cpis.get(desc) else {
            continue;
        };
        let start = cpi.account_start as usize;
        let end = start + cpi.account_len as usize;

        let mut stripped = program.clone();
        for rec in &mut stripped.cpi_accounts[start..end] {
            rec.flags &= !VAULT_SIGNER;
        }
        out.push(Break {
            rule: "vault-invoke-missing-vault-signer",
            program: stripped,
            template_flags: 0,
            expected: TemplateError::InvalidCpi(desc),
        });

        if let Some(rec_idx) =
            (start..end).find(|&idx| (program.cpi_accounts[idx].flags & VAULT_SIGNER) != 0)
        {
            let mut conflict = program.clone();
            conflict.cpi_accounts[rec_idx].flags |= SIGNER;
            out.push(Break {
                rule: "vault-cpi-signer-conflict",
                program: conflict,
                template_flags: 0,
                expected: TemplateError::InvalidCpiAccount(rec_idx),
            });
        }
        break;
    }
}

/// Phase 2 grant-state, bound-params, grant-meta, and Dutch-bounty structural breaks.
fn vault_grant_state_breaks(program: &Program, out: &mut Vec<Break>) {
    let spans = walk_spans(program);

    if let Some(span) = spans
        .iter()
        .find(|s| matches!(s.op, op::READ_GRANT_STATE | op::WRITE_GRANT_STATE))
    {
        let (_, _, w1_2, w1_3) = unpack_b4(program.code[span.pc + 1]);
        let [o0, o1] = (limit::GRANT_STATE as u16).to_le_bytes();
        let mut broken = program.clone();
        broken.code[span.pc + 1] = pack_b4(o0, o1, w1_2, w1_3);
        out.push(Break {
            rule: "grant-state-bounds",
            program: broken,
            template_flags: 0,
            expected: TemplateError::ReadOutOfBounds(span.pc),
        });
    }

    if let Some(span) = spans.iter().find(|s| {
        if s.op != op::READ_BOUND_PARAM {
            return false;
        }
        let (_, sub_flags, _, _) = unpack_b4(program.code[s.pc]);
        (sub_flags & 0xC0) == 0
    }) {
        let (_, _, w1_2, w1_3) = unpack_b4(program.code[span.pc + 1]);
        let [o0, o1] = (limit::BOUND_PARAMS as u16).to_le_bytes();
        let mut broken = program.clone();
        broken.code[span.pc + 1] = pack_b4(o0, o1, w1_2, w1_3);
        out.push(Break {
            rule: "bound-param-bounds",
            program: broken,
            template_flags: 0,
            expected: TemplateError::ReadOutOfBounds(span.pc),
        });
    }

    if let Some(span) = spans.iter().find(|s| {
        s.op == op::ACCOUNT_META && (8..=14).contains(&unpack_b4(program.code[s.pc]).1)
    }) {
        let (opcode, sub, dst, _) = unpack_b4(program.code[span.pc]);
        let mut broken = program.clone();
        broken.code[span.pc] = pack_b4(opcode, sub, dst, 1);
        out.push(Break {
            rule: "grant-meta-nonzero-arg",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidInstruction(span.pc),
        });
    }

    if let Some(span) = spans.iter().find(|s| s.op == op::DUTCH_BOUNTY) {
        let (opcode, flags, dst, min_r) = unpack_b4(program.code[span.pc]);
        let mut broken = program.clone();
        broken.code[span.pc] = pack_b4(opcode, flags | 0x02, dst, min_r);
        out.push(Break {
            rule: "dutch-bounty-invalid-flags",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidFlags(span.pc),
        });
    }

    if let Some(span) = spans.iter().find(|s| {
        s.op == op::DUTCH_BOUNTY && (unpack_b4(program.code[s.pc]).1 & 0x01) == 0
    }) {
        let (w1_0, w1_1, _, w1_3) = unpack_b4(program.code[span.pc + 1]);
        let mut broken = program.clone();
        broken.code[span.pc + 1] = pack_b4(w1_0, w1_1, 1, w1_3);
        out.push(Break {
            rule: "dutch-bounty-implicit-ready-nonzero",
            program: broken,
            template_flags: 0,
            expected: TemplateError::InvalidInstruction(span.pc),
        });
    }
}

/// Phase 2 Strict Vault Gate breaks: stripping `TEMPLATE_FLAG_IMMUTABLE`, branching on `OP_CLOCK`,
/// and laundering clock taint through `grant.state` into `OP_IF`.
fn strict_vault_gate_breaks(program: &Program, base_flags: u8, out: &mut Vec<Break>) {
    if base_flags != TEMPLATE_FLAG_IMMUTABLE {
        return;
    }

    // 1. Mutable template using Phase 2 features -> missing CAP_IMMUTABLE.
    out.push(Break {
        rule: "vault-policy-mutable",
        program: program.clone(),
        template_flags: 0,
        expected: TemplateError::VaultPolicyNotEligible(CAP_IMMUTABLE as u16),
    });

    let encoded_len = program.encode().len();
    let Ok(report) = checker::check(
        program,
        encoded_len,
        &BALLISTA_PROGRAM_ADDRESS,
        TEMPLATE_FLAG_IMMUTABLE,
    ) else {
        return;
    };
    if report.worst_case_vm_cu + 1_000 > MAX_WORST_CASE_VM_CU {
        return;
    }
    let spans = walk_spans(program);
    let regs = program.header.regs_w64 as usize;

    // 2. Direct clock branch -> missing CAP_NO_CLOCK_BRANCH.
    if regs + 2 <= limit::REGS_W64
        && program.code.len() + 6 <= limit::CODE_WORDS
        && spans.len() + 5 <= limit::VM_INSTRUCTIONS
        && encoded_len + 24 <= limit::PAYLOAD
    {
        let mut broken = program.clone();
        let r_clk = broken.header.regs_w64;
        let r_bool = r_clk + 1;
        broken.header.regs_w64 += 2;
        broken.code.push(pack_b4(op::CLOCK, 0, r_clk, 0));
        broken
            .code
            .push(pack_r3(op::CMP_64, r_bool, r_clk, 0, CMP_EQ | CMP_FLAG_IMM_RHS));
        broken.code.push(0);
        broken.code.push(pack_b4(op::IF, r_bool, 3, 0));
        broken.code.push(pack_b4(op::REQUIRE, r_bool, 0, 0));
        broken.code.push(pack_b4(op::ENDIF, 0, 0, 0));
        broken.sync_counts();
        out.push(Break {
            rule: "vault-policy-clock-branch",
            program: broken,
            template_flags: TEMPLATE_FLAG_IMMUTABLE,
            expected: TemplateError::VaultPolicyNotEligible(CAP_NO_CLOCK_BRANCH as u16),
        });
    }

    // 3. Grant-state clock-taint laundering -> missing CAP_NO_CLOCK_BRANCH.
    if regs + 3 <= limit::REGS_W64
        && program.code.len() + 10 <= limit::CODE_WORDS
        && spans.len() + 7 <= limit::VM_INSTRUCTIONS
        && encoded_len + 40 <= limit::PAYLOAD
    {
        let mut broken = program.clone();
        let r_clk = broken.header.regs_w64;
        let r_laundered = r_clk + 1;
        let r_bool = r_clk + 2;
        broken.header.regs_w64 += 3;
        broken.code.push(pack_b4(op::CLOCK, 0, r_clk, 0));
        broken
            .code
            .push(pack_b4(op::WRITE_GRANT_STATE, READ_U64, r_clk, 0));
        broken.code.push(pack_b4(0, 0, 0, 0));
        broken
            .code
            .push(pack_b4(op::READ_GRANT_STATE, READ_U64, r_laundered, 0));
        broken.code.push(pack_b4(0, 0, 0, 0));
        broken.code.push(pack_r3(
            op::CMP_64,
            r_bool,
            r_laundered,
            0,
            CMP_EQ | CMP_FLAG_IMM_RHS,
        ));
        broken.code.push(0);
        broken.code.push(pack_b4(op::IF, r_bool, 3, 0));
        broken.code.push(pack_b4(op::REQUIRE, r_bool, 0, 0));
        broken.code.push(pack_b4(op::ENDIF, 0, 0, 0));
        broken.sync_counts();
        out.push(Break {
            rule: "vault-policy-grant-state-taint-launder",
            program: broken,
            template_flags: TEMPLATE_FLAG_IMMUTABLE,
            expected: TemplateError::VaultPolicyNotEligible(CAP_NO_CLOCK_BRANCH as u16),
        });
    }
}
