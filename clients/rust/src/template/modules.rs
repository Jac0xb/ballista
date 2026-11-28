//! Compile-time template module composition (`TemplateModule`, `inline_module`,
//! `expand_inline_modules`) and built-in protocol adapters (Pyth `PriceUpdateV2`, Orca Whirlpool
//! `Position`, Jupiter v6 `route`).
//!
//! Mirrors `clients/js/src/modules.ts` one to one so inlined templates compile to byte-for-byte
//! identical `BVM2` bytecode in Rust and TypeScript with 0 extra SVM CPI frames.

use std::collections::{HashMap, HashSet};

use solana_program::{pubkey, pubkey::Pubkey};

use super::builders::{account, data, step};
use super::expr;
use super::model::*;

/// A reusable compile-time template fragment that composes into a single `BVM2` template with
/// 0 extra SVM CPI frames via [`inline_module`] or [`step::inline`].
#[derive(Clone, Debug, Default)]
pub struct TemplateModule {
    pub(crate) inputs: Vec<(String, Type)>,
    pub(crate) accounts: Vec<(String, Account)>,
    pub(crate) account_groups: Vec<String>,
    pub(crate) steps: Vec<Step>,
    pub(crate) exports: Vec<String>,
}

impl TemplateModule {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn input(mut self, name: impl Into<String>, ty: Type) -> Self {
        self.inputs.push((name.into(), ty));
        self
    }

    pub fn account(mut self, name: impl Into<String>, constraint: Account) -> Self {
        self.accounts.push((name.into(), constraint));
        self
    }

    pub fn account_group(mut self, name: impl Into<String>) -> Self {
        self.account_groups.push(name.into());
        self
    }

    pub fn step(mut self, step: impl Into<Step>) -> Self {
        self.steps.push(step.into());
        self
    }

    pub fn steps<S: Into<Step>>(mut self, steps: impl IntoIterator<Item = S>) -> Self {
        self.steps.extend(steps.into_iter().map(Into::into));
        self
    }

    /// Marks variable `name` (defined inside `steps`) as exported for callers to read after
    /// inlining.
    pub fn export(mut self, name: impl Into<String>) -> Self {
        self.exports.push(name.into());
        self
    }

    pub fn exports<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        self.exports.extend(names.into_iter().map(Into::into));
        self
    }

    pub fn inputs(&self) -> &[(String, Type)] {
        &self.inputs
    }

    pub fn accounts(&self) -> &[(String, Account)] {
        &self.accounts
    }

    pub fn account_groups(&self) -> &[String] {
        &self.account_groups
    }

    pub fn steps_slice(&self) -> &[Step] {
        &self.steps
    }

    pub fn exports_slice(&self) -> &[String] {
        &self.exports
    }
}

/// Binding and prefixing options for [`inline_module`] and [`step::inline`].
#[derive(Clone, Debug)]
pub struct InlineModuleOptions {
    pub prefix: Option<String>,
    pub bind_accounts: Vec<(String, AccountRef)>,
    pub bind_inputs: Vec<(String, Expr)>,
    pub bind_groups: Vec<(String, String)>,
    pub bind_exports: Vec<(String, String)>,
    pub prefix_labels: bool,
}

impl Default for InlineModuleOptions {
    fn default() -> Self {
        Self {
            prefix: None,
            bind_accounts: Vec::new(),
            bind_inputs: Vec::new(),
            bind_groups: Vec::new(),
            bind_exports: Vec::new(),
            prefix_labels: true,
        }
    }
}

impl InlineModuleOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Prefix added to unbound module accounts, inputs, groups, internal variables, and labels.
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// Maps module account `from` to host account `to` (fixed name or `AccountRef`).
    pub fn bind_account(mut self, from: impl Into<String>, to: impl Into<AccountRef>) -> Self {
        self.bind_accounts.push((from.into(), to.into()));
        self
    }

    /// Maps module input `from` to host input `to_input_name`.
    pub fn bind_input(mut self, from: impl Into<String>, to_input_name: impl Into<String>) -> Self {
        self.bind_inputs
            .push((from.into(), expr::input(to_input_name)));
        self
    }

    /// Maps module input `from` to an arbitrary host expression.
    pub fn bind_input_expr(mut self, from: impl Into<String>, value: impl Into<Expr>) -> Self {
        self.bind_inputs.push((from.into(), value.into()));
        self
    }

    /// Maps module account group `from` to host account group `to`.
    pub fn bind_group(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.bind_groups.push((from.into(), to.into()));
        self
    }

    /// Maps module exported variable `from` to host variable name `to`.
    pub fn bind_export(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.bind_exports.push((from.into(), to.into()));
        self
    }

    /// Whether to prefix step labels with `<prefix>:` when `prefix` is provided. Default `true`.
    pub fn prefix_labels(mut self, enabled: bool) -> Self {
        self.prefix_labels = enabled;
        self
    }
}

