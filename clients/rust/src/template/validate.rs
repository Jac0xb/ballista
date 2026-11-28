//! Pre-compilation schema checks mirroring `clients/js/src/schema.ts` (`TemplateSchema` and
//! `AccountConstraintSchema` / `StepSchema`).

use std::collections::HashSet;

use ballista_common::template::{
    MAX_ACCOUNT_GROUPS, MAX_BATCH_STRIDE, MAX_BOUND_PARAMS_BYTES, MAX_CPI_ACCOUNTS, MAX_DISC_LEN,
    MAX_GRANT_STATE_LEN, MAX_IF_DEPTH, MAX_INPUTS, MAX_INPUT_VALUES, MAX_LOOPS, MAX_PDA_SEEDS,
    MAX_RETURN_DATA_LEN, MAX_ROW_INPUTS, MAX_RUNTIME_ACCOUNTS, MAX_SHA256_SEGMENTS,
};

use super::model::*;
use super::CompileError;

const MAX_STEPS: usize = 512;
const MAX_LOOP_STEPS: usize = 256;
const MAX_IF_STEPS: usize = 256;
const MAX_PARTS: usize = 64;
const MAX_LABEL_LENGTH: usize = 64;
const MAX_BATCH_ITERATIONS: i64 = MAX_RUNTIME_ACCOUNTS as i64;

fn fail<T>(message: impl Into<String>) -> Result<T, CompileError> {
    Err(CompileError::new(message))
}

fn identifier(name: &str, what: &str) -> Result<(), CompileError> {
    let mut characters = name.chars();
    let valid = characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|rest| rest.is_ascii_alphanumeric() || rest == '_');
    if !valid {
        return fail(format!(
            "{what} name {name:?} must start with a letter or underscore and hold only letters, digits and underscores"
        ));
    }
    Ok(())
}

fn input_type(name: &str, ty: Type) -> Result<(), CompileError> {
    if let Type::Bytes(length) = ty {
        if length < 1 || usize::from(length) > MAX_RETURN_DATA_LEN {
            return fail(format!(
                "input {name}: a bytes input holds 1 to {MAX_RETURN_DATA_LEN} bytes, not {length}"
            ));
        }
    }
    Ok(())
}

fn account_ref(reference: &AccountRef) -> Result<(), CompileError> {
    identifier(reference.name(), "account")
}

fn label(label: Option<&str>) -> Result<(), CompileError> {
    if let Some(label) = label {
        if label.chars().count() > MAX_LABEL_LENGTH {
            return fail(format!(
                "label {label:?} is longer than {MAX_LABEL_LENGTH} characters"
            ));
        }
    }
    Ok(())
}

fn byte_read_length(length: i64, what: &str) -> Result<(), CompileError> {
    if !(1..=MAX_RETURN_DATA_LEN as i64).contains(&length) {
        return fail(format!(
            "{what} reads 1 to {MAX_RETURN_DATA_LEN} bytes, not {length}"
        ));
    }
    Ok(())
}

fn slice_length(length: i64, what: &str) -> Result<(), CompileError> {
    if !(0..=MAX_RETURN_DATA_LEN as i64).contains(&length) {
        return fail(format!(
            "{what} length must be 0 to {MAX_RETURN_DATA_LEN} bytes, not {length}"
        ));
    }
    Ok(())
}

fn offset_u16(offset: i64, what: &str) -> Result<(), CompileError> {
    if !(0..=i64::from(u16::MAX)).contains(&offset) {
        return fail(format!("{what} offset {offset} is not a u16"));
    }
    Ok(())
}

fn check_offset(offset: &Offset, what: &str) -> Result<(), CompileError> {
    match offset {
        Offset::Static(off) => offset_u16(*off, what),
        Offset::Dynamic(expr) => expression(expr),
    }
}

fn check_byte_length(length: &Length, what: &str, allow_zero: bool) -> Result<(), CompileError> {
    match length {
        Length::Static(len) => {
            if allow_zero {
                slice_length(*len, what)
            } else {
                byte_read_length(*len, what)
            }
        }
        Length::Dynamic(expr) => expression(expr),
    }
}

