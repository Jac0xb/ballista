//! The CPI guarantees finalization enforces, checked independently for `BVM2` (including Phase 2
//! `OP_INVOKE_VAULT_SIGNED` and `ACCOUNT_VAULT_SIGNER`).
//!
//! For every `OP_INVOKE` and `OP_INVOKE_VAULT_SIGNED` a verified `BVM2` program holds, this pass
//! re-derives directly from [`Program`] (reading nothing of `verify.rs`):
//!
//! 1. **The privilege ceiling, per slot.** Each `CpiAccountRecord`'s flags are a subset of
//!    `SIGNER | WRITABLE | DYNAMIC_WRITABLE` (plus `VAULT_SIGNER` on `OP_INVOKE_VAULT_SIGNED`
//!    only), never both `WRITABLE` and `DYNAMIC_WRITABLE`, never both `SIGNER` and `VAULT_SIGNER`,
//!    and every requested bit is declared on the referenced slot's `AccountConstraint`. Every
//!    `OP_INVOKE_VAULT_SIGNED` descriptor carries at least one `VAULT_SIGNER` record.
//! 2. **Every account an invoke passes is declared.** A record names a fixed account below
//!    `fixed_accounts`, or, inside a `FOREACH` body only, a row account below `batch_stride`; the
//!    program account too, and it is declared `EXECUTABLE`. The record range lies inside
//!    `cpi_accounts`, `account_len <= 64`, and any forwarded group is declared.
//! 3. **The control-flow-aware worst-case CPI count.** Structured `IF`/`ELSE`/`ENDIF` branches
//!    take `max(then, else)`, `FOREACH`/`REPEAT` loops multiply their body's worst-case CPIs by
//!    their maximum pass count, and the total is at most `64` and matches `CapabilityManifest`.

use crate::{
    checker::{
        limit, op, Violation, DYNAMIC_WRITABLE, EXECUTABLE, NONE, ROW_BIT, SIGNER,
        STRICT_READONLY, VAULT_SIGNER, WRITABLE,
    },
    model::{unpack_b4, word_len, Program},
};

/// What the ceiling pass found about a program it accepts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Ceiling {
    /// Worst-case dynamic CPIs across loops and `IF`/`ELSE` branches.
    pub worst_case_cpis: usize,
    /// Invoke sites checked, counting each static `OP_INVOKE` once.
    pub invoke_sites: usize,
    /// `CpiAccountRecord` entries checked across those invoke sites.
    pub records: usize,
}

fn fail<T>(rule: &'static str, pc: usize, detail: String) -> Result<T, Violation> {
    Err(Violation {
        rule,
        pc: Some(pc),
        detail,
    })
}

/// Where an invoke sits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Site {
    Root,
    Foreach,
    Repeat,
}

/// Every `OP_INVOKE` in `program`, in word-PC order, tagged with whether it sits at root, in a
/// `FOREACH`, or in a `REPEAT`.
pub fn invoke_sites(program: &Program) -> Vec<(usize, Site)> {
    let mut sites = Vec::new();
    collect_sites(&program.code, 0, program.code.len(), Site::Root, &mut sites);
    sites
}