/// The result of instantiating a [`TemplateModule`] via [`inline_module`].
#[derive(Clone, Debug)]
pub struct InlinedModuleFragment {
    /// Unbound accounts from the module, prefixed when `prefix` was given.
    pub accounts: Vec<(String, Account)>,
    /// Unbound inputs from the module, prefixed when `prefix` was given.
    pub inputs: Vec<(String, Type)>,
    /// Unbound account groups from the module, prefixed when `prefix` was given.
    pub account_groups: Vec<String>,
    /// Rewritten steps ready to splice into a host template.
    pub steps: Vec<Step>,
    /// Map of module export name → host variable name.
    pub exported_vars: HashMap<String, String>,
}

impl InlinedModuleFragment {
    /// Returns `expr::var(exported_vars[export_name])`, or an invalid expression if `export_name`
    /// is not exported by the module.
    pub fn var(&self, export_name: &str) -> Expr {
        match self.exported_vars.get(export_name) {
            Some(mapped) => expr::variable(mapped),
            None => Expr::invalid(format!("Module does not export variable \"{export_name}\"")),
        }
    }
}

fn prefix_name(prefix: Option<&str>, name: &str) -> String {
    match prefix {
        Some(p) if !p.is_empty() => format!("{p}_{name}"),
        _ => name.to_string(),
    }
}

fn collect_declared_vars(steps: &[Step], into: &mut Vec<String>, seen: &mut HashSet<String>) {
    for item in steps {
        match &item.0 {
            StepNode::Let { name, .. } | StepNode::CaptureReturnData { name, .. } => {
                if seen.insert(name.clone()) {
                    into.push(name.clone());
                }
            }
            StepNode::If {
                then_steps,
                else_steps,
                ..
            } => {
                collect_declared_vars(then_steps, into, seen);
                if let Some(else_steps) = else_steps {
                    collect_declared_vars(else_steps, into, seen);
                }
            }
            StepNode::Loop(body) => {
                collect_declared_vars(&body.steps, into, seen);
            }
            _ => {}
        }
    }
}

struct RewriteContext<'a> {
    account_map: &'a HashMap<String, AccountRef>,
    input_map: &'a HashMap<String, Expr>,
    group_map: &'a HashMap<String, String>,
    var_map: &'a HashMap<String, String>,
    prefix: Option<&'a str>,
    prefix_labels: bool,
}

fn rewrite_account_ref(reference: &AccountRef, map: &HashMap<String, AccountRef>) -> AccountRef {
    match reference {
        AccountRef::Fixed(name) => map.get(name).cloned().unwrap_or_else(|| reference.clone()),
        AccountRef::Iteration(_) => reference.clone(),
    }
}

fn rewrite_offset(offset: &Offset, ctx: &RewriteContext<'_>) -> Offset {
    match offset {
        Offset::Static(v) => Offset::Static(*v),
        Offset::Dynamic(e) => Offset::Dynamic(rewrite_expr(e, ctx)),
    }
}

fn rewrite_length(length: &Length, ctx: &RewriteContext<'_>) -> Length {
    match length {
        Length::Static(v) => Length::Static(*v),
        Length::Dynamic(e) => Length::Dynamic(rewrite_expr(e, ctx)),
    }
}

fn rewrite_data_parts(parts: &[DataPart], ctx: &RewriteContext<'_>) -> Vec<DataPart> {
    parts
        .iter()
        .map(|part| match &part.0 {
            DataNode::Literal(bytes) => DataPart(DataNode::Literal(bytes.clone())),
            DataNode::Encoded(enc, val) => {
                DataPart(DataNode::Encoded(*enc, rewrite_expr(val, ctx)))
            }
        })
        .collect()
}