fn expression(expr: &Expr) -> Result<(), CompileError> {
    match &expr.0 {
        Node::Input(name) => identifier(name, "input"),
        Node::RowInput(name) => identifier(name, "row input"),
        Node::Variable(name) => identifier(name, "variable"),
        Node::Literal(Literal::Bytes(bytes)) if bytes.len() > MAX_RETURN_DATA_LEN => fail(format!(
            "a bytes constant holds at most {MAX_RETURN_DATA_LEN} bytes, not {}",
            bytes.len()
        )),
        Node::Literal(_) => Ok(()),
        Node::AccountField(account, _) => account_ref(account),
        Node::AccountData {
            account, offset, ..
        } => {
            account_ref(account)?;
            check_offset(offset, "accountData")
        }
        Node::ReadBytes { value, offset, .. } => {
            expression(value)?;
            check_offset(offset, "readBytes")
        }
        Node::SliceBytes {
            value,
            offset,
            length,
        } => {
            expression(value)?;
            check_offset(offset, "sliceBytes")?;
            check_byte_length(length, "sliceBytes", true)
        }
        Node::ReturnData { offset, .. } => offset_u16(*offset, "returnData"),
        Node::ClockSlot | Node::ClockUnixTimestamp | Node::ClockEpoch | Node::LoopIndex => Ok(()),
        Node::AccountGroupLength(group) => identifier(group, "account group"),
        Node::Pda {
            program,
            seeds,
            bump,
        } => {
            account_ref(program)?;
            if seeds.is_empty() || seeds.len() > MAX_PDA_SEEDS {
                return fail(format!(
                    "PDA derivation requires 1 to {MAX_PDA_SEEDS} seeds, not {}",
                    seeds.len()
                ));
            }
            for seed in seeds {
                expression(seed)?;
            }
            if let Some(bump) = bump {
                expression(bump)?;
            }
            Ok(())
        }
        Node::Sha256(list) => {
            if list.is_empty() || list.len() > MAX_SHA256_SEGMENTS {
                return fail(format!(
                    "sha256 takes 1 to {MAX_SHA256_SEGMENTS} data parts, not {}",
                    list.len()
                ));
            }
            for part in list {
                if let DataNode::Encoded(_, value) = &part.0 {
                    expression(value)?;
                }
            }
            Ok(())
        }
        Node::VerifyMerkle {
            leaf, root, proof, ..
        } => {
            expression(leaf)?;
            expression(root)?;
            expression(proof)
        }
        Node::Binary { left, right, .. } => {
            expression(left)?;
            expression(right)
        }
        Node::MultiplyDivide {
            left,
            right,
            divisor,
            ..
        } => {
            expression(left)?;
            expression(right)?;
            expression(divisor)
        }
        Node::PowerOfTen { exponent, .. } => expression(exponent),
        Node::SignedDelta { after, before, .. } => {
            expression(after)?;
            expression(before)
        }
        Node::Neg(value) | Node::Abs(value) | Node::Not(value) | Node::BytesLength(value) => {
            expression(value)
        }
        Node::Cast { value, .. } => expression(value),
        Node::Select {
            condition,
            if_true,
            if_false,
        } => {
            expression(condition)?;
            expression(if_true)?;
            expression(if_false)
        }
        Node::InstructionCount(sysvar) | Node::CurrentInstructionIndex(sysvar) => {
            account_ref(sysvar)
        }
        Node::Instruction { sysvar, index, .. } => {
            account_ref(sysvar)?;
            expression(index)
        }
        Node::InstructionAccount {
            sysvar,
            index,
            position,
            ..
        } => {
            account_ref(sysvar)?;
            expression(index)?;
            expression(position)
        }
        Node::InstructionData {
            sysvar,
            index,
            offset,
            ..
        } => {
            account_ref(sysvar)?;
            expression(index)?;
            expression(offset)
        }
        Node::InstructionDataBytes {
            sysvar,
            index,
            offset,
            length,
        } => {
            account_ref(sysvar)?;
            expression(index)?;
            expression(offset)?;
            check_byte_length(length, "instructionDataBytes", false)
        }
        Node::AccountDataBytes {
            account,
            offset,
            length,
        } => {
            account_ref(account)?;
            check_offset(offset, "accountDataBytes")?;
            check_byte_length(length, "accountDataBytes", false)
        }
        Node::GrantMeta(_) => Ok(()),
        Node::ReadBoundParam { offset, ty } => match offset.as_ref() {
            Offset::Static(off) => {
                if *off < 0 || (*off as usize) + ty.width() > MAX_BOUND_PARAMS_BYTES {
                    return fail(format!(
                        "readBoundParam {} at offset {off} exceeds {MAX_BOUND_PARAMS_BYTES} bytes",
                        ty.name()
                    ));
                }
                Ok(())
            }
            Offset::Dynamic(expr) => expression(expr),
        },
        Node::ReadBoundParamBytes { offset, length } => {
            let static_off = match offset.as_ref() {
                Offset::Static(off) => {
                    if *off < 0 || (*off as usize) > MAX_BOUND_PARAMS_BYTES {
                        return fail(format!("readBoundParamBytes offset {off} out of range"));
                    }
                    Some(*off as usize)
                }
                Offset::Dynamic(expr) => {
                    expression(expr)?;
                    None
                }
            };
            let static_len = match length.as_ref() {
                Length::Static(len) => {
                    if *len < 1 || (*len as usize) > MAX_BOUND_PARAMS_BYTES {
                        return fail(format!(
                            "readBoundParamBytes length {len} must be 1..={MAX_BOUND_PARAMS_BYTES}"
                        ));
                    }
                    Some(*len as usize)
                }
                Length::Dynamic(expr) => {
                    expression(expr)?;
                    None
                }
            };
            if let (Some(off), Some(len)) = (static_off, static_len) {
                if off + len > MAX_BOUND_PARAMS_BYTES {
                    return fail(format!(
                        "readBoundParamBytes [{off}..{}] exceeds {MAX_BOUND_PARAMS_BYTES} bytes",
                        off + len
                    ));
                }
            }
            Ok(())
        }
        Node::ReadGrantState { offset, ty } => {
            if *offset < 0 || (*offset as usize) + ty.width() > MAX_GRANT_STATE_LEN {
                return fail(format!(
                    "readGrantState {} at offset {offset} exceeds {MAX_GRANT_STATE_LEN} bytes",
                    ty.name()
                ));
            }
            Ok(())
        }
        Node::DutchBounty {
            min,
            max,
            duration,
            ready_slot,
        } => {
            expression(min)?;
            expression(max)?;
            expression(duration)?;
            if let Some(ready) = ready_slot {
                expression(ready)?;
            }
            Ok(())
        }
        Node::Invalid(message) => fail(message.clone()),
    }
}