fn collect_sites(code: &[u32], start: usize, end: usize, site: Site, out: &mut Vec<(usize, Site)>) {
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
        match opcode {
            op::FOREACH => {
                let body_words = u16::from_le_bytes([f2, f3]) as usize;
                let body_end = (next + body_words).min(end);
                collect_sites(code, next, body_end, Site::Foreach, out);
                pc = body_end;
            }
            op::REPEAT => {
                let (w1_0, w1_1, _, _) = unpack_b4(code[pc + 1]);
                let body_words = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let body_end = (next + body_words).min(end);
                collect_sites(code, next, body_end, Site::Repeat, out);
                pc = body_end;
            }
            op::INVOKE | op::INVOKE_VAULT_SIGNED => {
                out.push((pc, site));
                pc = next;
            }
            _ => pc = next,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct BranchFrame {
    if_pc: usize,
    target_pc: usize,
    in_else: bool,
    outer_cpis: usize,
    then_cpis: usize,
}

/// Checks every `OP_INVOKE` and control-flow-expanded CPI count in `program`.
pub fn check(program: &Program) -> Result<Ceiling, Violation> {
    let mut ceiling = Ceiling::default();
    let total = check_block(program, 0, program.code.len(), Site::Root, 0, &mut ceiling)?;
    if total > limit::EXPANDED_CPIS {
        return fail(
            "ceiling.cpi-count",
            program.code.len(),
            format!("{total} CPIs in the worst case"),
        );
    }
    ceiling.worst_case_cpis = total;
    Ok(ceiling)
}

fn check_block(
    program: &Program,
    start: usize,
    end: usize,
    site: Site,
    base_if_depth: usize,
    ceiling: &mut Ceiling,
) -> Result<usize, Violation> {
    let code = &program.code;
    let mut stack = [BranchFrame::default(); limit::IF_DEPTH];
    let mut depth = 0usize;
    let mut cur_cpis = 0usize;
    let mut pc = start;

    while pc < end {
        let cur_limit = if depth > 0 {
            stack[depth - 1].target_pc
        } else {
            end
        };
        let w0 = code[pc];
        let Some(len) = word_len(w0) else {
            return fail("ceiling.instruction", pc, format!("unknown word {w0:#x}"));
        };
        let next = pc + len;
        if next > end {
            return fail(
                "ceiling.instruction",
                pc,
                format!("instruction ends at {next} of {end}"),
            );
        }
        let (opcode, f1, f2, f3) = unpack_b4(w0);

        if depth > 0 && pc == cur_limit {
            let parent_limit = if depth >= 2 {
                stack[depth - 2].target_pc
            } else {
                end
            };
            let top = &mut stack[depth - 1];
            match opcode {
                op::ELSE if !top.in_else => {
                    let skip = u16::from_le_bytes([f2, f3]) as usize;
                    if skip < 3 {
                        return fail("ceiling.branch", pc, format!("ELSE skip {skip} < 3"));
                    }
                    let endif_pc = pc + skip - 1;
                    if endif_pc >= parent_limit || (code[endif_pc] & 0xFF) as u8 != op::ENDIF {
                        return fail("ceiling.branch", pc, format!("bad ELSE target {endif_pc}"));
                    }
                    top.then_cpis = cur_cpis;
                    top.in_else = true;
                    top.target_pc = endif_pc;
                    cur_cpis = 0;
                    pc = next;
                    continue;
                }
                op::ENDIF => {
                    depth -= 1;
                    let frame = stack[depth];
                    cur_cpis = frame.outer_cpis + frame.then_cpis.max(cur_cpis);
                    pc = next;
                    continue;
                }
                _ => {
                    return fail(
                        "ceiling.branch",
                        top.if_pc,
                        format!("unexpected opcode {opcode} at target {pc}"),
                    );
                }
            }
        }

        if depth > 0 && next > cur_limit {
            return fail(
                "ceiling.branch",
                stack[depth - 1].if_pc,
                format!("instruction at {pc} straddles branch target {cur_limit}"),
            );
        }

        match opcode {
            op::IF => {
                if base_if_depth + depth >= limit::IF_DEPTH {
                    return fail("ceiling.branch", pc, "IF depth exceeded".into());
                }
                let skip = u16::from_le_bytes([f2, f3]) as usize;
                if skip < 3 {
                    return fail("ceiling.branch", pc, format!("IF skip {skip} < 3"));
                }
                let target_pc = pc + skip - 1;
                if target_pc >= cur_limit {
                    return fail("ceiling.branch", pc, format!("IF target {target_pc} >= {cur_limit}"));
                }
                let target_op = (code[target_pc] & 0xFF) as u8;
                if target_op != op::ELSE && target_op != op::ENDIF {
                    return fail(
                        "ceiling.branch",
                        pc,
                        format!("IF target {target_pc} has opcode {target_op}"),
                    );
                }
                stack[depth] = BranchFrame {
                    if_pc: pc,
                    target_pc,
                    in_else: false,
                    outer_cpis: cur_cpis,
                    then_cpis: 0,
                };
                depth += 1;
                cur_cpis = 0;
                pc = next;
            }
            op::ELSE | op::ENDIF => {
                return fail("ceiling.branch", pc, format!("stray opcode {opcode}"));
            }
            op::FOREACH | op::REPEAT => {
                if site != Site::Root {
                    return fail("ceiling.in-body", pc, format!("nested loop opcode {opcode}"));
                }
                let (loop_site, passes, body_words) = if opcode == op::FOREACH {
                    (
                        Site::Foreach,
                        program.header.max_rows as usize,
                        u16::from_le_bytes([f2, f3]) as usize,
                    )
                } else {
                    let (w1_0, w1_1, _, _) = unpack_b4(code[pc + 1]);
                    (
                        Site::Repeat,
                        f2 as usize,
                        u16::from_le_bytes([w1_0, w1_1]) as usize,
                    )
                };
                let body_end = next + body_words;
                if body_words == 0 || body_end > cur_limit {
                    return fail(
                        "ceiling.loop-body",
                        pc,
                        format!("body {next}..{body_end} outside limit {cur_limit}"),
                    );
                }
                let body_cpis =
                    check_block(program, next, body_end, loop_site, base_if_depth + depth, ceiling)?;
                cur_cpis = cur_cpis.saturating_add(body_cpis.saturating_mul(passes));
                pc = body_end;
            }
            op::INVOKE => {
                invoke(program, pc, f1 as usize, site, false, ceiling)?;
                cur_cpis += 1;
                pc = next;
            }
            op::INVOKE_VAULT_SIGNED => {
                invoke(program, pc, f1 as usize, site, true, ceiling)?;
                cur_cpis += 1;
                pc = next;
            }
            _ => pc = next,
        }
    }

    if depth > 0 {
        return fail(
            "ceiling.branch",
            stack[depth - 1].if_pc,
            "unclosed IF".into(),
        );
    }

    Ok(cur_cpis)
}

/// The declared flags of the slot `reference` names at `site`, or `None` if it names no slot.
pub fn declared(program: &Program, reference: u8, site: Site) -> Option<u8> {
    let fixed = program.header.fixed_accounts as usize;
    let stride = program.header.batch_stride as usize;
    if reference & ROW_BIT == 0 {
        return ((reference as usize) < fixed)
            .then(|| program.accounts.get(reference as usize).map(|a| a.flags))
            .flatten();
    }
    let offset = (reference & !ROW_BIT) as usize;
    (site == Site::Foreach && offset < stride)
        .then(|| program.accounts.get(fixed + offset).map(|a| a.flags))
        .flatten()
}

fn invoke(
    program: &Program,
    pc: usize,
    index: usize,
    site: Site,
    allow_vault_signer: bool,
    ceiling: &mut Ceiling,
) -> Result<(), Violation> {
    let Some(cpi) = program.cpis.get(index) else {
        return fail(
            "ceiling.descriptor",
            pc,
            format!("descriptor {index} of {}", program.cpis.len()),
        );
    };
    ceiling.invoke_sites += 1;
    match declared(program, cpi.program, site) {
        Some(flags) if flags & EXECUTABLE != 0 => {}
        Some(flags) => {
            return fail(
                "ceiling.program-not-executable",
                pc,
                format!("program slot {:#x} declares {flags:#x}", cpi.program),
            );
        }
        None => {
            return fail(
                "ceiling.undeclared-program",
                pc,
                format!("program slot {:#x} at {site:?}", cpi.program),
            );
        }
    }
    if cpi.group != NONE && cpi.group >= program.header.account_groups {
        return fail(
            "ceiling.undeclared-group",
            pc,
            format!("group {} of {}", cpi.group, program.header.account_groups),
        );
    }
    let start = cpi.account_start as usize;
    let end = start + cpi.account_len as usize;
    if end > program.cpi_accounts.len() || cpi.account_len as usize > limit::CPI_ACCOUNTS {
        return fail(
            "ceiling.record-range",
            pc,
            format!("records {start}..{end} of {}", program.cpi_accounts.len()),
        );
    }
    let allowed_mask = if allow_vault_signer {
        SIGNER | WRITABLE | DYNAMIC_WRITABLE | VAULT_SIGNER
    } else {
        SIGNER | WRITABLE | DYNAMIC_WRITABLE
    };
    let mut has_vault_signer = false;
    for (offset, record) in program.cpi_accounts[start..end].iter().enumerate() {
        ceiling.records += 1;
        if record.flags & !allowed_mask != 0
            || (record.flags & WRITABLE != 0 && record.flags & DYNAMIC_WRITABLE != 0)
            || (record.flags & SIGNER != 0 && record.flags & VAULT_SIGNER != 0)
        {
            return fail(
                "ceiling.record-flags",
                pc,
                format!("record {} flags {:#x}", start + offset, record.flags),
            );
        }
        let Some(flags) = declared(program, record.account, site) else {
            return fail(
                "ceiling.undeclared-account",
                pc,
                format!(
                    "record {} names slot {:#x} at {site:?}",
                    start + offset,
                    record.account
                ),
            );
        };
        if record.flags & !flags != 0 {
            return fail(
                "ceiling.privilege",
                pc,
                format!(
                    "record {} passes slot {:#x} with {:#x}, declared {flags:#x}",
                    start + offset,
                    record.account,
                    record.flags
                ),
            );
        }
        if record.flags & VAULT_SIGNER != 0 {
            has_vault_signer = true;
        }
    }
    if allow_vault_signer && !has_vault_signer {
        return fail(
            "ceiling.vault-invoke-needs-vault-signer",
            pc,
            format!("descriptor {index} has no VAULT_SIGNER account record"),
        );
    }
    Ok(())
}

/// Per-address effective privilege bound for one assignment of addresses to slots + forwarded group
/// in `BVM2`:
///
/// - `slots[i]` is `(address, record_flags, declared_flags, tx_writable)`.
/// - `group[j]` is `(address, tx_writable)`.
///
/// Effective privileges:
/// - `SIGNER` is granted only by a slot passing `SIGNER` (which the ceiling requires declared
///   `SIGNER`); group members are never signers.
/// - `WRITABLE` is granted by a slot passing `WRITABLE` (declared `WRITABLE`), a slot passing
///   `DYNAMIC_WRITABLE` when `tx_writable`, or a forwarded group member when `tx_writable`.
/// - Any address bound to a `STRICT_READONLY` slot cannot be passed writable by any slot or group
///   (`invoke_cpi` rejects with `StrictReadonlyViolation`), so its effective granted `WRITABLE` is
///   masked out here as `Err(address)` if a violation would occur, or returns merged `(address,
///   granted, allowed)` pairs when authorized.
pub fn address_ceiling(
    slots: &[(u32, u8, u8, bool)],
    group: &[(u32, bool)],
) -> Result<Vec<(u32, u8, u8)>, u32> {
    let mut strict_ro: Vec<u32> = Vec::new();
    for &(address, _, declared_flags, _) in slots {
        if declared_flags & STRICT_READONLY != 0 && !strict_ro.contains(&address) {
            strict_ro.push(address);
        }
    }
    let mut merged: Vec<(u32, u8, u8)> = Vec::new();
    let mut add = |address: u32, granted: u8, allowed: u8| -> Result<(), u32> {
        if granted & WRITABLE != 0 && strict_ro.contains(&address) {
            return Err(address);
        }
        match merged.iter_mut().find(|(a, _, _)| *a == address) {
            Some(entry) => {
                entry.1 |= granted;
                entry.2 |= allowed;
            }
            None => merged.push((address, granted, allowed)),
        }
        Ok(())
    };
    for &(address, record_flags, declared_flags, tx_writable) in slots {
        let granted_s = record_flags & (SIGNER | VAULT_SIGNER);
        let granted_w = if (record_flags & WRITABLE != 0)
            || (record_flags & DYNAMIC_WRITABLE != 0 && tx_writable)
        {
            WRITABLE
        } else {
            0
        };
        let allowed_s = declared_flags & (SIGNER | VAULT_SIGNER);
        let allowed_w = if (declared_flags & WRITABLE != 0)
            || (declared_flags & DYNAMIC_WRITABLE != 0 && tx_writable)
        {
            WRITABLE
        } else {
            0
        };
        add(address, granted_s | granted_w, allowed_s | allowed_w)?;
    }
    for &(address, tx_writable) in group {
        let flag = if tx_writable { WRITABLE } else { 0 };
        add(address, flag, flag)?;
    }
    Ok(merged)
}