fn rewrite_expr(expr: &Expr, ctx: &RewriteContext<'_>) -> Expr {
    Expr(match &expr.0 {
        Node::Input(name) => {
            if let Some(mapped) = ctx.input_map.get(name) {
                return mapped.clone();
            }
            Node::Input(name.clone())
        }
        Node::Variable(name) => {
            if let Some(mapped) = ctx.var_map.get(name) {
                Node::Variable(mapped.clone())
            } else {
                Node::Variable(name.clone())
            }
        }
        Node::RowInput(name) => Node::RowInput(name.clone()),
        Node::Literal(lit) => Node::Literal(lit.clone()),
        Node::ClockSlot => Node::ClockSlot,
        Node::ClockUnixTimestamp => Node::ClockUnixTimestamp,
        Node::ClockEpoch => Node::ClockEpoch,
        Node::LoopIndex => Node::LoopIndex,
        Node::ReturnData { offset, ty } => Node::ReturnData {
            offset: *offset,
            ty: *ty,
        },
        Node::AccountGroupLength(group) => Node::AccountGroupLength(
            ctx.group_map
                .get(group)
                .cloned()
                .unwrap_or_else(|| group.clone()),
        ),
        Node::AccountField(acct, field) => {
            Node::AccountField(rewrite_account_ref(acct, ctx.account_map), *field)
        }
        Node::AccountData {
            account,
            offset,
            ty,
        } => Node::AccountData {
            account: rewrite_account_ref(account, ctx.account_map),
            offset: Box::new(rewrite_offset(offset, ctx)),
            ty: *ty,
        },
        Node::AccountDataBytes {
            account,
            offset,
            length,
        } => Node::AccountDataBytes {
            account: rewrite_account_ref(account, ctx.account_map),
            offset: Box::new(rewrite_offset(offset, ctx)),
            length: Box::new(rewrite_length(length, ctx)),
        },
        Node::ReadBytes { value, offset, ty } => Node::ReadBytes {
            value: Box::new(rewrite_expr(value, ctx)),
            offset: Box::new(rewrite_offset(offset, ctx)),
            ty: *ty,
        },
        Node::SliceBytes {
            value,
            offset,
            length,
        } => Node::SliceBytes {
            value: Box::new(rewrite_expr(value, ctx)),
            offset: Box::new(rewrite_offset(offset, ctx)),
            length: Box::new(rewrite_length(length, ctx)),
        },
        Node::Pda {
            program,
            seeds,
            bump,
        } => Node::Pda {
            program: rewrite_account_ref(program, ctx.account_map),
            seeds: seeds.iter().map(|s| rewrite_expr(s, ctx)).collect(),
            bump: bump.as_ref().map(|b| Box::new(rewrite_expr(b, ctx))),
        },
        Node::Sha256(parts) => Node::Sha256(rewrite_data_parts(parts, ctx)),
        Node::VerifyMerkle {
            leaf,
            root,
            proof,
            mode,
        } => Node::VerifyMerkle {
            leaf: Box::new(rewrite_expr(leaf, ctx)),
            root: Box::new(rewrite_expr(root, ctx)),
            proof: Box::new(rewrite_expr(proof, ctx)),
            mode: *mode,
        },
        Node::Binary { op, left, right } => Node::Binary {
            op: *op,
            left: Box::new(rewrite_expr(left, ctx)),
            right: Box::new(rewrite_expr(right, ctx)),
        },
        Node::MultiplyDivide {
            left,
            right,
            divisor,
            round_up,
        } => Node::MultiplyDivide {
            left: Box::new(rewrite_expr(left, ctx)),
            right: Box::new(rewrite_expr(right, ctx)),
            divisor: Box::new(rewrite_expr(divisor, ctx)),
            round_up: *round_up,
        },
        Node::PowerOfTen { exponent, u64_out } => Node::PowerOfTen {
            exponent: Box::new(rewrite_expr(exponent, ctx)),
            u64_out: *u64_out,
        },
        Node::SignedDelta {
            after,
            before,
            target,
        } => Node::SignedDelta {
            after: Box::new(rewrite_expr(after, ctx)),
            before: Box::new(rewrite_expr(before, ctx)),
            target: *target,
        },
        Node::Neg(v) => Node::Neg(Box::new(rewrite_expr(v, ctx))),
        Node::Abs(v) => Node::Abs(Box::new(rewrite_expr(v, ctx))),
        Node::Not(v) => Node::Not(Box::new(rewrite_expr(v, ctx))),
        Node::BytesLength(v) => Node::BytesLength(Box::new(rewrite_expr(v, ctx))),
        Node::Cast { to, value } => Node::Cast {
            to: *to,
            value: Box::new(rewrite_expr(value, ctx)),
        },
        Node::Select {
            condition,
            if_true,
            if_false,
        } => Node::Select {
            condition: Box::new(rewrite_expr(condition, ctx)),
            if_true: Box::new(rewrite_expr(if_true, ctx)),
            if_false: Box::new(rewrite_expr(if_false, ctx)),
        },
        Node::InstructionCount(sysvar) => {
            Node::InstructionCount(rewrite_account_ref(sysvar, ctx.account_map))
        }
        Node::CurrentInstructionIndex(sysvar) => {
            Node::CurrentInstructionIndex(rewrite_account_ref(sysvar, ctx.account_map))
        }
        Node::Instruction {
            sysvar,
            index,
            field,
        } => Node::Instruction {
            sysvar: rewrite_account_ref(sysvar, ctx.account_map),
            index: Box::new(rewrite_expr(index, ctx)),
            field: *field,
        },
        Node::InstructionAccount {
            sysvar,
            index,
            position,
            flags,
        } => Node::InstructionAccount {
            sysvar: rewrite_account_ref(sysvar, ctx.account_map),
            index: Box::new(rewrite_expr(index, ctx)),
            position: Box::new(rewrite_expr(position, ctx)),
            flags: *flags,
        },
        Node::InstructionData {
            sysvar,
            index,
            offset,
            ty,
        } => Node::InstructionData {
            sysvar: rewrite_account_ref(sysvar, ctx.account_map),
            index: Box::new(rewrite_expr(index, ctx)),
            offset: Box::new(rewrite_expr(offset, ctx)),
            ty: *ty,
        },
        Node::InstructionDataBytes {
            sysvar,
            index,
            offset,
            length,
        } => Node::InstructionDataBytes {
            sysvar: rewrite_account_ref(sysvar, ctx.account_map),
            index: Box::new(rewrite_expr(index, ctx)),
            offset: Box::new(rewrite_expr(offset, ctx)),
            length: Box::new(rewrite_length(length, ctx)),
        },
        Node::GrantMeta(field) => Node::GrantMeta(*field),
        Node::ReadBoundParam { offset, ty } => Node::ReadBoundParam {
            offset: Box::new(rewrite_offset(offset, ctx)),
            ty: *ty,
        },
        Node::ReadBoundParamBytes { offset, length } => Node::ReadBoundParamBytes {
            offset: Box::new(rewrite_offset(offset, ctx)),
            length: Box::new(rewrite_length(length, ctx)),
        },
        Node::ReadGrantState { offset, ty } => Node::ReadGrantState {
            offset: *offset,
            ty: *ty,
        },
        Node::DutchBounty {
            min,
            max,
            duration,
            ready_slot,
        } => Node::DutchBounty {
            min: Box::new(rewrite_expr(min, ctx)),
            max: Box::new(rewrite_expr(max, ctx)),
            duration: Box::new(rewrite_expr(duration, ctx)),
            ready_slot: ready_slot.as_ref().map(|r| Box::new(rewrite_expr(r, ctx))),
        },
        Node::Invalid(msg) => Node::Invalid(msg.clone()),
    })
}