fn parts(parts: &[DataPart], what: &str, minimum: usize) -> Result<(), CompileError> {
    if parts.len() < minimum || parts.len() > MAX_PARTS {
        return fail(format!(
            "{what} takes {minimum} to {MAX_PARTS} data parts, not {}",
            parts.len()
        ));
    }
    for part in parts {
        if let DataNode::Encoded(_, value) = &part.0 {
            expression(value)?;
        }
    }
    Ok(())
}

fn has_inline_steps(steps: &[Step]) -> bool {
    for item in steps {
        match &item.0 {
            StepNode::Inline { .. } => return true,
            StepNode::If {
                then_steps,
                else_steps,
                ..
            } => {
                if has_inline_steps(then_steps)
                    || else_steps.as_ref().is_some_and(|e| has_inline_steps(e))
                {
                    return true;
                }
            }
            StepNode::Loop(body) => {
                if has_inline_steps(&body.steps) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

struct WalkStats {
    total_loops: usize,
    has_for_each: bool,
}

fn validate_steps(
    steps: &[Step],
    groups: &HashSet<&str>,
    has_inline: bool,
    loop_depth: usize,
    if_depth: usize,
    stats: &mut WalkStats,
) -> Result<(), CompileError> {
    for step in steps {
        label(step.label_text())?;
        match &step.0 {
            StepNode::Inline { .. } => {}
            StepNode::Require { condition, .. } => expression(condition)?,
            StepNode::Let { name, value, .. } => {
                identifier(name, "variable")?;
                expression(value)?;
            }
            StepNode::Assign { name, value, .. } => {
                identifier(name, "variable")?;
                expression(value)?;
                if loop_depth == 0 && if_depth == 0 {
                    return fail("assign is only valid inside a loop or if/else block");
                }
            }
            StepNode::If {
                condition,
                then_steps,
                else_steps,
                ..
            } => {
                expression(condition)?;
                if if_depth + 1 > MAX_IF_DEPTH {
                    return fail(format!(
                        "Structured if nesting exceeds maximum depth of {MAX_IF_DEPTH}"
                    ));
                }
                if then_steps.is_empty() || then_steps.len() > MAX_IF_STEPS {
                    return fail(format!(
                        "an if then-branch holds 1 to {MAX_IF_STEPS} steps, not {}",
                        then_steps.len()
                    ));
                }
                validate_steps(
                    then_steps,
                    groups,
                    has_inline,
                    loop_depth,
                    if_depth + 1,
                    stats,
                )?;
                if let Some(else_steps) = else_steps {
                    if else_steps.is_empty() || else_steps.len() > MAX_IF_STEPS {
                        return fail(format!(
                            "an if else-branch holds 1 to {MAX_IF_STEPS} steps, not {}",
                            else_steps.len()
                        ));
                    }
                    validate_steps(
                        else_steps,
                        groups,
                        has_inline,
                        loop_depth,
                        if_depth + 1,
                        stats,
                    )?;
                }
            }
            StepNode::BreakIf { condition, .. } => {
                expression(condition)?;
                if loop_depth == 0 {
                    return fail("breakIf is only valid inside a loop");
                }
            }
            StepNode::RevalidateAccount { account, .. } => {
                account_ref(account)?;
            }
            StepNode::CaptureReturnData {
                name,
                expected_program,
                ..
            } => {
                identifier(name, "variable")?;
                if let Some(prog) = expected_program {
                    account_ref(prog)?;
                }
            }
            StepNode::GuardSignerGroup(guard) => {
                identifier(&guard.group, "account group")?;
                if !has_inline && !groups.contains(guard.group.as_str()) {
                    return fail(format!("Unknown account group: {}", guard.group));
                }
                account_ref(&guard.signer)?;
                if guard.allowed.len() > MAX_RUNTIME_ACCOUNTS {
                    return fail(format!(
                        "guardSignerGroup allows at most {MAX_RUNTIME_ACCOUNTS} accounts, not {}",
                        guard.allowed.len()
                    ));
                }
                for acct in &guard.allowed {
                    account_ref(acct)?;
                }
            }
            StepNode::Invoke(invoke) => {
                account_ref(&invoke.program)?;
                if invoke.accounts.len() > MAX_CPI_ACCOUNTS {
                    return fail(format!(
                        "an invocation passes at most {MAX_CPI_ACCOUNTS} accounts, not {}",
                        invoke.accounts.len()
                    ));
                }
                let mut vault_signer_count = 0usize;
                for acc in &invoke.accounts {
                    account_ref(&acc.account)?;
                    if acc.writable && acc.dynamic_writable {
                        return fail("CPI account cannot set both writable and dynamicWritable");
                    }
                    if acc.signer && acc.vault_signer {
                        return fail("CPI account cannot set both signer and vaultSigner");
                    }
                    if acc.vault_signer && !invoke.vault_signed {
                        return fail(
                            "CPI vaultSigner account requires step.invokeVaultSigned, not step.invoke",
                        );
                    }
                    if acc.vault_signer {
                        vault_signer_count += 1;
                    }
                }
                if invoke.vault_signed && vault_signer_count == 0 {
                    return fail(
                        "invokeVaultSigned requires at least one account with vaultSigner: true",
                    );
                }
                parts(&invoke.data, "an invocation", 0)?;
                if let Some(when) = &invoke.when {
                    expression(when)?;
                }
                if let Some(group) = &invoke.account_group {
                    identifier(group, "account group")?;
                    if !has_inline && !groups.contains(group.as_str()) {
                        return fail(format!("Unknown account group: {group}"));
                    }
                }
            }
            StepNode::WriteGrantState {
                offset, ty, value, ..
            } => {
                if *offset < 0 || (*offset as usize) + ty.width() > MAX_GRANT_STATE_LEN {
                    return fail(format!(
                        "writeGrantState {} at offset {offset} exceeds {MAX_GRANT_STATE_LEN} bytes",
                        ty.name()
                    ));
                }
                expression(value)?;
            }
            StepNode::Emit { parts: list, .. } => parts(list, "emit", 1)?,
            StepNode::SetReturnData { parts: list, .. } => parts(list, "setReturnData", 1)?,
            StepNode::Loop(body) => {
                if loop_depth > 0 {
                    return fail("Nested iteration is not supported");
                }
                stats.total_loops += 1;
                if let Some((count, max)) = &body.repeat {
                    expression(count)?;
                    if !(1..=255).contains(max) {
                        return fail(format!("repeat max must be 1 to 255, not {max}"));
                    }
                } else {
                    stats.has_for_each = true;
                }
                if body.steps.is_empty() || body.steps.len() > MAX_LOOP_STEPS {
                    return fail(format!(
                        "a loop body holds 1 to {MAX_LOOP_STEPS} steps, not {}",
                        body.steps.len()
                    ));
                }
                let carry = body.carry.as_deref().unwrap_or_default();
                if carry.len() > 64 {
                    return fail("a loop carries at most 64 variables");
                }
                for name in carry {
                    identifier(name, "carried variable")?;
                }
                if carry.iter().collect::<HashSet<_>>().len() != carry.len() {
                    return fail("Carried variables must be unique");
                }
                validate_steps(
                    &body.steps,
                    groups,
                    has_inline,
                    loop_depth + 1,
                    if_depth,
                    stats,
                )?;
            }
            StepNode::Invalid(message) => return fail(message.clone()),
        }
    }
    Ok(())
}

fn account(name: &str, account: &Account, is_row: bool) -> Result<(), CompileError> {
    identifier(name, "account")?;
    if let Some(misuse) = &account.misuse {
        return fail(format!("account {name}: {misuse}"));
    }
    if account.vault_signer {
        if is_row {
            return fail(format!(
                "account {name}: vaultSigner is only allowed on fixed accounts, not batch row accounts"
            ));
        }
        if account.signer {
            return fail("Account cannot set both signer and vaultSigner");
        }
        if account.executable {
            return fail("Account cannot set both executable and vaultSigner");
        }
    }
    let mutability_modes = usize::from(account.writable)
        + usize::from(account.dynamic_writable)
        + usize::from(account.strict_readonly);
    if mutability_modes > 1 {
        return fail("At most one of writable, dynamicWritable, or strictReadonly may be set");
    }
    if account.owner.is_some() && account.owners.is_some() {
        return fail("Specify either owner or owners, not both");
    }
    if let Some(owners) = &account.owners {
        if owners.is_empty() || owners.len() > 2 {
            return fail(format!(
                "Owner list must contain 1 or 2 program addresses, not {}",
                owners.len()
            ));
        }
        if owners.len() == 2 && owners[0] == owners[1] {
            return fail("Owner list must contain distinct program addresses");
        }
    }
    if let Some(disc) = &account.discriminator {
        if disc.bytes.is_empty() || disc.bytes.len() > MAX_DISC_LEN {
            return fail(format!(
                "Discriminator must be 1 to {MAX_DISC_LEN} bytes, not {}",
                disc.bytes.len()
            ));
        }
    }
    Ok(())
}

pub(crate) fn template(template: &Template) -> Result<(), CompileError> {
    if let Some(duplicate) = template.duplicates.first() {
        return fail(format!("{duplicate} is declared twice"));
    }
    for (name, ty) in &template.inputs {
        identifier(name, "input")?;
        input_type(name, *ty)?;
    }
    for (name, constraint) in &template.accounts {
        account(name, constraint, false)?;
    }

    let mut row_inputs = 0;
    let mut stride = 0;
    let mut max_iterations = 0;
    if let Some(batch) = &template.batch {
        if !(1..=MAX_BATCH_ITERATIONS).contains(&batch.max_iterations) {
            return fail(format!(
                "batch maxIterations must be 1 to {MAX_BATCH_ITERATIONS}, not {}",
                batch.max_iterations
            ));
        }
        if !(0..=MAX_BATCH_ITERATIONS).contains(&batch.min_iterations) {
            return fail(format!(
                "batch minIterations must be 0 to {MAX_BATCH_ITERATIONS}, not {}",
                batch.min_iterations
            ));
        }
        if batch.min_iterations > batch.max_iterations {
            return fail("minIterations cannot exceed maxIterations");
        }
        if batch.row.is_empty() || batch.row.len() > MAX_BATCH_STRIDE {
            return fail(format!(
                "a batch row holds 1 to {MAX_BATCH_STRIDE} accounts, not {}",
                batch.row.len()
            ));
        }
        let mut names = HashSet::new();
        for (name, constraint) in &batch.row {
            account(name, constraint, true)?;
            if !names.insert(name.as_str()) {
                return fail(format!("row account {name} is declared twice"));
            }
        }
        if batch.row_inputs.len() > MAX_ROW_INPUTS {
            return fail(format!(
                "A batch row carries at most {MAX_ROW_INPUTS} inputs"
            ));
        }
        let mut names = HashSet::new();
        for (name, ty) in &batch.row_inputs {
            identifier(name, "row input")?;
            input_type(name, *ty)?;
            if !names.insert(name.as_str()) {
                return fail(format!("row input {name} is declared twice"));
            }
        }
        row_inputs = batch.row_inputs.len();
        stride = batch.row.len();
        max_iterations = batch.max_iterations as usize;
    }

    if template.account_groups.len() > MAX_ACCOUNT_GROUPS {
        return fail(format!(
            "A template declares at most {MAX_ACCOUNT_GROUPS} account groups"
        ));
    }
    let mut groups = HashSet::new();
    for group in &template.account_groups {
        identifier(group, "account group")?;
        if !groups.insert(group.as_str()) {
            return fail("Account group names must be unique");
        }
    }

    if template.steps.is_empty() || template.steps.len() > MAX_STEPS {
        return fail(format!(
            "A template holds 1 to {MAX_STEPS} top-level steps, not {}",
            template.steps.len()
        ));
    }
    if template.inputs.len() + row_inputs > MAX_INPUTS {
        return fail(format!(
            "Templates support at most {MAX_INPUTS} inputs including row inputs"
        ));
    }
    if template.inputs.len() + row_inputs * max_iterations > MAX_INPUT_VALUES {
        return fail(format!(
            "Fixed inputs plus row inputs times the maximum iterations exceed {MAX_INPUT_VALUES} values"
        ));
    }
    if template.accounts.len() + stride * max_iterations > MAX_RUNTIME_ACCOUNTS {
        return fail(format!(
            "Fixed accounts plus the maximum batch range exceeds {MAX_RUNTIME_ACCOUNTS} runtime accounts"
        ));
    }

    let has_inline = has_inline_steps(&template.steps);
    let mut stats = WalkStats {
        total_loops: 0,
        has_for_each: false,
    };
    validate_steps(&template.steps, &groups, has_inline, 0, 0, &mut stats)?;

    if !has_inline && (template.batch.is_some() != stats.has_for_each) {
        return fail(
            "A batch schema requires at least one forEach step, and forEach requires a batch schema",
        );
    }
    if stats.total_loops > MAX_LOOPS {
        return fail(format!("A template holds at most {MAX_LOOPS} loops"));
    }

    Ok(())
}