fn rewrite_label(label: Option<&str>, ctx: &RewriteContext<'_>) -> Option<String> {
    let label = label?;
    match ctx.prefix {
        Some(p) if !p.is_empty() && ctx.prefix_labels => Some(format!("{p}:{label}")),
        _ => Some(label.to_string()),
    }
}

fn rewrite_steps(steps: &[Step], ctx: &RewriteContext<'_>) -> Vec<Step> {
    let mut out = Vec::with_capacity(steps.len());
    for item in steps {
        let label = rewrite_label(item.label_text(), ctx);
        match &item.0 {
            StepNode::Require { condition, .. } => out.push(Step(StepNode::Require {
                condition: rewrite_expr(condition, ctx),
                label,
            })),
            StepNode::Let { name, value, .. } => out.push(Step(StepNode::Let {
                name: ctx.var_map.get(name).cloned().unwrap_or_else(|| name.clone()),
                value: rewrite_expr(value, ctx),
                label,
            })),
            StepNode::Assign { name, value, .. } => out.push(Step(StepNode::Assign {
                name: ctx.var_map.get(name).cloned().unwrap_or_else(|| name.clone()),
                value: rewrite_expr(value, ctx),
                label,
            })),
            StepNode::If {
                condition,
                then_steps,
                else_steps,
                ..
            } => out.push(Step(StepNode::If {
                condition: rewrite_expr(condition, ctx),
                then_steps: rewrite_steps(then_steps, ctx),
                else_steps: else_steps.as_ref().map(|e| rewrite_steps(e, ctx)),
                label,
            })),
            StepNode::BreakIf { condition, .. } => out.push(Step(StepNode::BreakIf {
                condition: rewrite_expr(condition, ctx),
                label,
            })),
            StepNode::RevalidateAccount { account, .. } => {
                out.push(Step(StepNode::RevalidateAccount {
                    account: rewrite_account_ref(account, ctx.account_map),
                    label,
                }))
            }
            StepNode::CaptureReturnData {
                name,
                expected_program,
                ..
            } => out.push(Step(StepNode::CaptureReturnData {
                name: ctx.var_map.get(name).cloned().unwrap_or_else(|| name.clone()),
                expected_program: expected_program
                    .as_ref()
                    .map(|p| rewrite_account_ref(p, ctx.account_map)),
                label,
            })),
            StepNode::GuardSignerGroup(guard) => {
                out.push(Step(StepNode::GuardSignerGroup(GuardSignerGroup {
                    group: ctx
                        .group_map
                        .get(&guard.group)
                        .cloned()
                        .unwrap_or_else(|| guard.group.clone()),
                    signer: rewrite_account_ref(&guard.signer, ctx.account_map),
                    allowed: guard
                        .allowed
                        .iter()
                        .map(|a| rewrite_account_ref(a, ctx.account_map))
                        .collect(),
                    require_sorted_unique: guard.require_sorted_unique,
                    allow_signer_writable: guard.allow_signer_writable,
                    label,
                })))
            }
            StepNode::Invoke(invoke) => out.push(Step(StepNode::Invoke(Invoke {
                program: rewrite_account_ref(&invoke.program, ctx.account_map),
                vault_signed: invoke.vault_signed,
                accounts: invoke
                    .accounts
                    .iter()
                    .map(|a| InvokeAccount {
                        account: rewrite_account_ref(&a.account, ctx.account_map),
                        signer: a.signer,
                        vault_signer: a.vault_signer,
                        writable: a.writable,
                        dynamic_writable: a.dynamic_writable,
                    })
                    .collect(),
                data: rewrite_data_parts(&invoke.data, ctx),
                when: invoke.when.as_ref().map(|w| rewrite_expr(w, ctx)),
                account_group: invoke.account_group.as_ref().map(|g| {
                    ctx.group_map
                        .get(g)
                        .cloned()
                        .unwrap_or_else(|| g.clone())
                }),
                program_address: invoke.program_address,
                label,
            }))),
            StepNode::WriteGrantState {
                offset, ty, value, ..
            } => out.push(Step(StepNode::WriteGrantState {
                offset: *offset,
                ty: *ty,
                value: rewrite_expr(value, ctx),
                label,
            })),
            StepNode::Emit { parts, .. } => out.push(Step(StepNode::Emit {
                parts: rewrite_data_parts(parts, ctx),
                label,
            })),
            StepNode::SetReturnData { parts, .. } => out.push(Step(StepNode::SetReturnData {
                parts: rewrite_data_parts(parts, ctx),
                label,
            })),
            StepNode::Loop(body) => out.push(Step(StepNode::Loop(Loop {
                repeat: body
                    .repeat
                    .as_ref()
                    .map(|(count, max)| (rewrite_expr(count, ctx), *max)),
                steps: rewrite_steps(&body.steps, ctx),
                carry: body.carry.as_ref().map(|names| {
                    names
                        .iter()
                        .map(|c| ctx.var_map.get(c).cloned().unwrap_or_else(|| c.clone()))
                        .collect()
                }),
                label,
            }))),
            StepNode::Inline {
                module, options, ..
            } => {
                let nested = inline_module(module, options);
                out.extend(rewrite_steps(&nested.steps, ctx));
            }
            StepNode::Invalid(msg) => out.push(Step(StepNode::Invalid(msg.clone()))),
        }
    }
    out
}

/// Instantiates a [`TemplateModule`] with renamed/bound accounts, inputs, groups, and variables so
/// its declarations and steps can be spliced directly into a host template at compile time.
pub fn inline_module(
    module: &TemplateModule,
    options: &InlineModuleOptions,
) -> InlinedModuleFragment {
    let prefix = options.prefix.as_deref();
    let bind_accounts: HashMap<&str, &AccountRef> = options
        .bind_accounts
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    let bind_inputs: HashMap<&str, &Expr> = options
        .bind_inputs
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    let bind_groups: HashMap<&str, &str> = options
        .bind_groups
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let bind_exports: HashMap<&str, &str> = options
        .bind_exports
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let mut accounts = Vec::new();
    let mut account_map = HashMap::new();
    for (name, constraint) in &module.accounts {
        if let Some(bound) = bind_accounts.get(name.as_str()) {
            account_map.insert(name.clone(), (*bound).clone());
        } else {
            let target = prefix_name(prefix, name);
            accounts.push((target.clone(), constraint.clone()));
            account_map.insert(name.clone(), AccountRef::Fixed(target));
        }
    }
    for (name, bound) in &options.bind_accounts {
        if !account_map.contains_key(name) {
            account_map.insert(name.clone(), bound.clone());
        }
    }

    let mut inputs = Vec::new();
    let mut input_map = HashMap::new();
    for (name, ty) in &module.inputs {
        if let Some(bound) = bind_inputs.get(name.as_str()) {
            input_map.insert(name.clone(), (*bound).clone());
        } else {
            let target = prefix_name(prefix, name);
            inputs.push((target.clone(), *ty));
            input_map.insert(name.clone(), expr::input(target));
        }
    }

    let mut account_groups = Vec::new();
    let mut group_map = HashMap::new();
    for name in &module.account_groups {
        if let Some(&bound) = bind_groups.get(name.as_str()) {
            group_map.insert(name.clone(), bound.to_string());
        } else {
            let target = prefix_name(prefix, name);
            account_groups.push(target.clone());
            group_map.insert(name.clone(), target);
        }
    }

    let mut declared_vars = Vec::new();
    let mut seen_vars = HashSet::new();
    collect_declared_vars(&module.steps, &mut declared_vars, &mut seen_vars);
    let export_set: HashSet<&str> = module.exports.iter().map(String::as_str).collect();
    let mut var_map = HashMap::new();
    let mut exported_vars = HashMap::new();
    for var_name in declared_vars {
        if export_set.contains(var_name.as_str()) {
            if let Some(&bound) = bind_exports.get(var_name.as_str()) {
                var_map.insert(var_name.clone(), bound.to_string());
                exported_vars.insert(var_name, bound.to_string());
                continue;
            }
        }
        let mapped = prefix_name(prefix, &var_name);
        if export_set.contains(var_name.as_str()) {
            exported_vars.insert(var_name.clone(), mapped.clone());
        }
        var_map.insert(var_name, mapped);
    }

    let ctx = RewriteContext {
        account_map: &account_map,
        input_map: &input_map,
        group_map: &group_map,
        var_map: &var_map,
        prefix,
        prefix_labels: options.prefix_labels,
    };
    let steps = rewrite_steps(&module.steps, &ctx);

    InlinedModuleFragment {
        accounts,
        inputs,
        account_groups,
        steps,
        exported_vars,
    }
}

/// Expands all `step::inline(...)` nodes inside `template` into a flat [`Template`] with merged
/// unbound accounts, inputs, and account groups, matching `clients/js/src/modules.ts` identically.
pub fn expand_inline_modules(template: &Template) -> Template {
    let mut merged_inputs = template.inputs.clone();
    let mut merged_accounts = template.accounts.clone();
    let mut merged_groups = template.account_groups.clone();
    let mut input_set: HashSet<String> = merged_inputs.iter().map(|(k, _)| k.clone()).collect();
    let mut account_set: HashSet<String> =
        merged_accounts.iter().map(|(k, _)| k.clone()).collect();
    let mut group_set: HashSet<String> = merged_groups.iter().cloned().collect();

    let mut auto_counter = 0usize;

    #[allow(clippy::too_many_arguments)]
    fn expand_list(
        steps: &[Step],
        auto_counter: &mut usize,
        merged_inputs: &mut Vec<(String, Type)>,
        merged_accounts: &mut Vec<(String, Account)>,
        merged_groups: &mut Vec<String>,
        input_set: &mut HashSet<String>,
        account_set: &mut HashSet<String>,
        group_set: &mut HashSet<String>,
    ) -> Vec<Step> {
        let mut out = Vec::new();
        for item in steps {
            match &item.0 {
                StepNode::Inline {
                    module, options, ..
                } => {
                    let mut opts = options.clone();
                    if opts.prefix.is_none() && *auto_counter > 0 {
                        opts.prefix = Some(format!("m{}", *auto_counter));
                    }
                    *auto_counter += 1;
                    let fragment = inline_module(module, &opts);
                    for (k, v) in fragment.inputs {
                        if input_set.insert(k.clone()) {
                            merged_inputs.push((k, v));
                        }
                    }
                    for (k, v) in fragment.accounts {
                        if account_set.insert(k.clone()) {
                            merged_accounts.push((k, v));
                        }
                    }
                    for g in fragment.account_groups {
                        if group_set.insert(g.clone()) {
                            merged_groups.push(g);
                        }
                    }
                    let expanded_nested = expand_list(
                        &fragment.steps,
                        auto_counter,
                        merged_inputs,
                        merged_accounts,
                        merged_groups,
                        input_set,
                        account_set,
                        group_set,
                    );
                    out.extend(expanded_nested);
                }
                StepNode::If {
                    condition,
                    then_steps,
                    else_steps,
                    label,
                } => {
                    let then_exp = expand_list(
                        then_steps,
                        auto_counter,
                        merged_inputs,
                        merged_accounts,
                        merged_groups,
                        input_set,
                        account_set,
                        group_set,
                    );
                    let else_exp = else_steps.as_ref().map(|e| {
                        expand_list(
                            e,
                            auto_counter,
                            merged_inputs,
                            merged_accounts,
                            merged_groups,
                            input_set,
                            account_set,
                            group_set,
                        )
                    });
                    out.push(Step(StepNode::If {
                        condition: condition.clone(),
                        then_steps: then_exp,
                        else_steps: else_exp,
                        label: label.clone(),
                    }));
                }
                StepNode::Loop(body) => {
                    let body_exp = expand_list(
                        &body.steps,
                        auto_counter,
                        merged_inputs,
                        merged_accounts,
                        merged_groups,
                        input_set,
                        account_set,
                        group_set,
                    );
                    out.push(Step(StepNode::Loop(Loop {
                        repeat: body.repeat.clone(),
                        steps: body_exp,
                        carry: body.carry.clone(),
                        label: body.label.clone(),
                    })));
                }
                _ => out.push(item.clone()),
            }
        }
        out
    }

    let expanded_steps = expand_list(
        &template.steps,
        &mut auto_counter,
        &mut merged_inputs,
        &mut merged_accounts,
        &mut merged_groups,
        &mut input_set,
        &mut account_set,
        &mut group_set,
    );

    Template {
        inputs: merged_inputs,
        accounts: merged_accounts,
        batch: template.batch.clone(),
        emit_event: template.emit_event,
        account_groups: merged_groups,
        steps: expanded_steps,
        duplicates: template.duplicates.clone(),
    }
}

// ------------------------------------------------------------ Built-in Protocol Adapters (§11.1)

const PYTH_RECEIVER_ID: Pubkey = pubkey!("rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ");
const ORCA_WHIRLPOOL_ID: Pubkey = pubkey!("whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc");
const JUPITER_V6_ID: Pubkey = pubkey!("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4");

/// Built-in Pyth `PriceUpdateV2` verification adapter (with mandatory 8-byte Anchor discriminator).
/// Exports `price` (`i64`), `confidence` (`u64`), and `exponent` (`i64`).
pub fn pyth_price_adapter(
    feed_id: Option<[u8; 32]>,
    max_age_seconds: Option<i64>,
    require_positive: bool,
) -> TemplateModule {
    let mut module = TemplateModule::new();
    let feed_expr = match feed_id {
        Some(id) => expr::pubkey(Pubkey::new_from_array(id)),
        None => {
            module = module.input("feedId", Type::Pubkey);
            expr::input("feedId")
        }
    };
    let max_age_expr = match max_age_seconds {
        Some(secs) => expr::i64(secs),
        None => {
            module = module.input("maximumAge", Type::I64);
            expr::input("maximumAge")
        }
    };

    module = module
        .account(
            "priceUpdate",
            account::readonly()
                .owner(PYTH_RECEIVER_ID)
                .min_data_length(134)
                .discriminator(crate::anchor_account_discriminator("PriceUpdateV2")),
        )
        .step(
            step::require(expr::account_data("priceUpdate", 40, ReadType::U8).eq(expr::u64(1)))
                .label("priceIsFullyVerified"),
        )
        .step(
            step::require(expr::account_data("priceUpdate", 41, ReadType::Pubkey).eq(feed_expr))
                .label("priceIsTheExpectedFeed"),
        )
        .step(
            step::require(
                (expr::clock_unix_timestamp()
                    - expr::account_data("priceUpdate", 93, ReadType::I64))
                .lte(max_age_expr),
            )
            .label("oracleIsFresh"),
        )
        .step(
            step::let_("price", expr::account_data("priceUpdate", 73, ReadType::I64))
                .label("readOraclePrice"),
        )
        .step(
            step::let_(
                "confidence",
                expr::account_data("priceUpdate", 81, ReadType::U64),
            )
            .label("readOracleConfidence"),
        )
        .step(
            step::let_(
                "exponent",
                expr::account_data("priceUpdate", 89, ReadType::I32),
            )
            .label("readOracleExponent"),
        );

    if require_positive {
        module = module.step(
            step::require(expr::var("price").gt(expr::i64(0))).label("oraclePriceIsPositive"),
        );
    }

    module.exports(["price", "confidence", "exponent"])
}

/// Built-in Orca Whirlpool `Position` verification adapter: pins 8-byte `Position` Anchor
/// discriminator AND 2-owner `[TOKEN, TOKEN_2022]` on `positionTokenAccount` (zero
/// `unsafe_unpinned`). Exports `positionHolder` (`pubkey`) and `hasLiquidity` (`bool`).
pub fn orca_position_adapter() -> TemplateModule {
    let token_owners = [crate::TOKEN_PROGRAM_ID, crate::TOKEN_2022_PROGRAM_ID];
    TemplateModule::new()
        .account(
            "position",
            account::writable()
                .owner(ORCA_WHIRLPOOL_ID)
                .min_data_length(216)
                .discriminator(crate::anchor_account_discriminator("Position")),
        )
        .account(
            "positionTokenAccount",
            account::readonly().owners(token_owners).min_data_length(165),
        )
        .account(
            "tokenOwnerAccountA",
            account::writable().owners(token_owners).min_data_length(165),
        )
        .account(
            "tokenOwnerAccountB",
            account::writable().owners(token_owners).min_data_length(165),
        )
        .step(
            step::let_(
                "positionHolder",
                expr::account_data("positionTokenAccount", 32, ReadType::Pubkey),
            )
            .label("readPositionHolder"),
        )
        .step(
            step::require(
                expr::account_data("tokenOwnerAccountA", 32, ReadType::Pubkey)
                    .eq(expr::var("positionHolder"))
                    .and(
                        expr::account_data("tokenOwnerAccountB", 32, ReadType::Pubkey)
                            .eq(expr::var("positionHolder")),
                    ),
            )
            .label("feesGoToThePositionHolder"),
        )
        .step(
            step::let_(
                "hasLiquidity",
                expr::account_data("position", 72, ReadType::U128).gt(expr::u128(0)),
            )
            .label("readLiquidity"),
        )
        .exports(["positionHolder", "hasLiquidity"])
}

/// Built-in Jupiter v6 `route` adapter using `BVM2` `read_bytes` on whole `routeArgs` (single
/// bytes input) and mandatory `guard_signer_group` anti-drain protection.
/// Exports `inAmount` (`u64`) and `platformFeeBps` (`u64`).
pub fn jupiter_route_adapter(max_platform_fee_bps: u64, max_route_args_length: u16) -> TemplateModule {
    let token_owners = [crate::TOKEN_PROGRAM_ID, crate::TOKEN_2022_PROGRAM_ID];
    let route_args = expr::input("routeArgs");
    let route_len = expr::bytes_length(route_args.clone());
    TemplateModule::new()
        .input("routeArgs", Type::Bytes(max_route_args_length))
        .account("jupiter", account::program(JUPITER_V6_ID))
        .account("tokenProgram", account::program(crate::TOKEN_PROGRAM_ID))
        .account("trader", account::signer())
        .account(
            "sourceAta",
            account::writable().owners(token_owners).min_data_length(165),
        )
        .account(
            "destinationAta",
            account::writable().owners(token_owners).min_data_length(165),
        )
        .account_group("routeAccounts")
        .step(
            step::require(route_len.clone().gte(expr::u64(23))).label("routeArgsWellFormed"),
        )
        .step(
            step::let_(
                "platformFeeBps",
                expr::read_bytes(
                    route_args.clone(),
                    route_len.clone() - expr::u64(1),
                    ReadType::U8,
                ),
            )
            .label("readPlatformFeeBps"),
        )
        .step(
            step::require(expr::var("platformFeeBps").lte(expr::u64(max_platform_fee_bps)))
                .label("platformFeeWithinCap"),
        )
        .step(
            step::let_(
                "inAmount",
                expr::read_bytes(
                    route_args.clone(),
                    route_len - expr::u64(19),
                    ReadType::U64,
                ),
            )
            .label("readInAmount"),
        )
        .step(
            step::guard_signer_group("routeAccounts", "trader")
                .allowed(["sourceAta", "destinationAta"])
                .allow_signer_writable()
                .label("guardRouteAccounts"),
        )
        .step(
            step::invoke("jupiter")
                .readonly("tokenProgram")
                .signer("trader")
                .writable("sourceAta")
                .writable("destinationAta")
                .account_group("routeAccounts")
                .data(data::literal(crate::anchor_discriminator("route")))
                .data(data::bytes(route_args))
                .label("swap"),
        )
        .exports(["inAmount", "platformFeeBps"])
}
