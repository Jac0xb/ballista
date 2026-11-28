//! `BVM2` compiler: expands inline modules, performs AST literal/input analysis, lowers steps and
//! expressions into typed-bank IR (`w64`, `w128`, `pk`, `bytes`), runs unconditional two-zone
//! per-bank linear-scan register allocation with `carry_limit_*` loop partitioning, encodes the
//! 48-byte `ProgramHeader` and all 10 sections, and verifies through `ProgramView::parse` +
//! `verify`.
//!
//! Mirrors `clients/js/src/compiler.ts` line-for-line so Rust and TypeScript produce byte-for-byte
//! identical `BVM2` payloads.

use std::collections::{HashMap, HashSet};

use ballista_common::template::{
    disassemble, pack_b4, pack_r3, CapabilityManifest, ProgramView, TemplateError,
    ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_STRICT_READONLY,
    ACCOUNT_VAULT_SIGNER, ACCOUNT_WRITABLE, ALU128_ABS_I128, ALU128_BIT_AND_U128,
    ALU128_BIT_OR_U128, ALU128_BIT_XOR_U128, ALU128_CAST_I128_TO_I64, ALU128_CAST_I128_TO_U128,
    ALU128_CAST_I128_TO_U64, ALU128_CAST_I64_TO_I128, ALU128_CAST_I64_TO_U128,
    ALU128_CAST_U128_TO_I128, ALU128_CAST_U128_TO_I64, ALU128_CAST_U128_TO_U64,
    ALU128_CAST_U64_TO_I128, ALU128_CAST_U64_TO_U128, ALU128_NEG_I128, ALU128_SHL_U128,
    ALU128_SHR_U128, ALU64_ABS_I64, ALU64_BIT_AND_U64, ALU64_BIT_OR_U64, ALU64_BIT_XOR_U64,
    ALU64_BOOL_AND, ALU64_BOOL_NOT, ALU64_BOOL_OR, ALU64_CAST_I64_TO_U64, ALU64_CAST_U64_TO_I64,
    ALU64_NEG_I64, ALU64_SHL_U64, ALU64_SHR_U64, ALU_FLAG_IMM_RHS, BANK_BYTES, BANK_PK, BANK_W128,
    BANK_W64, CLOCK_EPOCH, CLOCK_SLOT, CLOCK_UNIX_TIMESTAMP, CMP_EQ, CMP_FLAG_BOOL,
    CMP_FLAG_IMM_RHS, CMP_FLAG_SIGNED, CMP_GT, CMP_GTE, CMP_LT, CMP_LTE, CMP_NE, CONST_BOOL,
    CONST_BYTES, CONST_I128, CONST_I64, CONST_PUBKEY, CONST_U128, CONST_U64, DATA_LITERAL,
    DATA_REG_BOOL, DATA_REG_BYTES, DATA_REG_I128, DATA_REG_I32, DATA_REG_I64, DATA_REG_PUBKEY,
    DATA_REG_U128, DATA_REG_U16, DATA_REG_U32, DATA_REG_U64, DATA_REG_U8, DELTA_I64_TO_I128,
    DELTA_U128_TO_I128, DELTA_U64_TO_I128, DELTA_U64_TO_I64, DUTCH_FLAG_EXPLICIT_READY_SLOT,
    EQ_FIXED_FLAG_BYTES, EQ_FIXED_FLAG_NE, GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
    GUARD_FLAG_REQUIRE_SORTED_UNIQUE, INPUT_BOOL, INPUT_BYTES, INPUT_I32, INPUT_I64, INPUT_PUBKEY,
    INPUT_U128, INPUT_U16, INPUT_U32, INPUT_U64, INPUT_U8, INSTRUCTIONS_SYSVAR_ID,
    ITERATION_ACCOUNT_BIT, IX_META_ACCT_COUNT, IX_META_ACCT_FLAGS, IX_META_ACCT_KEY, IX_META_COUNT,
    IX_META_CURRENT_IDX, IX_META_DATA_LEN, IX_META_PROGRAM, MAX_BOUND_PARAMS_BYTES, MAX_CODE_WORDS,
    MAX_CONSTS_U64, MAX_CPI_ACCOUNTS, MAX_CPI_DATA_LEN, MAX_CPI_DESCRIPTORS, MAX_EXPANDED_CPIS,
    MAX_GRANT_STATE_LEN, MAX_IF_DEPTH, MAX_PDA_SEEDS, MAX_PDA_SEED_LEN, MAX_PUBKEYS, MAX_REGS_BYTES,
    MAX_REGS_PK, MAX_REGS_W128, MAX_REGS_W64, MAX_RETURN_DATA_LEN, MAX_TEMPLATE_PAYLOAD_LEN,
    MAX_VM_INSTRUCTIONS, MAX_WORST_CASE_VM_CU, MERKLE_FLAG_POSITIONAL, META_DATA_LEN,
    META_GRANT_CALLER, META_GRANT_DELEGATE, META_GRANT_EXPIRY_TS, META_GRANT_MAX_RUNS,
    META_GRANT_OWNER, META_GRANT_READY_SLOT, META_GRANT_RUNS_USED, META_GROUP_LEN, META_IS_EMPTY,
    META_IS_WRITABLE, META_KEY, META_LAMPORTS, META_LOOP_INDEX, META_OWNER, MIN_EMIT_TAG_LEN,
    MUL_DIV_FLAG_IS_U128, MUL_DIV_FLAG_ROUND_UP, NO_INDEX, OP_ACCOUNT_META, OP_ALU_128, OP_ALU_64,
    OP_BREAK_IF, OP_BYTES_LEN, OP_CAPTURE_RETURN_DATA, OP_CLOCK, OP_CMP_128, OP_CMP_64, OP_CONST,
    OP_CREATE_PDA, OP_DERIVE_PDA, OP_DUTCH_BOUNTY, OP_ELSE, OP_EMIT, OP_ENDIF, OP_EQ_FIXED,
    OP_FOREACH, OP_GUARD_SIGNER_GROUP, OP_IF, OP_INVOKE, OP_INVOKE_VAULT_SIGNED, OP_IX_META,
    OP_IX_READ, OP_LOAD_INPUT, OP_MOVE, OP_MUL_DIV, OP_POW10, OP_READ_ACCOUNT, OP_READ_BOUND_PARAM,
    OP_READ_BYTES, OP_READ_GRANT_STATE, OP_REPEAT, OP_REQUIRE, OP_REVALIDATE_ACCOUNT, OP_SELECT,
    OP_SET_RETURN_DATA, OP_SHA256, OP_SIGNED_DELTA, OP_SLICE_BYTES, OP_VERIFY_MERKLE,
    OP_WRITE_GRANT_STATE, POW10_FLAG_U128, POW10_FLAG_U64, PROGRAM_FLAG_EMIT_EVENT,
    PROGRAM_HEADER_LEN, READ_BOOL, READ_BYTES, READ_FLAG_DYN_LEN, READ_FLAG_DYN_OFFSET, READ_I128,
    READ_I32, READ_I64, READ_PUBKEY, READ_U128, READ_U16, READ_U32, READ_U64, READ_U8,
    RUN_EVENT_TAG_FAMILY, SLICE_FLAG_DYN_LEN, SLICE_FLAG_DYN_OFFSET, TEMPLATE_FLAG_IMMUTABLE,
    TEMPLATE_PROGRAM_MAGIC, TEMPLATE_PROGRAM_VERSION,
};
use solana_program::pubkey::Pubkey;

use crate::grant::decode_missing_vault_capabilities;
use crate::inspect::{inspection_from_view, TemplateInspection};

use super::model::*;
use super::modules::expand_inline_modules;
use super::validate;
use super::CompileError;

/// Statistics and capability inspection for a compiled `BVM2` template.
pub type CompileStats = TemplateInspection;

/// Maps one emitted VM instruction back to the authoring step that produced it (using word PC).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceMapEntry {
    /// Word offset (`0..code_word_count`) of this instruction's word 0, matching the VM's `pc`.
    pub pc: usize,
    /// Step path such as `steps[2]`, `steps[1].then[0]`, or `steps[1].steps[0]`.
    pub path: String,
    pub label: Option<String>,
}

/// The output of [`Template::compile`]: verified `BVM2` bytes, SHA-256 payload hash,
/// [`CapabilityManifest`], declaration orders, inspection stats, and word-PC source map.
#[derive(Clone, Debug)]
pub struct CompiledTemplate {
    pub(crate) template: Template,
    pub bytes: Vec<u8>,
    pub hash: [u8; 32],
    pub input_order: Vec<String>,
    pub(crate) input_types: Vec<Type>,
    pub row_input_order: Vec<String>,
    pub(crate) row_input_types: Vec<Type>,
    pub fixed_account_order: Vec<String>,
    pub batch_account_order: Vec<String>,
    pub account_group_order: Vec<String>,
    pub stats: CompileStats,
    pub manifest: CapabilityManifest,
    pub source_map: Vec<SourceMapEntry>,
}

impl CompiledTemplate {
    /// The authoring step that emitted word PC `pc`.
    pub fn source(&self, pc: usize) -> Option<&SourceMapEntry> {
        self.source_map.iter().find(|entry| entry.pc == pc)
    }

    /// Deterministic human-readable `BVM2` disassembly including this template's
    /// [`CapabilityManifest`], matching `clients/js/src/disassemble.ts` byte-for-byte.
    pub fn disassemble(&self) -> String {
        let view = ProgramView::parse(&self.bytes).expect("compiled bytes are always valid");
        disassemble(&view, Some(&self.manifest))
    }
}

impl Template {
    /// Expands any inline modules, validates the template, compiles it to `BVM2` bytecode, and
    /// verifies the result through [`ProgramView::parse`] + [`ProgramView::verify`] with
    /// `template_flags = 0` (mutable).
    ///
    /// For Phase 2 `PolicyVault` / `Grant` templates (which require `CAP_IMMUTABLE` under the
    /// Strict Vault Gate), use [`Template::compile_immutable`] or [`Template::compile_with_flags`].
    pub fn compile(&self) -> Result<CompiledTemplate, CompileError> {
        self.compile_with_options(&crate::ID, 0)
    }

    /// Compiles and verifies this template with `TEMPLATE_FLAG_IMMUTABLE` set (required for
    /// `PolicyVault` / `Grant` templates under the Strict Vault Gate).
    pub fn compile_immutable(&self) -> Result<CompiledTemplate, CompileError> {
        self.compile_with_options(&crate::ID, TEMPLATE_FLAG_IMMUTABLE)
    }

    /// Compiles and verifies this template with explicit `template_flags` (e.g. `0` or
    /// `TEMPLATE_FLAG_IMMUTABLE`).
    pub fn compile_with_flags(&self, template_flags: u8) -> Result<CompiledTemplate, CompileError> {
        self.compile_with_options(&crate::ID, template_flags)
    }

    /// Compiles and verifies this template against a custom Ballista deployment `program_id` and
    /// `template_flags`.
    pub fn compile_with_options(
        &self,
        program_id: &Pubkey,
        template_flags: u8,
    ) -> Result<CompiledTemplate, CompileError> {
        validate::template(self)?;
        let expanded = expand_inline_modules(self);
        validate::template(&expanded)?;
        Compiler::new(expanded).compile(&program_id.to_bytes(), template_flags)
    }
}

// ------------------------------------------------------------------------------- helper tables

fn fail<T>(message: impl Into<String>) -> Result<T, CompileError> {
    Err(CompileError::new(message))
}

fn bank_for_type(ty: ValueType) -> u8 {
    match ty {
        ValueType::Bool | ValueType::U64 | ValueType::I64 => BANK_W64,
        ValueType::U128 | ValueType::I128 => BANK_W128,
        ValueType::Pubkey => BANK_PK,
        ValueType::Bytes => BANK_BYTES,
    }
}

fn bank_limit(bank: u8) -> usize {
    match bank {
        BANK_W64 => MAX_REGS_W64,
        BANK_W128 => MAX_REGS_W128,
        BANK_PK => MAX_REGS_PK,
        BANK_BYTES => MAX_REGS_BYTES,
        _ => unreachable!(),
    }
}

fn bank_name(bank: u8) -> &'static str {
    match bank {
        BANK_W64 => "w64",
        BANK_W128 => "w128",
        BANK_PK => "pk",
        BANK_BYTES => "bytes",
        _ => "unknown",
    }
}

fn read_result_type(ty: ReadType) -> ValueType {
    match ty {
        ReadType::Bool => ValueType::Bool,
        ReadType::U8 | ReadType::U16 | ReadType::U32 | ReadType::U64 => ValueType::U64,
        ReadType::I32 | ReadType::I64 => ValueType::I64,
        ReadType::U128 => ValueType::U128,
        ReadType::I128 => ValueType::I128,
        ReadType::Pubkey => ValueType::Pubkey,
    }
}

fn read_kind_code(ty: ReadType) -> u8 {
    match ty {
        ReadType::Bool => READ_BOOL,
        ReadType::U8 => READ_U8,
        ReadType::U16 => READ_U16,
        ReadType::U32 => READ_U32,
        ReadType::I32 => READ_I32,
        ReadType::U64 => READ_U64,
        ReadType::I64 => READ_I64,
        ReadType::U128 => READ_U128,
        ReadType::I128 => READ_I128,
        ReadType::Pubkey => READ_PUBKEY,
    }
}

fn input_type_code(ty: Type) -> u8 {
    match ty {
        Type::Bool => INPUT_BOOL,
        Type::U8 => INPUT_U8,
        Type::U16 => INPUT_U16,
        Type::U32 => INPUT_U32,
        Type::I32 => INPUT_I32,
        Type::U64 => INPUT_U64,
        Type::I64 => INPUT_I64,
        Type::U128 => INPUT_U128,
        Type::Pubkey => INPUT_PUBKEY,
        Type::Bytes(_) => INPUT_BYTES,
    }
}

fn is_numeric(ty: ValueType) -> bool {
    matches!(
        ty,
        ValueType::U64 | ValueType::I64 | ValueType::U128 | ValueType::I128
    )
}

fn is_unsigned(ty: ValueType) -> bool {
    matches!(ty, ValueType::U64 | ValueType::U128)
}

fn fixed_value_length(ty: ValueType) -> usize {
    match ty {
        ValueType::Bool => 1,
        ValueType::U64 | ValueType::I64 => 8,
        ValueType::U128 | ValueType::I128 => 16,
        ValueType::Pubkey => 32,
        ValueType::Bytes => 0,
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use core::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn literal_key(lit: &Literal) -> String {
    match lit {
        Literal::Bool(v) => format!("bool:{v}"),
        Literal::U64(v) => format!("u64:{v}"),
        Literal::I64(v) => format!("i64:{v}"),
        Literal::U128(v) => format!("u128:{v}"),
        Literal::I128(v) => format!("i128:{v}"),
        Literal::Pubkey(pk) => format!("pubkey:{}", hex_lower(pk)),
        Literal::Bytes(b) => format!("bytes:{}", hex_lower(b)),
    }
}

#[derive(Clone, Copy)]
struct ImmLit {
    ty: ValueType,
    word: u32,
}

fn is_imm_binary_op(op: BinaryOp) -> bool {
    !matches!(op, BinaryOp::And | BinaryOp::Or)
}

fn imm_rhs_literal(op: BinaryOp, right: &Expr) -> Option<(ImmLit, &Literal)> {
    if !is_imm_binary_op(op) {
        return None;
    }
    let Node::Literal(lit) = &right.0 else {
        return None;
    };
    match *lit {
        Literal::U64(v) if v <= u64::from(u32::MAX) => Some((
            ImmLit {
                ty: ValueType::U64,
                word: v as u32,
            },
            lit,
        )),
        Literal::U128(v) if v <= u128::from(u32::MAX) => Some((
            ImmLit {
                ty: ValueType::U128,
                word: v as u32,
            },
            lit,
        )),
        Literal::I64(v) if (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&v) => Some((
            ImmLit {
                ty: ValueType::I64,
                word: (v as i32) as u32,
            },
            lit,
        )),
        Literal::I128(v) if (i128::from(i32::MIN)..=i128::from(i32::MAX)).contains(&v) => Some((
            ImmLit {
                ty: ValueType::I128,
                word: (v as i32) as u32,
            },
            lit,
        )),
        _ => None,
    }
}

fn flatten_conjunction<'a>(condition: &'a Expr, into: &mut Vec<&'a Expr>) {
    if let Node::Binary {
        op: BinaryOp::And,
        left,
        right,
    } = &condition.0
    {
        flatten_conjunction(left, into);
        flatten_conjunction(right, into);
    } else {
        into.push(condition);
    }
}

// ------------------------------------------------------------------------------- AST analysis

struct LiteralUseStats {
    literal: Literal,
    non_imm_uses: usize,
    imm_uses: usize,
}

struct AstAnalysis {
    input_uses: HashMap<String, usize>,
    literal_order: Vec<(String, LiteralUseStats)>,
    literal_indices: HashMap<String, usize>,
    has_cpis: bool,
}

fn analyze_ast(steps: &[Step]) -> AstAnalysis {
    let mut analysis = AstAnalysis {
        input_uses: HashMap::new(),
        literal_order: Vec::new(),
        literal_indices: HashMap::new(),
        has_cpis: false,
    };

    fn record_lit(a: &mut AstAnalysis, lit: &Literal, is_imm: bool) {
        let key = literal_key(lit);
        let idx = if let Some(&existing) = a.literal_indices.get(&key) {
            existing
        } else {
            let idx = a.literal_order.len();
            a.literal_order.push((
                key.clone(),
                LiteralUseStats {
                    literal: lit.clone(),
                    non_imm_uses: 0,
                    imm_uses: 0,
                },
            ));
            a.literal_indices.insert(key, idx);
            idx
        };
        if is_imm {
            a.literal_order[idx].1.imm_uses += 1;
        } else {
            a.literal_order[idx].1.non_imm_uses += 1;
        }
    }

    fn visit_parts(a: &mut AstAnalysis, parts: &[DataPart]) {
        for p in parts {
            if let DataNode::Encoded(_, val) = &p.0 {
                visit_expr(a, val);
            }
        }
    }

    fn visit_offset(a: &mut AstAnalysis, offset: &Offset) {
        if let Offset::Dynamic(e) = offset {
            visit_expr(a, e);
        }
    }

    fn visit_length(a: &mut AstAnalysis, length: &Length) {
        if let Length::Dynamic(e) = length {
            visit_expr(a, e);
        }
    }

    fn visit_expr(a: &mut AstAnalysis, expr: &Expr) {
        match &expr.0 {
            Node::Input(name) => {
                *a.input_uses.entry(name.clone()).or_insert(0) += 1;
            }
            Node::Literal(lit) => record_lit(a, lit, false),
            Node::Binary { op, left, right } => {
                visit_expr(a, left);
                if let Some((_, lit)) = imm_rhs_literal(*op, right) {
                    record_lit(a, lit, true);
                } else {
                    visit_expr(a, right);
                }
            }
            Node::AccountData { offset, .. } => visit_offset(a, offset),
            Node::AccountDataBytes { offset, length, .. } => {
                visit_offset(a, offset);
                visit_length(a, length);
            }
            Node::ReadBytes { value, offset, .. } => {
                visit_expr(a, value);
                visit_offset(a, offset);
            }
            Node::SliceBytes {
                value,
                offset,
                length,
            } => {
                visit_expr(a, value);
                visit_offset(a, offset);
                visit_length(a, length);
            }
            Node::Pda { seeds, bump, .. } => {
                for s in seeds {
                    visit_expr(a, s);
                }
                if let Some(b) = bump {
                    visit_expr(a, b);
                }
            }
            Node::Sha256(parts) => visit_parts(a, parts),
            Node::VerifyMerkle {
                leaf, root, proof, ..
            } => {
                visit_expr(a, leaf);
                visit_expr(a, root);
                visit_expr(a, proof);
            }
            Node::MultiplyDivide {
                left,
                right,
                divisor,
                ..
            } => {
                visit_expr(a, left);
                visit_expr(a, right);
                visit_expr(a, divisor);
            }
            Node::PowerOfTen { exponent, .. } => visit_expr(a, exponent),
            Node::SignedDelta { after, before, .. } => {
                visit_expr(a, after);
                visit_expr(a, before);
            }
            Node::Neg(v)
            | Node::Abs(v)
            | Node::Not(v)
            | Node::Cast { value: v, .. }
            | Node::BytesLength(v) => visit_expr(a, v),
            Node::Select {
                condition,
                if_true,
                if_false,
            } => {
                visit_expr(a, condition);
                visit_expr(a, if_true);
                visit_expr(a, if_false);
            }
            Node::Instruction { index, .. } => visit_expr(a, index),
            Node::InstructionAccount {
                index, position, ..
            } => {
                visit_expr(a, index);
                visit_expr(a, position);
            }
            Node::InstructionData { index, offset, .. } => {
                visit_expr(a, index);
                visit_expr(a, offset);
            }
            Node::InstructionDataBytes {
                index,
                offset,
                length,
                ..
            } => {
                visit_expr(a, index);
                visit_expr(a, offset);
                visit_length(a, length);
            }
            Node::ReadBoundParam { offset, .. } => visit_offset(a, offset),
            Node::ReadBoundParamBytes { offset, length } => {
                visit_offset(a, offset);
                visit_length(a, length);
            }
            Node::DutchBounty {
                min,
                max,
                duration,
                ready_slot,
            } => {
                visit_expr(a, min);
                visit_expr(a, max);
                visit_expr(a, duration);
                if let Some(ready) = ready_slot {
                    visit_expr(a, ready);
                }
            }
            _ => {}
        }
    }

    fn visit_steps(a: &mut AstAnalysis, list: &[Step]) {
        for s in list {
            match &s.0 {
                StepNode::Require { condition, .. } => {
                    let mut conjuncts = Vec::new();
                    flatten_conjunction(condition, &mut conjuncts);
                    for c in conjuncts {
                        visit_expr(a, c);
                    }
                }
                StepNode::Let { value, .. }
                | StepNode::Assign { value, .. }
                | StepNode::WriteGrantState { value, .. } => {
                    visit_expr(a, value);
                }
                StepNode::If {
                    condition,
                    then_steps,
                    else_steps,
                    ..
                } => {
                    visit_expr(a, condition);
                    visit_steps(a, then_steps);
                    if let Some(e) = else_steps {
                        visit_steps(a, e);
                    }
                }
                StepNode::BreakIf { condition, .. } => visit_expr(a, condition),
                StepNode::Invoke(invoke) => {
                    a.has_cpis = true;
                    visit_parts(a, &invoke.data);
                    if let Some(when) = &invoke.when {
                        visit_expr(a, when);
                    }
                }
                StepNode::Emit { parts, .. } | StepNode::SetReturnData { parts, .. } => {
                    visit_parts(a, parts);
                }
                StepNode::Loop(body) => {
                    if let Some((count, _)) = &body.repeat {
                        visit_expr(a, count);
                    }
                    visit_steps(a, &body.steps);
                }
                _ => {}
            }
        }
    }

    visit_steps(&mut analysis, steps);
    analysis
}

fn collect_assign_targets(steps: &[Step], order: &mut Vec<String>, seen: &mut HashSet<String>) {
    for s in steps {
        match &s.0 {
            StepNode::Assign { name, .. } => {
                if seen.insert(name.clone()) {
                    order.push(name.clone());
                }
            }
            StepNode::If {
                then_steps,
                else_steps,
                ..
            } => {
                collect_assign_targets(then_steps, order, seen);
                if let Some(e) = else_steps {
                    collect_assign_targets(e, order, seen);
                }
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------------------- IR types

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct VRegRef {
    bank: u8,
    vreg: usize,
}

#[derive(Clone, Copy, Debug)]
struct ExprResult {
    bank: u8,
    vreg: usize,
    ty: ValueType,
    max_length: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LoopKind {
    Rows,
    Count,
}

struct IrSegment {
    kind: u8,
    bank: Option<u8>,
    vreg: usize,
    offset: u16,
    len: u16,
}

struct IrCpi {
    program_account: u8,
    account_group: u8,
    account_start: u16,
    account_len: u8,
    segment_start: u16,
    segment_len: u8,
    max_data_len: u16,
}

struct LoopSpan {
    start_pc: usize,
    body_start_pc: usize,
    end_pc: usize,
    carried: Vec<VRegRef>,
}

struct IfAssignSpan {
    endif_pc: usize,
    assigned: Vec<VRegRef>,
}

enum IrOp {
    LoadInput {
        dst: VRegRef,
        input_ref: u8,
    },
    ConstB4 {
        kind: u8,
        dst: VRegRef,
        arg: u8,
    },
    ConstBlob {
        kind: u8,
        dst: VRegRef,
        offset: u16,
        len: u16,
    },
    Move {
        bank: u8,
        dst: usize,
        src: usize,
    },
    R3Reg {
        op: u8,
        dst: VRegRef,
        a: VRegRef,
        b: Option<VRegRef>,
        sub: u8,
    },
    R3Imm {
        op: u8,
        dst: VRegRef,
        a: VRegRef,
        sub: u8,
        imm: u32,
    },
    MulDiv {
        flags: u8,
        bank: u8,
        dst: usize,
        a: usize,
        b: usize,
        c: usize,
    },
    Pow10 {
        flag: u8,
        dst: VRegRef,
        exp_w64: usize,
    },
    Select {
        bank: u8,
        dst: usize,
        cond_w64: usize,
        if_true: usize,
        if_false: usize,
    },
    Require {
        cond_w64: usize,
    },
    If {
        cond_w64: usize,
        skip: u16,
    },
    Else {
        skip: u16,
    },
    Endif,
    ForEach {
        body_words: u16,
    },
    Repeat {
        count_w64: usize,
        max: u8,
        body_words: u16,
    },
    BreakIf {
        cond_w64: usize,
    },
    AccountMeta {
        sub: u8,
        dst: VRegRef,
        arg: u8,
    },
    ReadAccount {
        sub_flags: u8,
        dst: VRegRef,
        acct_ref: u8,
        dyn_off: Option<usize>,
        static_off: u16,
        dyn_len: Option<usize>,
        static_len: u16,
    },
    RevalidateAccount {
        acct_ref: u8,
    },
    ReadBytes {
        sub_flags: u8,
        dst: VRegRef,
        src_bytes: usize,
        dyn_off: Option<usize>,
        static_off: u16,
    },
    SliceBytes {
        flags: u8,
        dst_bytes: usize,
        src_bytes: usize,
        dyn_off: Option<usize>,
        static_off: u16,
        dyn_len: Option<usize>,
        static_len: u16,
    },
    BytesLen {
        dst_w64: usize,
        src_bytes: usize,
    },
    CaptureReturnData {
        dst_bytes: usize,
        expected_prog: u8,
    },
    Sha256 {
        dst_pk: usize,
        seg_start: u16,
        seg_len: u8,
    },
    VerifyMerkle {
        flags: u8,
        dst_w64: usize,
        leaf_pk: usize,
        root_pk: usize,
        proof_bytes: usize,
    },
    Pda {
        op: u8,
        dst_pk: usize,
        prog_ref: u8,
        seg_start: u16,
        seg_len: u8,
        bump_w64: Option<usize>,
    },
    Clock {
        sub: u8,
        dst_w64: usize,
    },
    IxMeta {
        sub: u8,
        dst: VRegRef,
        sysvar_ref: u8,
        ix_w64: Option<usize>,
        pos_w64: Option<usize>,
    },
    IxRead {
        sub_flags: u8,
        dst: VRegRef,
        sysvar_ref: u8,
        ix_w64: usize,
        off_w64: usize,
        dyn_len: Option<usize>,
        static_len: u16,
    },
    Invoke {
        vault_signed: bool,
        cpi_index: u8,
        guard_w64: Option<usize>,
    },
    ReadBoundParam {
        sub_flags: u8,
        dst: VRegRef,
        dyn_off: Option<usize>,
        static_off: u16,
        dyn_len: Option<usize>,
        static_len: u16,
    },
    ReadGrantState {
        kind: u8,
        dst: VRegRef,
        offset: u16,
    },
    WriteGrantState {
        kind: u8,
        src: VRegRef,
        offset: u16,
    },
    DutchBounty {
        flags: u8,
        dst_w64: usize,
        min_w64: usize,
        max_w64: usize,
        dur_w64: usize,
        ready_w64: Option<usize>,
    },
    GuardSignerGroup {
        flags: u8,
        group_idx: u8,
        signer_ref: u8,
        lo: u32,
        hi: u32,
    },
    Output {
        op: u8,
        seg_start: u16,
        seg_len: u8,
    },
}

struct IrInst {
    pc: usize,
    word_count: usize,
    write: Option<VRegRef>,
    reads: Vec<VRegRef>,
    seg_range: Option<(usize, usize)>,
    op: IrOp,
}

impl IrInst {
    fn encode(&self, phys: &dyn Fn(u8, usize) -> u8) -> Vec<u32> {
        match &self.op {
            IrOp::LoadInput { dst, input_ref } => {
                vec![pack_b4(OP_LOAD_INPUT, phys(dst.bank, dst.vreg), *input_ref, 0)]
            }
            IrOp::ConstB4 { kind, dst, arg } => {
                vec![pack_b4(OP_CONST, *kind, phys(dst.bank, dst.vreg), *arg)]
            }
            IrOp::ConstBlob {
                kind,
                dst,
                offset,
                len,
            } => vec![
                pack_b4(OP_CONST, *kind, phys(dst.bank, dst.vreg), 0),
                pack_b4(
                    (*offset & 0xff) as u8,
                    (*offset >> 8) as u8,
                    (*len & 0xff) as u8,
                    (*len >> 8) as u8,
                ),
            ],
            IrOp::Move { bank, dst, src } => vec![pack_b4(
                OP_MOVE,
                *bank,
                phys(*bank, *dst),
                phys(*bank, *src),
            )],
            IrOp::R3Reg {
                op,
                dst,
                a,
                b,
                sub,
            } => vec![pack_r3(
                *op,
                phys(dst.bank, dst.vreg),
                phys(a.bank, a.vreg),
                b.map_or(0, |r| phys(r.bank, r.vreg)),
                *sub,
            )],
            IrOp::R3Imm {
                op,
                dst,
                a,
                sub,
                imm,
            } => vec![
                pack_r3(*op, phys(dst.bank, dst.vreg), phys(a.bank, a.vreg), 0, *sub),
                *imm,
            ],
            IrOp::MulDiv {
                flags,
                bank,
                dst,
                a,
                b,
                c,
            } => vec![
                pack_b4(OP_MUL_DIV, *flags, phys(*bank, *dst), phys(*bank, *a)),
                pack_b4(phys(*bank, *b), phys(*bank, *c), 0, 0),
            ],
            IrOp::Pow10 { flag, dst, exp_w64 } => vec![pack_b4(
                OP_POW10,
                *flag,
                phys(dst.bank, dst.vreg),
                phys(BANK_W64, *exp_w64),
            )],
            IrOp::Select {
                bank,
                dst,
                cond_w64,
                if_true,
                if_false,
            } => vec![
                pack_b4(
                    OP_SELECT,
                    *bank,
                    phys(*bank, *dst),
                    phys(BANK_W64, *cond_w64),
                ),
                pack_b4(phys(*bank, *if_true), phys(*bank, *if_false), 0, 0),
            ],
            IrOp::Require { cond_w64 } => {
                vec![pack_b4(OP_REQUIRE, phys(BANK_W64, *cond_w64), 0, 0)]
            }
            IrOp::If { cond_w64, skip } => vec![pack_b4(
                OP_IF,
                phys(BANK_W64, *cond_w64),
                (*skip & 0xff) as u8,
                (*skip >> 8) as u8,
            )],
            IrOp::Else { skip } => vec![pack_b4(
                OP_ELSE,
                0,
                (*skip & 0xff) as u8,
                (*skip >> 8) as u8,
            )],
            IrOp::Endif => vec![pack_b4(OP_ENDIF, 0, 0, 0)],
            IrOp::ForEach { body_words } => vec![pack_b4(
                OP_FOREACH,
                0,
                (*body_words & 0xff) as u8,
                (*body_words >> 8) as u8,
            )],
            IrOp::Repeat {
                count_w64,
                max,
                body_words,
            } => vec![
                pack_b4(OP_REPEAT, phys(BANK_W64, *count_w64), *max, 0),
                pack_b4((*body_words & 0xff) as u8, (*body_words >> 8) as u8, 0, 0),
            ],
            IrOp::BreakIf { cond_w64 } => {
                vec![pack_b4(OP_BREAK_IF, phys(BANK_W64, *cond_w64), 0, 0)]
            }
            IrOp::AccountMeta { sub, dst, arg } => vec![pack_b4(
                OP_ACCOUNT_META,
                *sub,
                phys(dst.bank, dst.vreg),
                *arg,
            )],
            IrOp::ReadAccount {
                sub_flags,
                dst,
                acct_ref,
                dyn_off,
                static_off,
                dyn_len,
                static_len,
            } => {
                let (off_lo, off_hi) = match dyn_off {
                    Some(v) => (phys(BANK_W64, *v), 0),
                    None => ((*static_off & 0xff) as u8, (*static_off >> 8) as u8),
                };
                let (len_lo, len_hi) = match dyn_len {
                    Some(v) => (phys(BANK_W64, *v), 0),
                    None => ((*static_len & 0xff) as u8, (*static_len >> 8) as u8),
                };
                vec![
                    pack_b4(
                        OP_READ_ACCOUNT,
                        *sub_flags,
                        phys(dst.bank, dst.vreg),
                        *acct_ref,
                    ),
                    pack_b4(off_lo, off_hi, len_lo, len_hi),
                ]
            }
            IrOp::RevalidateAccount { acct_ref } => {
                vec![pack_b4(OP_REVALIDATE_ACCOUNT, *acct_ref, 0, 0)]
            }
            IrOp::ReadBytes {
                sub_flags,
                dst,
                src_bytes,
                dyn_off,
                static_off,
            } => {
                let (off_lo, off_hi) = match dyn_off {
                    Some(v) => (phys(BANK_W64, *v), 0),
                    None => ((*static_off & 0xff) as u8, (*static_off >> 8) as u8),
                };
                vec![
                    pack_b4(
                        OP_READ_BYTES,
                        *sub_flags,
                        phys(dst.bank, dst.vreg),
                        phys(BANK_BYTES, *src_bytes),
                    ),
                    pack_b4(off_lo, off_hi, 0, 0),
                ]
            }
            IrOp::SliceBytes {
                flags,
                dst_bytes,
                src_bytes,
                dyn_off,
                static_off,
                dyn_len,
                static_len,
            } => {
                let (off_lo, off_hi) = match dyn_off {
                    Some(v) => (phys(BANK_W64, *v), 0),
                    None => ((*static_off & 0xff) as u8, (*static_off >> 8) as u8),
                };
                let (len_lo, len_hi) = match dyn_len {
                    Some(v) => (phys(BANK_W64, *v), 0),
                    None => ((*static_len & 0xff) as u8, (*static_len >> 8) as u8),
                };
                vec![
                    pack_b4(
                        OP_SLICE_BYTES,
                        *flags,
                        phys(BANK_BYTES, *dst_bytes),
                        phys(BANK_BYTES, *src_bytes),
                    ),
                    pack_b4(off_lo, off_hi, len_lo, len_hi),
                ]
            }
            IrOp::BytesLen { dst_w64, src_bytes } => vec![pack_b4(
                OP_BYTES_LEN,
                phys(BANK_W64, *dst_w64),
                phys(BANK_BYTES, *src_bytes),
                0,
            )],
            IrOp::CaptureReturnData {
                dst_bytes,
                expected_prog,
            } => vec![pack_b4(
                OP_CAPTURE_RETURN_DATA,
                phys(BANK_BYTES, *dst_bytes),
                *expected_prog,
                0,
            )],
            IrOp::Sha256 {
                dst_pk,
                seg_start,
                seg_len,
            } => vec![
                pack_b4(OP_SHA256, phys(BANK_PK, *dst_pk), *seg_len, 0),
                pack_b4((*seg_start & 0xff) as u8, (*seg_start >> 8) as u8, 0, 0),
            ],
            IrOp::VerifyMerkle {
                flags,
                dst_w64,
                leaf_pk,
                root_pk,
                proof_bytes,
            } => vec![
                pack_b4(
                    OP_VERIFY_MERKLE,
                    *flags,
                    phys(BANK_W64, *dst_w64),
                    phys(BANK_PK, *leaf_pk),
                ),
                pack_b4(
                    phys(BANK_PK, *root_pk),
                    phys(BANK_BYTES, *proof_bytes),
                    0,
                    0,
                ),
            ],
            IrOp::Pda {
                op,
                dst_pk,
                prog_ref,
                seg_start,
                seg_len,
                bump_w64,
            } => vec![
                pack_b4(*op, 0, phys(BANK_PK, *dst_pk), *prog_ref),
                pack_b4(
                    (*seg_start & 0xff) as u8,
                    (*seg_start >> 8) as u8,
                    *seg_len,
                    bump_w64.map_or(0, |v| phys(BANK_W64, v)),
                ),
            ],
            IrOp::Clock { sub, dst_w64 } => {
                vec![pack_b4(OP_CLOCK, *sub, phys(BANK_W64, *dst_w64), 0)]
            }
            IrOp::IxMeta {
                sub,
                dst,
                sysvar_ref,
                ix_w64,
                pos_w64,
            } => vec![
                pack_b4(OP_IX_META, *sub, phys(dst.bank, dst.vreg), *sysvar_ref),
                pack_b4(
                    ix_w64.map_or(0, |v| phys(BANK_W64, v)),
                    pos_w64.map_or(0, |v| phys(BANK_W64, v)),
                    0,
                    0,
                ),
            ],
            IrOp::IxRead {
                sub_flags,
                dst,
                sysvar_ref,
                ix_w64,
                off_w64,
                dyn_len,
                static_len,
            } => {
                let (len_lo, len_hi) = match dyn_len {
                    Some(v) => (phys(BANK_W64, *v), 0),
                    None => ((*static_len & 0xff) as u8, (*static_len >> 8) as u8),
                };
                vec![
                    pack_b4(OP_IX_READ, *sub_flags, phys(dst.bank, dst.vreg), *sysvar_ref),
                    pack_b4(
                        phys(BANK_W64, *ix_w64),
                        phys(BANK_W64, *off_w64),
                        len_lo,
                        len_hi,
                    ),
                ]
            }
            IrOp::Invoke {
                vault_signed,
                cpi_index,
                guard_w64,
            } => vec![pack_b4(
                if *vault_signed {
                    OP_INVOKE_VAULT_SIGNED
                } else {
                    OP_INVOKE
                },
                *cpi_index,
                guard_w64.map_or(NO_INDEX, |v| phys(BANK_W64, v)),
                0,
            )],
            IrOp::ReadBoundParam {
                sub_flags,
                dst,
                dyn_off,
                static_off,
                dyn_len,
                static_len,
            } => {
                let (off_lo, off_hi) = match dyn_off {
                    Some(v) => (phys(BANK_W64, *v), 0),
                    None => ((*static_off & 0xff) as u8, (*static_off >> 8) as u8),
                };
                let (len_lo, len_hi) = match dyn_len {
                    Some(v) => (phys(BANK_W64, *v), 0),
                    None => ((*static_len & 0xff) as u8, (*static_len >> 8) as u8),
                };
                vec![
                    pack_b4(
                        OP_READ_BOUND_PARAM,
                        *sub_flags,
                        phys(dst.bank, dst.vreg),
                        0,
                    ),
                    pack_b4(off_lo, off_hi, len_lo, len_hi),
                ]
            }
            IrOp::ReadGrantState { kind, dst, offset } => vec![
                pack_b4(OP_READ_GRANT_STATE, *kind, phys(dst.bank, dst.vreg), 0),
                pack_b4((*offset & 0xff) as u8, (*offset >> 8) as u8, 0, 0),
            ],
            IrOp::WriteGrantState { kind, src, offset } => vec![
                pack_b4(OP_WRITE_GRANT_STATE, *kind, phys(src.bank, src.vreg), 0),
                pack_b4((*offset & 0xff) as u8, (*offset >> 8) as u8, 0, 0),
            ],
            IrOp::DutchBounty {
                flags,
                dst_w64,
                min_w64,
                max_w64,
                dur_w64,
                ready_w64,
            } => vec![
                pack_b4(
                    OP_DUTCH_BOUNTY,
                    *flags,
                    phys(BANK_W64, *dst_w64),
                    phys(BANK_W64, *min_w64),
                ),
                pack_b4(
                    phys(BANK_W64, *max_w64),
                    phys(BANK_W64, *dur_w64),
                    ready_w64.map_or(0, |v| phys(BANK_W64, v)),
                    0,
                ),
            ],
            IrOp::GuardSignerGroup {
                flags,
                group_idx,
                signer_ref,
                lo,
                hi,
            } => vec![
                pack_b4(OP_GUARD_SIGNER_GROUP, *flags, *group_idx, *signer_ref),
                *lo,
                *hi,
            ],
            IrOp::Output {
                op,
                seg_start,
                seg_len,
            } => vec![
                pack_b4(*op, 0, *seg_len, 0),
                pack_b4((*seg_start & 0xff) as u8, (*seg_start >> 8) as u8, 0, 0),
            ],
        }
    }
}

// ------------------------------------------------------------------------------- Compiler

struct Allocation {
    counts: [u8; 4],
    carry_limits: [u8; 4],
    assigned: [Vec<u8>; 4],
}

impl Allocation {
    fn phys(&self, bank: u8, vreg: usize) -> u8 {
        let target = self.assigned[bank as usize][vreg];
        debug_assert_ne!(target, NO_INDEX);
        target
    }
}

struct Compiler {
    template: Template,
    input_indices: HashMap<String, usize>,
    row_input_indices: HashMap<String, usize>,
    fixed_indices: HashMap<String, usize>,
    batch_indices: HashMap<String, usize>,
    account_group_indices: HashMap<String, usize>,

    fixed_inputs: HashMap<String, ExprResult>,
    hoisted_constants: HashMap<String, ExprResult>,
    analysis: AstAnalysis,

    consts_u64: Vec<u64>,
    const_u64_indices: HashMap<u64, u8>,
    pubkeys: Vec<[u8; 32]>,
    pubkey_indices: HashMap<[u8; 32], u8>,
    blob: Vec<u8>,

    ir: Vec<IrInst>,
    cpis: Vec<IrCpi>,
    cpi_accounts: Vec<[u8; 2]>,
    segments: Vec<IrSegment>,
    required_data_length: HashMap<String, u32>,
    source_map: Vec<SourceMapEntry>,
    loop_spans: Vec<LoopSpan>,
    if_assign_spans: Vec<IfAssignSpan>,

    next_vreg: [usize; 4],
    current_word_pc: usize,
    loc_path: String,
    loc_label: Option<String>,
    has_invoked: bool,
    return_data_set: bool,
}

impl Compiler {
    fn new(template: Template) -> Self {
        let input_indices = template
            .inputs
            .iter()
            .enumerate()
            .map(|(i, (n, _))| (n.clone(), i))
            .collect();
        let row_input_indices = template
            .batch
            .as_ref()
            .map(|b| {
                b.row_inputs
                    .iter()
                    .enumerate()
                    .map(|(i, (n, _))| (n.clone(), i))
                    .collect()
            })
            .unwrap_or_default();
        let fixed_indices = template
            .accounts
            .iter()
            .enumerate()
            .map(|(i, (n, _))| (n.clone(), i))
            .collect();
        let batch_indices = template
            .batch
            .as_ref()
            .map(|b| {
                b.row
                    .iter()
                    .enumerate()
                    .map(|(i, (n, _))| (n.clone(), i))
                    .collect()
            })
            .unwrap_or_default();
        let account_group_indices = template
            .account_groups
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i))
            .collect();

        let analysis = analyze_ast(&template.steps);

        Self {
            template,
            input_indices,
            row_input_indices,
            fixed_indices,
            batch_indices,
            account_group_indices,
            fixed_inputs: HashMap::new(),
            hoisted_constants: HashMap::new(),
            analysis,
            consts_u64: Vec::new(),
            const_u64_indices: HashMap::new(),
            pubkeys: Vec::new(),
            pubkey_indices: HashMap::new(),
            blob: Vec::new(),
            ir: Vec::new(),
            cpis: Vec::new(),
            cpi_accounts: Vec::new(),
            segments: Vec::new(),
            required_data_length: HashMap::new(),
            source_map: Vec::new(),
            loop_spans: Vec::new(),
            if_assign_spans: Vec::new(),
            next_vreg: [0; 4],
            current_word_pc: 0,
            loc_path: String::from("template"),
            loc_label: None,
            has_invoked: false,
            return_data_set: false,
        }
    }

    fn compile(
        mut self,
        program_id: &[u8; 32],
        template_flags: u8,
    ) -> Result<CompiledTemplate, CompileError> {
        // 1. Hoist used fixed inputs in declaration order before step 0.
        let inputs_snapshot = self.template.inputs.clone();
        for (index, (name, ty)) in inputs_snapshot.into_iter().enumerate() {
            if !self.analysis.input_uses.contains_key(&name) {
                continue;
            }
            self.set_location(format!("inputs.{name}"), None);
            let val_ty = ty.value_type();
            let max_length = ty.max_length();
            let dst = self.alloc_vreg(val_ty);
            self.push_ir(
                1,
                Some(dst),
                Vec::new(),
                None,
                IrOp::LoadInput {
                    dst,
                    input_ref: index as u8,
                },
            );
            self.fixed_inputs.insert(
                name,
                ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty: val_ty,
                    max_length,
                },
            );
        }

        // 2. Hoist constants in first-seen insertion order when used non-IMM or often enough.
        let literals_to_hoist: Vec<(String, Literal)> = self
            .analysis
            .literal_order
            .iter()
            .filter_map(|(key, stat)| {
                let should_hoist = stat.non_imm_uses > 0
                    || (matches!(stat.literal, Literal::U64(_) | Literal::I64(_))
                        && stat.imm_uses >= 4)
                    || (matches!(stat.literal, Literal::U128(_) | Literal::I128(_))
                        && stat.imm_uses >= 7);
                should_hoist.then(|| (key.clone(), stat.literal.clone()))
            })
            .collect();
        for (const_idx, (key, lit)) in literals_to_hoist.into_iter().enumerate() {
            self.set_location(format!("constants[{const_idx}]"), None);
            let res = self.emit_literal(&lit)?;
            self.hoisted_constants.insert(key, res);
        }

        // 3. Compile steps into typed-bank IR.
        self.set_location("template".into(), None);
        let root_steps = self.template.steps.clone();
        let mut root_bindings = HashMap::new();
        let mut root_loop_locals = HashSet::new();
        self.compile_steps(
            &root_steps,
            None,
            0,
            &mut root_bindings,
            &HashSet::new(),
            &mut root_loop_locals,
            &HashSet::new(),
            "steps",
        )?;

        if self.ir.len() > MAX_VM_INSTRUCTIONS {
            return fail(format!(
                "Template uses {} VM instructions; maximum is {MAX_VM_INSTRUCTIONS}",
                self.ir.len()
            ));
        }
        if self.current_word_pc == 0 || self.current_word_pc > MAX_CODE_WORDS {
            return fail(format!(
                "Template uses {} code words; maximum is {MAX_CODE_WORDS}",
                self.current_word_pc
            ));
        }
        if self.cpis.len() > MAX_CPI_DESCRIPTORS {
            return fail(format!(
                "Template uses {} CPI descriptors; maximum is {MAX_CPI_DESCRIPTORS}",
                self.cpis.len()
            ));
        }
        if self.consts_u64.len() > MAX_CONSTS_U64 {
            return fail(format!(
                "Template uses {} u64 constants; maximum is {MAX_CONSTS_U64}",
                self.consts_u64.len()
            ));
        }

        // 4. Two-zone per-bank linear-scan register allocation.
        let allocation = self.allocate_registers()?;

        // 5. Encode account constraints (after steps have raised inferred minDataLength floors).
        let mut account_records: Vec<[u8; 16]> = Vec::new();
        let fixed_snapshot = self.template.accounts.clone();
        for (name, constraint) in &fixed_snapshot {
            let inferred = self
                .required_data_length
                .get(&fixed_key(name))
                .copied()
                .unwrap_or(0);
            account_records.push(self.compile_account_constraint(constraint, inferred)?);
        }
        let batch_snapshot: Vec<(String, Account)> = self
            .template
            .batch
            .as_ref()
            .map(|b| b.row.clone())
            .unwrap_or_default();
        for (name, constraint) in &batch_snapshot {
            let inferred = self
                .required_data_length
                .get(&row_key(name))
                .copied()
                .unwrap_or(0);
            account_records.push(self.compile_account_constraint(constraint, inferred)?);
        }
        if self.pubkeys.len() > MAX_PUBKEYS {
            return fail(format!(
                "Template uses {} pubkey constants; maximum is {MAX_PUBKEYS}",
                self.pubkeys.len()
            ));
        }
        if self.blob.len() > usize::from(u16::MAX) {
            return fail("Template blob exceeds 65535 bytes");
        }

        // 6. Encode input descriptors (4B each).
        let mut input_records: Vec<[u8; 4]> = Vec::new();
        for (_, ty) in &self.template.inputs {
            input_records.push(compile_input(*ty));
        }
        let row_input_entries: Vec<(String, Type)> = self
            .template
            .batch
            .as_ref()
            .map(|b| b.row_inputs.clone())
            .unwrap_or_default();
        for (_, ty) in &row_input_entries {
            input_records.push(compile_input(*ty));
        }

        // 7. Encode code stream words.
        let phys_fn = |bank: u8, vreg: usize| allocation.phys(bank, vreg);
        let mut code_bytes = Vec::with_capacity(self.current_word_pc * 4);
        for inst in &self.ir {
            let words = inst.encode(&phys_fn);
            debug_assert_eq!(words.len(), inst.word_count);
            for w in words {
                code_bytes.extend_from_slice(&w.to_le_bytes());
            }
        }

        // 8. Encode CPI descriptors (12B each) and DataSegments (6B each).
        let mut cpi_bytes = Vec::with_capacity(self.cpis.len() * 12);
        for cpi in &self.cpis {
            cpi_bytes.push(cpi.program_account);
            cpi_bytes.push(cpi.account_group);
            cpi_bytes.extend_from_slice(&cpi.account_start.to_le_bytes());
            cpi_bytes.push(cpi.account_len);
            cpi_bytes.push(cpi.segment_len);
            cpi_bytes.extend_from_slice(&cpi.segment_start.to_le_bytes());
            cpi_bytes.extend_from_slice(&cpi.max_data_len.to_le_bytes());
            cpi_bytes.extend_from_slice(&[0, 0]);
        }

        let mut seg_bytes = Vec::with_capacity(self.segments.len() * 6);
        for seg in &self.segments {
            seg_bytes.push(seg.kind);
            seg_bytes.push(match seg.bank {
                None => NO_INDEX,
                Some(bank) => allocation.phys(bank, seg.vreg),
            });
            seg_bytes.extend_from_slice(&seg.offset.to_le_bytes());
            seg_bytes.extend_from_slice(&seg.len.to_le_bytes());
        }

        // 9. Compute exact section offsets and serialize 48B ProgramHeader + all sections.
        let fixed_acct_count = self.template.accounts.len();
        let batch_stride = batch_snapshot.len();
        let fixed_in_count = self.template.inputs.len();
        let row_in_count = row_input_entries.len();

        let off_inputs = PROGRAM_HEADER_LEN + 16 * (fixed_acct_count + batch_stride);
        let off_consts = off_inputs + 4 * (fixed_in_count + row_in_count);
        let off_code = off_consts + 8 * self.consts_u64.len();
        let off_cpis = off_code + 4 * self.current_word_pc;
        let off_cpi_accounts = off_cpis + 12 * self.cpis.len();
        let off_segments = off_cpi_accounts + 2 * self.cpi_accounts.len();
        let off_pubkeys = off_segments + 6 * self.segments.len();
        let off_blob = off_pubkeys + 32 * self.pubkeys.len();
        let total_len = off_blob + self.blob.len();

        if total_len > MAX_TEMPLATE_PAYLOAD_LEN {
            return fail(format!(
                "Compiled template is {total_len} bytes; maximum is {MAX_TEMPLATE_PAYLOAD_LEN}"
            ));
        }

        let mut bytes = Vec::with_capacity(total_len);
        bytes.extend_from_slice(&TEMPLATE_PROGRAM_MAGIC);
        bytes.push(TEMPLATE_PROGRAM_VERSION);
        bytes.push(if self.template.emit_event {
            PROGRAM_FLAG_EMIT_EVENT
        } else {
            0
        });
        bytes.push(fixed_acct_count as u8);
        bytes.push(batch_stride as u8);
        bytes.push(
            self.template
                .batch
                .as_ref()
                .map_or(0, |b| b.min_iterations as u8),
        );
        bytes.push(
            self.template
                .batch
                .as_ref()
                .map_or(0, |b| b.max_iterations as u8),
        );
        bytes.push(fixed_in_count as u8);
        bytes.push(row_in_count as u8);
        bytes.push(self.template.account_groups.len() as u8);
        bytes.push(allocation.counts[BANK_W64 as usize]);
        bytes.push(allocation.counts[BANK_W128 as usize]);
        bytes.push(allocation.counts[BANK_PK as usize]);
        bytes.push(allocation.counts[BANK_BYTES as usize]);
        bytes.push(allocation.carry_limits[BANK_W64 as usize]);
        bytes.push(allocation.carry_limits[BANK_W128 as usize]);
        bytes.push(allocation.carry_limits[BANK_PK as usize]);
        bytes.push(allocation.carry_limits[BANK_BYTES as usize]);
        bytes.push(self.consts_u64.len() as u8);
        bytes.push(self.cpis.len() as u8);
        bytes.push(self.pubkeys.len() as u8);
        bytes.extend_from_slice(&(self.current_word_pc as u16).to_le_bytes());
        bytes.extend_from_slice(&(self.cpi_accounts.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&(self.segments.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&(self.blob.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&(off_inputs as u16).to_le_bytes());
        bytes.extend_from_slice(&(off_consts as u16).to_le_bytes());
        bytes.extend_from_slice(&(off_code as u16).to_le_bytes());
        bytes.extend_from_slice(&(off_cpis as u16).to_le_bytes());
        bytes.extend_from_slice(&(off_cpi_accounts as u16).to_le_bytes());
        bytes.extend_from_slice(&(off_segments as u16).to_le_bytes());
        bytes.extend_from_slice(&(off_pubkeys as u16).to_le_bytes());
        bytes.extend_from_slice(&(off_blob as u16).to_le_bytes());
        debug_assert_eq!(bytes.len(), PROGRAM_HEADER_LEN);

        for rec in &account_records {
            bytes.extend_from_slice(rec);
        }
        for rec in &input_records {
            bytes.extend_from_slice(rec);
        }
        for &c in &self.consts_u64 {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
        bytes.extend_from_slice(&code_bytes);
        bytes.extend_from_slice(&cpi_bytes);
        for rec in &self.cpi_accounts {
            bytes.extend_from_slice(rec);
        }
        bytes.extend_from_slice(&seg_bytes);
        for pk in &self.pubkeys {
            bytes.extend_from_slice(pk);
        }
        bytes.extend_from_slice(&self.blob);
        debug_assert_eq!(bytes.len(), total_len);

        // 10. Parse + verify via `ballista-common` to enforce all on-chain invariants and build
        //     the exact `CapabilityManifest`.
        let view = ProgramView::parse(&bytes)
            .map_err(|err| CompileError::new(format!("Internal bytecode parse error: {err}")))?;
        let hasher = |slices: &[&[u8]]| solana_sha256_hasher::hashv(slices).to_bytes();
        let manifest = view
            .verify(program_id, template_flags, Some(&hasher))
            .map_err(|err| match err {
                TemplateError::ExcessiveCpiExpansion => CompileError::new(format!(
                    "Template can expand to more than {MAX_EXPANDED_CPIS} CPIs"
                )),
                TemplateError::ExcessiveComputeUnits => CompileError::new(format!(
                    "Template worst-case VM CU exceeds limit of {MAX_WORST_CASE_VM_CU}"
                )),
                TemplateError::VaultPolicyNotEligible(missing_mask) => {
                    let missing = decode_missing_vault_capabilities(missing_mask);
                    if missing.is_empty() {
                        CompileError::new("VaultPolicyNotEligible (verifier context 0)")
                    } else {
                        CompileError::new(format!(
                            "VaultPolicyNotEligible: missing {} (mask 0x{missing_mask:04x})",
                            missing.join(", ")
                        ))
                    }
                }
                other => CompileError::new(format!("Bytecode verification failed: {other}")),
            })?;

        if usize::from(manifest.max_expanded_cpis) > MAX_EXPANDED_CPIS {
            return fail(format!(
                "Template can expand to {} CPIs; maximum is {MAX_EXPANDED_CPIS}",
                manifest.max_expanded_cpis
            ));
        }
        if manifest.worst_case_vm_cu() > MAX_WORST_CASE_VM_CU {
            return fail(format!(
                "Template worst-case VM CU ({}) exceeds limit of {MAX_WORST_CASE_VM_CU}",
                manifest.worst_case_vm_cu()
            ));
        }

        let stats = inspection_from_view(bytes.len(), &view, manifest);
        let hash = crate::template_hash(&bytes);

        let input_order = self.template.inputs.iter().map(|(n, _)| n.clone()).collect();
        let input_types = self.template.inputs.iter().map(|(_, t)| *t).collect();
        let row_input_order = row_input_entries.iter().map(|(n, _)| n.clone()).collect();
        let row_input_types = row_input_entries.iter().map(|(_, t)| *t).collect();
        let fixed_account_order = self
            .template
            .accounts
            .iter()
            .map(|(n, _)| n.clone())
            .collect();
        let batch_account_order = batch_snapshot.iter().map(|(n, _)| n.clone()).collect();
        let account_group_order = self.template.account_groups.clone();

        Ok(CompiledTemplate {
            template: self.template,
            bytes,
            hash,
            input_order,
            input_types,
            row_input_order,
            row_input_types,
            fixed_account_order,
            batch_account_order,
            account_group_order,
            stats,
            manifest,
            source_map: self.source_map,
        })
    }

    fn set_location(&mut self, path: String, label: Option<String>) {
        self.loc_path = path;
        self.loc_label = label;
    }

    fn alloc_vreg(&mut self, ty: ValueType) -> VRegRef {
        let bank = bank_for_type(ty);
        let vreg = self.next_vreg[bank as usize];
        self.next_vreg[bank as usize] = vreg + 1;
        VRegRef { bank, vreg }
    }

    fn push_ir(
        &mut self,
        word_count: usize,
        write: Option<VRegRef>,
        reads: Vec<VRegRef>,
        seg_range: Option<(usize, usize)>,
        op: IrOp,
    ) -> usize {
        let pc = self.current_word_pc;
        self.ir.push(IrInst {
            pc,
            word_count,
            write,
            reads,
            seg_range,
            op,
        });
        self.source_map.push(SourceMapEntry {
            pc,
            path: self.loc_path.clone(),
            label: self.loc_label.clone(),
        });
        self.current_word_pc += word_count;
        pc
    }

    fn emit_move(&mut self, source: ExprResult) -> ExprResult {
        let dst = self.alloc_vreg(source.ty);
        self.push_ir(
            1,
            Some(dst),
            vec![VRegRef {
                bank: source.bank,
                vreg: source.vreg,
            }],
            None,
            IrOp::Move {
                bank: dst.bank,
                dst: dst.vreg,
                src: source.vreg,
            },
        );
        ExprResult {
            bank: dst.bank,
            vreg: dst.vreg,
            ty: source.ty,
            max_length: source.max_length,
        }
    }

    fn emit_move_into(&mut self, target: ExprResult, source: ExprResult) {
        if target.bank == source.bank && target.vreg == source.vreg {
            return;
        }
        self.push_ir(
            1,
            Some(VRegRef {
                bank: target.bank,
                vreg: target.vreg,
            }),
            vec![VRegRef {
                bank: source.bank,
                vreg: source.vreg,
            }],
            None,
            IrOp::Move {
                bank: target.bank,
                dst: target.vreg,
                src: source.vreg,
            },
        );
    }

    fn shares_vreg(
        &self,
        name: &str,
        ref_vreg: VRegRef,
        bindings: &HashMap<String, ExprResult>,
    ) -> bool {
        for (other, val) in bindings {
            if other != name && val.bank == ref_vreg.bank && val.vreg == ref_vreg.vreg {
                return true;
            }
        }
        for (key, val) in &self.hoisted_constants {
            if val.bank == ref_vreg.bank && val.vreg == ref_vreg.vreg {
                let uses = self
                    .analysis
                    .literal_indices
                    .get(key)
                    .map_or(0, |&i| {
                        let s = &self.analysis.literal_order[i].1;
                        s.non_imm_uses + s.imm_uses
                    });
                return uses > 1;
            }
        }
        for (input_name, val) in &self.fixed_inputs {
            if val.bank == ref_vreg.bank && val.vreg == ref_vreg.vreg {
                return self.analysis.input_uses.get(input_name).copied().unwrap_or(0) > 1;
            }
        }
        false
    }

    fn compile_account_constraint(
        &mut self,
        constraint: &Account,
        inferred_min_data_len: u32,
    ) -> Result<[u8; 16], CompileError> {
        let mut flags = 0u8;
        if constraint.signer {
            flags |= ACCOUNT_SIGNER;
        }
        if constraint.vault_signer {
            flags |= ACCOUNT_VAULT_SIGNER;
        }
        if constraint.writable {
            flags |= ACCOUNT_WRITABLE;
        }
        if constraint.executable {
            flags |= ACCOUNT_EXECUTABLE;
        }
        if constraint.dynamic_writable {
            flags |= ACCOUNT_DYNAMIC_WRITABLE;
        }
        if constraint.strict_readonly {
            flags |= ACCOUNT_STRICT_READONLY;
        }

        let addr_idx = match constraint.address {
            Some(addr) => self.add_pubkey(addr)?,
            None => NO_INDEX,
        };
        let (owner_a, owner_b) = if let Some(owners) = &constraint.owners {
            (owners.first().copied(), owners.get(1).copied())
        } else {
            (constraint.owner, None)
        };
        let owner_a_idx = match owner_a {
            Some(pk) => self.add_pubkey(pk)?,
            None => NO_INDEX,
        };
        let owner_b_idx = match owner_b {
            Some(pk) => self.add_pubkey(pk)?,
            None => NO_INDEX,
        };

        let (disc_offset, disc_blob_offset, disc_len) = match &constraint.discriminator {
            Some(disc) => {
                let blob_off = self.add_blob(&disc.bytes)?;
                (disc.offset, blob_off, disc.bytes.len() as u8)
            }
            None => (0u16, 0u16, 0u8),
        };
        let disc_end = if disc_len > 0 {
            u32::from(disc_offset) + u32::from(disc_len)
        } else {
            0
        };
        let min_data_len = constraint
            .min_data_length
            .max(inferred_min_data_len)
            .max(disc_end);

        let mut out = [0u8; 16];
        out[0] = flags;
        out[1] = addr_idx;
        out[2] = owner_a_idx;
        out[3] = owner_b_idx;
        out[4..8].copy_from_slice(&min_data_len.to_le_bytes());
        out[8..10].copy_from_slice(&disc_offset.to_le_bytes());
        out[10..12].copy_from_slice(&disc_blob_offset.to_le_bytes());
        out[12] = disc_len;
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_steps(
        &mut self,
        steps: &[Step],
        loop_kind: Option<LoopKind>,
        if_depth: usize,
        bindings: &mut HashMap<String, ExprResult>,
        carried: &HashSet<String>,
        loop_locals: &mut HashSet<String>,
        mutable_names: &HashSet<String>,
        path: &str,
    ) -> Result<(), CompileError> {
        for (index, current) in steps.iter().enumerate() {
            let step_path = format!("{path}[{index}]");
            let step_label = current.label_text().map(str::to_string);
            self.set_location(step_path.clone(), step_label.clone());

            match &current.0 {
                StepNode::Loop(body) => {
                    if loop_kind.is_some() {
                        return fail("Nested loops are not supported");
                    }
                    let mut carried_names = HashSet::new();
                    let mut carried_refs = Vec::new();
                    for name in body.carry.as_deref().unwrap_or_default() {
                        let Some(mut binding) = bindings.get(name).copied() else {
                            return fail(format!(
                                "Carried variable must be defined before the loop: {name}"
                            ));
                        };
                        let vref = VRegRef {
                            bank: binding.bank,
                            vreg: binding.vreg,
                        };
                        if self.shares_vreg(name, vref, bindings) {
                            binding = self.emit_move(binding);
                            bindings.insert(name.clone(), binding);
                        }
                        carried_names.insert(name.clone());
                        carried_refs.push(VRegRef {
                            bank: binding.bank,
                            vreg: binding.vreg,
                        });
                    }

                    let pre_loop_invoked = self.has_invoked;
                    let (start_pc, body_start_pc) = if let Some((count_expr, max)) = &body.repeat {
                        let count = self.compile_expression(count_expr, None, bindings)?;
                        require_type(count, ValueType::U64, "repeat count")?;
                        let loop_ir_idx = self.ir.len();
                        let start_pc = self.push_ir(
                            2,
                            None,
                            vec![VRegRef {
                                bank: count.bank,
                                vreg: count.vreg,
                            }],
                            None,
                            IrOp::Repeat {
                                count_w64: count.vreg,
                                max: *max as u8,
                                body_words: 0,
                            },
                        );
                        let body_start_pc = self.current_word_pc;
                        let mut child_bindings = bindings.clone();
                        let mut child_locals = HashSet::new();
                        let child_mutable = carried_names.clone();
                        self.compile_steps(
                            &body.steps,
                            Some(LoopKind::Count),
                            0,
                            &mut child_bindings,
                            &carried_names,
                            &mut child_locals,
                            &child_mutable,
                            &format!("{step_path}.steps"),
                        )?;
                        let body_words = self.current_word_pc - body_start_pc;
                        if body_words < 1 || body_words > usize::from(u16::MAX) {
                            return fail(format!("Invalid repeat body word length: {body_words}"));
                        }
                        if let IrOp::Repeat {
                            body_words: slot, ..
                        } = &mut self.ir[loop_ir_idx].op
                        {
                            *slot = body_words as u16;
                        }
                        (start_pc, body_start_pc)
                    } else {
                        let loop_ir_idx = self.ir.len();
                        let start_pc = self.push_ir(
                            1,
                            None,
                            Vec::new(),
                            None,
                            IrOp::ForEach { body_words: 0 },
                        );
                        let body_start_pc = self.current_word_pc;
                        let mut child_bindings = bindings.clone();
                        let mut child_locals = HashSet::new();
                        let child_mutable = carried_names.clone();
                        self.compile_steps(
                            &body.steps,
                            Some(LoopKind::Rows),
                            0,
                            &mut child_bindings,
                            &carried_names,
                            &mut child_locals,
                            &child_mutable,
                            &format!("{step_path}.steps"),
                        )?;
                        let body_words = self.current_word_pc - body_start_pc;
                        if body_words < 1 || body_words > usize::from(u16::MAX) {
                            return fail(format!("Invalid forEach body word length: {body_words}"));
                        }
                        if let IrOp::ForEach { body_words: slot } = &mut self.ir[loop_ir_idx].op {
                            *slot = body_words as u16;
                        }
                        (start_pc, body_start_pc)
                    };

                    self.loop_spans.push(LoopSpan {
                        start_pc,
                        body_start_pc,
                        end_pc: self.current_word_pc - 1,
                        carried: carried_refs,
                    });
                    self.has_invoked = pre_loop_invoked;
                }
                StepNode::If {
                    condition,
                    then_steps,
                    else_steps,
                    ..
                } => {
                    if if_depth + 1 > MAX_IF_DEPTH {
                        return fail(format!(
                            "Structured if nesting exceeds maximum depth of {MAX_IF_DEPTH}"
                        ));
                    }
                    let mut target_order = Vec::new();
                    let mut target_seen = HashSet::new();
                    collect_assign_targets(then_steps, &mut target_order, &mut target_seen);
                    if let Some(e) = else_steps {
                        collect_assign_targets(e, &mut target_order, &mut target_seen);
                    }
                    let mut outer_assigned = Vec::new();
                    let mut branch_mutable = mutable_names.clone();
                    for target_name in &target_order {
                        let Some(mut binding) = bindings.get(target_name).copied() else {
                            continue;
                        };
                        if loop_kind.is_some()
                            && !carried.contains(target_name)
                            && !loop_locals.contains(target_name)
                        {
                            continue;
                        }
                        let vref = VRegRef {
                            bank: binding.bank,
                            vreg: binding.vreg,
                        };
                        if self.shares_vreg(target_name, vref, bindings) {
                            binding = self.emit_move(binding);
                            bindings.insert(target_name.clone(), binding);
                        }
                        outer_assigned.push(VRegRef {
                            bank: binding.bank,
                            vreg: binding.vreg,
                        });
                        branch_mutable.insert(target_name.clone());
                    }

                    let cond = self.compile_expression(condition, loop_kind, bindings)?;
                    require_type(cond, ValueType::Bool, "if condition")?;
                    let if_ir_idx = self.ir.len();
                    let if_pc = self.push_ir(
                        1,
                        None,
                        vec![VRegRef {
                            bank: cond.bank,
                            vreg: cond.vreg,
                        }],
                        None,
                        IrOp::If {
                            cond_w64: cond.vreg,
                            skip: 0,
                        },
                    );

                    let pre_invoked = self.has_invoked;
                    let pre_ret_set = self.return_data_set;

                    let mut then_bindings = bindings.clone();
                    let mut then_locals = loop_locals.clone();
                    self.compile_steps(
                        then_steps,
                        loop_kind,
                        if_depth + 1,
                        &mut then_bindings,
                        carried,
                        &mut then_locals,
                        &branch_mutable,
                        &format!("{step_path}.then"),
                    )?;
                    let then_invoked = self.has_invoked;
                    let then_ret_set = self.return_data_set;

                    if let Some(else_list) = else_steps.as_ref().filter(|e| !e.is_empty()) {
                        let else_ir_idx = self.ir.len();
                        let else_pc =
                            self.push_ir(1, None, Vec::new(), None, IrOp::Else { skip: 0 });
                        let if_skip = else_pc - if_pc + 1;
                        if if_skip < 2 || if_skip > usize::from(u16::MAX) {
                            return fail(format!("Invalid if skip offset: {if_skip}"));
                        }
                        if let IrOp::If { skip, .. } = &mut self.ir[if_ir_idx].op {
                            *skip = if_skip as u16;
                        }

                        self.has_invoked = pre_invoked;
                        self.return_data_set = pre_ret_set;
                        let mut else_bindings = bindings.clone();
                        let mut else_locals = loop_locals.clone();
                        self.compile_steps(
                            else_list,
                            loop_kind,
                            if_depth + 1,
                            &mut else_bindings,
                            carried,
                            &mut else_locals,
                            &branch_mutable,
                            &format!("{step_path}.else"),
                        )?;
                        let else_invoked = self.has_invoked;
                        let else_ret_set = self.return_data_set;

                        let endif_pc = self.push_ir(1, None, Vec::new(), None, IrOp::Endif);
                        let else_skip = endif_pc - else_pc + 1;
                        if else_skip < 2 || else_skip > usize::from(u16::MAX) {
                            return fail(format!("Invalid else skip offset: {else_skip}"));
                        }
                        if let IrOp::Else { skip } = &mut self.ir[else_ir_idx].op {
                            *skip = else_skip as u16;
                        }

                        self.has_invoked = then_invoked && else_invoked;
                        self.return_data_set = then_ret_set || else_ret_set;
                        if !outer_assigned.is_empty() {
                            self.if_assign_spans.push(IfAssignSpan {
                                endif_pc,
                                assigned: outer_assigned,
                            });
                        }
                    } else {
                        let endif_pc = self.push_ir(1, None, Vec::new(), None, IrOp::Endif);
                        let if_skip = endif_pc - if_pc + 1;
                        if if_skip < 2 || if_skip > usize::from(u16::MAX) {
                            return fail(format!("Invalid if skip offset: {if_skip}"));
                        }
                        if let IrOp::If { skip, .. } = &mut self.ir[if_ir_idx].op {
                            *skip = if_skip as u16;
                        }
                        self.has_invoked = pre_invoked;
                        self.return_data_set = pre_ret_set || then_ret_set;
                        if !outer_assigned.is_empty() {
                            self.if_assign_spans.push(IfAssignSpan {
                                endif_pc,
                                assigned: outer_assigned,
                            });
                        }
                    }
                }
                StepNode::BreakIf { condition, .. } => {
                    if loop_kind.is_none() {
                        return fail("breakIf is only valid inside a loop");
                    }
                    let cond = self.compile_expression(condition, loop_kind, bindings)?;
                    require_type(cond, ValueType::Bool, "breakIf condition")?;
                    self.push_ir(
                        1,
                        None,
                        vec![VRegRef {
                            bank: cond.bank,
                            vreg: cond.vreg,
                        }],
                        None,
                        IrOp::BreakIf {
                            cond_w64: cond.vreg,
                        },
                    );
                }
                StepNode::Let { name, value, .. } => {
                    if bindings.contains_key(name) {
                        return fail(format!("Variable already defined: {name}"));
                    }
                    let mut val = self.compile_expression(value, loop_kind, bindings)?;
                    if mutable_names.iter().any(|n| {
                        bindings
                            .get(n)
                            .is_some_and(|c| c.bank == val.bank && c.vreg == val.vreg)
                    }) {
                        val = self.emit_move(val);
                    }
                    bindings.insert(name.clone(), val);
                    if loop_kind.is_some() {
                        loop_locals.insert(name.clone());
                    }
                }
                StepNode::Assign { name, value, .. } => {
                    if loop_kind.is_none() && if_depth == 0 {
                        return fail("assign is only valid inside a loop or if/else block");
                    }
                    let Some(binding) = bindings.get(name).copied() else {
                        return fail(format!("Unknown variable: {name}"));
                    };
                    if loop_kind.is_some()
                        && !carried.contains(name)
                        && !(if_depth > 0 && loop_locals.contains(name))
                    {
                        return fail(format!(
                            "assign target must be listed in the loop's carry: {name}"
                        ));
                    }
                    let val = self.compile_expression(value, loop_kind, bindings)?;
                    if val.ty != binding.ty
                        || (val.ty == ValueType::Bytes && val.max_length > binding.max_length)
                    {
                        return fail(format!(
                            "assign to {name} must keep its {} type and size",
                            binding.ty.name()
                        ));
                    }
                    self.emit_move_into(binding, val);
                }
                StepNode::Require { condition, .. } => {
                    let mut conjuncts = Vec::new();
                    flatten_conjunction(condition, &mut conjuncts);
                    for conjunct in conjuncts {
                        let cond = self.compile_expression(conjunct, loop_kind, bindings)?;
                        require_type(cond, ValueType::Bool, "require condition")?;
                        self.push_ir(
                            1,
                            None,
                            vec![VRegRef {
                                bank: cond.bank,
                                vreg: cond.vreg,
                            }],
                            None,
                            IrOp::Require {
                                cond_w64: cond.vreg,
                            },
                        );
                    }
                }
                StepNode::RevalidateAccount { account, .. } => {
                    let acct_ref = self.encode_account_ref(account, loop_kind)?;
                    self.push_ir(
                        1,
                        None,
                        Vec::new(),
                        None,
                        IrOp::RevalidateAccount { acct_ref },
                    );
                }
                StepNode::CaptureReturnData {
                    name,
                    expected_program,
                    ..
                } => {
                    if bindings.contains_key(name) {
                        return fail(format!("Variable already defined: {name}"));
                    }
                    let expected_prog = if let Some(prog_ref) = expected_program {
                        let constraint = self.constraint_for(prog_ref, loop_kind)?;
                        if !constraint.executable {
                            return fail(
                                "captureReturnData expectedProgram account must require executable=true",
                            );
                        }
                        self.encode_account_ref(prog_ref, loop_kind)?
                    } else {
                        if !self.has_invoked {
                            return fail(
                                "captureReturnData without expectedProgram requires a prior unconditional invoke",
                            );
                        }
                        NO_INDEX
                    };
                    let dst = self.alloc_vreg(ValueType::Bytes);
                    self.push_ir(
                        1,
                        Some(dst),
                        Vec::new(),
                        None,
                        IrOp::CaptureReturnData {
                            dst_bytes: dst.vreg,
                            expected_prog,
                        },
                    );
                    bindings.insert(
                        name.clone(),
                        ExprResult {
                            bank: BANK_BYTES,
                            vreg: dst.vreg,
                            ty: ValueType::Bytes,
                            max_length: MAX_RETURN_DATA_LEN,
                        },
                    );
                    if loop_kind.is_some() {
                        loop_locals.insert(name.clone());
                    }
                }
                StepNode::GuardSignerGroup(guard) => {
                    let group_idx = self.group_index(&guard.group)?;
                    let signer_ref = self.encode_account_ref(&guard.signer, loop_kind)?;
                    let mut allowed_mask = 0u64;
                    for allowed_ref in &guard.allowed {
                        match allowed_ref {
                            AccountRef::Fixed(name) => {
                                let Some(&idx) = self.fixed_indices.get(name) else {
                                    return fail(format!("Unknown fixed account: {name}"));
                                };
                                allowed_mask |= 1u64 << idx;
                            }
                            AccountRef::Iteration(name) => {
                                if loop_kind != Some(LoopKind::Rows) {
                                    return fail("Iteration accounts are only valid inside forEach");
                                }
                                let Some(&idx) = self.batch_indices.get(name) else {
                                    return fail(format!("Unknown batch account: {name}"));
                                };
                                allowed_mask |= 1u64 << (self.template.accounts.len() + idx);
                            }
                        }
                    }
                    let mut flags = 0u8;
                    if guard.require_sorted_unique {
                        flags |= GUARD_FLAG_REQUIRE_SORTED_UNIQUE;
                    }
                    if guard.allow_signer_writable {
                        flags |= GUARD_FLAG_ALLOW_SIGNER_WRITABLE;
                    }
                    let lo = (allowed_mask & 0xffff_ffff) as u32;
                    let hi = ((allowed_mask >> 32) & 0xffff_ffff) as u32;
                    self.push_ir(
                        3,
                        None,
                        Vec::new(),
                        None,
                        IrOp::GuardSignerGroup {
                            flags,
                            group_idx,
                            signer_ref,
                            lo,
                            hi,
                        },
                    );
                }
                StepNode::Emit { parts, .. } => {
                    self.compile_output(true, parts, loop_kind, bindings)?;
                }
                StepNode::SetReturnData { parts, .. } => {
                    self.compile_output(false, parts, loop_kind, bindings)?;
                }
                StepNode::Invoke(invoke) => {
                    self.compile_invoke(invoke, loop_kind, bindings)?;
                    if invoke.when.is_none() {
                        self.has_invoked = true;
                    }
                }
                StepNode::WriteGrantState {
                    offset,
                    ty: read_ty,
                    value,
                    ..
                } => {
                    let width = read_ty.width();
                    if *offset < 0 || (*offset as usize) + width > MAX_GRANT_STATE_LEN {
                        return fail(format!(
                            "writeGrantState {} at offset {offset} exceeds {MAX_GRANT_STATE_LEN} bytes",
                            read_ty.name()
                        ));
                    }
                    let val = self.compile_expression(value, loop_kind, bindings)?;
                    let expected = read_result_type(*read_ty);
                    require_type(val, expected, &format!("writeGrantState {}", read_ty.name()))?;
                    let kind = read_kind_code(*read_ty);
                    let src = VRegRef {
                        bank: val.bank,
                        vreg: val.vreg,
                    };
                    self.push_ir(
                        2,
                        None,
                        vec![src],
                        None,
                        IrOp::WriteGrantState {
                            kind,
                            src,
                            offset: *offset as u16,
                        },
                    );
                }
                StepNode::Inline { .. } => {
                    return fail("Unexpanded step kind: inline");
                }
                StepNode::Invalid(message) => return fail(message.clone()),
            }
            self.set_location(step_path, step_label);
        }
        Ok(())
    }

    fn compile_invoke(
        &mut self,
        invoke: &Invoke,
        loop_kind: Option<LoopKind>,
        bindings: &HashMap<String, ExprResult>,
    ) -> Result<(), CompileError> {
        let step_name = if invoke.vault_signed {
            "invokeVaultSigned"
        } else {
            "invoke"
        };
        if self.return_data_set {
            return fail(format!(
                "{step_name} cannot follow setReturnData: invoking a program clears the return data"
            ));
        }
        let program_account = self.encode_account_ref(&invoke.program, loop_kind)?;
        let program_constraint = self.constraint_for(&invoke.program, loop_kind)?.clone();
        require_pinned_program(
            &invoke.program,
            &program_constraint,
            if invoke.vault_signed {
                "InvokeVaultSigned program"
            } else {
                "Invoke program"
            },
        )?;
        if let (Some(expected), Some(pinned)) = (invoke.program_address, program_constraint.address)
        {
            if expected != pinned {
                return fail(format!(
                    "Invoke targets program {} but account {} pins {}",
                    hex_lower(&expected),
                    invoke.program.name(),
                    hex_lower(&pinned)
                ));
            }
        }
        if invoke.accounts.len() > MAX_CPI_ACCOUNTS {
            return fail(format!("CPI passes more than {MAX_CPI_ACCOUNTS} accounts"));
        }

        let account_start = self.cpi_accounts.len();
        let mut vault_signer_count = 0usize;
        for acc in &invoke.accounts {
            let acc_ref = self.encode_account_ref(&acc.account, loop_kind)?;
            let constraint = self.constraint_for(&acc.account, loop_kind)?;
            if acc.signer && acc.vault_signer {
                return fail("CPI account cannot set both signer and vaultSigner");
            }
            if acc.vault_signer && !invoke.vault_signed {
                return fail(
                    "CPI vaultSigner account requires step.invokeVaultSigned, not step.invoke",
                );
            }
            if acc.vault_signer && !constraint.vault_signer {
                return fail(
                    "CPI vaultSigner is not declared vaultSigner: true in its account schema",
                );
            }
            if acc.signer && !constraint.signer {
                return fail("CPI signer is not required by its account schema");
            }
            if acc.writable && !constraint.writable {
                return fail("CPI writable account is not writable in its schema");
            }
            if acc.dynamic_writable && !constraint.dynamic_writable {
                return fail("CPI dynamicWritable account is not dynamicWritable in its schema");
            }
            if acc.vault_signer {
                vault_signer_count += 1;
            }
            let mut flags = 0u8;
            if acc.signer {
                flags |= ACCOUNT_SIGNER;
            }
            if acc.vault_signer {
                flags |= ACCOUNT_VAULT_SIGNER;
            }
            if acc.writable {
                flags |= ACCOUNT_WRITABLE;
            }
            if acc.dynamic_writable {
                flags |= ACCOUNT_DYNAMIC_WRITABLE;
            }
            self.cpi_accounts.push([acc_ref, flags]);
        }
        if invoke.vault_signed && vault_signer_count == 0 {
            return fail("invokeVaultSigned requires at least one account with vaultSigner: true");
        }

        let (segment_start, max_data_len) =
            self.compile_data_parts(&invoke.data, loop_kind, bindings)?;
        if max_data_len > MAX_CPI_DATA_LEN {
            return fail(format!("CPI data can exceed {MAX_CPI_DATA_LEN} bytes"));
        }

        let account_group = match &invoke.account_group {
            Some(group) => self.group_index(group)?,
            None => NO_INDEX,
        };
        let cpi_index = self.cpis.len() as u8;
        self.cpis.push(IrCpi {
            program_account,
            account_group,
            account_start: account_start as u16,
            account_len: invoke.accounts.len() as u8,
            segment_start: segment_start as u16,
            segment_len: invoke.data.len() as u8,
            max_data_len: max_data_len as u16,
        });

        let guard = match &invoke.when {
            Some(when) => {
                let g = self.compile_expression(when, loop_kind, bindings)?;
                require_type(g, ValueType::Bool, &format!("{step_name} guard"))?;
                Some(g)
            }
            None => None,
        };
        let reads = guard
            .map(|g| {
                vec![VRegRef {
                    bank: BANK_W64,
                    vreg: g.vreg,
                }]
            })
            .unwrap_or_default();
        self.push_ir(
            1,
            None,
            reads,
            Some((segment_start, invoke.data.len())),
            IrOp::Invoke {
                vault_signed: invoke.vault_signed,
                cpi_index,
                guard_w64: guard.map(|g| g.vreg),
            },
        );
        Ok(())
    }

    fn compile_output(
        &mut self,
        is_emit: bool,
        parts: &[DataPart],
        loop_kind: Option<LoopKind>,
        bindings: &HashMap<String, ExprResult>,
    ) -> Result<(), CompileError> {
        if is_emit {
            let valid_tag = match parts.first().map(|p| &p.0) {
                Some(DataNode::Literal(bytes)) if bytes.len() >= MIN_EMIT_TAG_LEN => {
                    if bytes.starts_with(&RUN_EVENT_TAG_FAMILY) {
                        let family = core::str::from_utf8(&RUN_EVENT_TAG_FAMILY).unwrap_or("BEV");
                        return fail(format!(
                            "emit tag cannot start with \"{family}\": that tag family is reserved for Ballista's run event"
                        ));
                    }
                    true
                }
                _ => false,
            };
            if !valid_tag {
                return fail(format!(
                    "emit must start with a literal tag of at least {MIN_EMIT_TAG_LEN} bytes, so its log cannot pass for Ballista's run event"
                ));
            }
        } else {
            if loop_kind.is_some() {
                return fail("setReturnData is not allowed inside a loop");
            }
            if self.return_data_set {
                return fail("setReturnData may appear only once per execution path");
            }
            self.return_data_set = true;
        }
        let (segment_start, max_length) = self.compile_data_parts(parts, loop_kind, bindings)?;
        if max_length > MAX_RETURN_DATA_LEN {
            let kind = if is_emit { "emit" } else { "setReturnData" };
            return fail(format!(
                "{kind} can encode {max_length} bytes; maximum is {MAX_RETURN_DATA_LEN}"
            ));
        }
        let op = if is_emit { OP_EMIT } else { OP_SET_RETURN_DATA };
        self.push_ir(
            2,
            None,
            Vec::new(),
            Some((segment_start, parts.len())),
            IrOp::Output {
                op,
                seg_start: segment_start as u16,
                seg_len: parts.len() as u8,
            },
        );
        Ok(())
    }

    fn compile_data_parts(
        &mut self,
        parts: &[DataPart],
        loop_kind: Option<LoopKind>,
        bindings: &HashMap<String, ExprResult>,
    ) -> Result<(usize, usize), CompileError> {
        let mut compiled = Vec::with_capacity(parts.len());
        let mut total = 0usize;
        for part in parts {
            let (seg, max_len) = self.compile_data_part(part, loop_kind, bindings)?;
            total += max_len;
            compiled.push(seg);
        }
        let segment_start = self.segments.len();
        self.segments.extend(compiled);
        Ok((segment_start, total))
    }

    fn compile_data_part(
        &mut self,
        part: &DataPart,
        loop_kind: Option<LoopKind>,
        bindings: &HashMap<String, ExprResult>,
    ) -> Result<(IrSegment, usize), CompileError> {
        match &part.0 {
            DataNode::Literal(bytes) => {
                if bytes.is_empty() {
                    return fail("Literal data part cannot be empty");
                }
                let offset = self.add_blob(bytes)?;
                Ok((
                    IrSegment {
                        kind: DATA_LITERAL,
                        bank: None,
                        vreg: 0,
                        offset,
                        len: bytes.len() as u16,
                    },
                    bytes.len(),
                ))
            }
            DataNode::Encoded(encoding, expr) => {
                let value = self.compile_expression(expr, loop_kind, bindings)?;
                let (expected_ty, kind, width) = match encoding {
                    Encoding::U8 => (ValueType::U64, DATA_REG_U8, 1),
                    Encoding::U16 => (ValueType::U64, DATA_REG_U16, 2),
                    Encoding::U32 => (ValueType::U64, DATA_REG_U32, 4),
                    Encoding::I32 => (ValueType::I64, DATA_REG_I32, 4),
                    Encoding::U64 => (ValueType::U64, DATA_REG_U64, 8),
                    Encoding::I64 => (ValueType::I64, DATA_REG_I64, 8),
                    Encoding::U128 => (ValueType::U128, DATA_REG_U128, 16),
                    Encoding::I128 => (ValueType::I128, DATA_REG_I128, 16),
                    Encoding::Pubkey => (ValueType::Pubkey, DATA_REG_PUBKEY, 32),
                    Encoding::Bool => (ValueType::Bool, DATA_REG_BOOL, 1),
                    Encoding::Bytes => (ValueType::Bytes, DATA_REG_BYTES, value.max_length),
                };
                require_type(value, expected_ty, &format!("{} encoding", encoding.name()))?;
                Ok((
                    IrSegment {
                        kind,
                        bank: Some(value.bank),
                        vreg: value.vreg,
                        offset: 0,
                        len: 0,
                    },
                    width,
                ))
            }
        }
    }

    fn compile_expression(
        &mut self,
        current: &Expr,
        loop_kind: Option<LoopKind>,
        bindings: &HashMap<String, ExprResult>,
    ) -> Result<ExprResult, CompileError> {
        match &current.0 {
            Node::Input(name) => {
                if let Some(&loaded) = self.fixed_inputs.get(name) {
                    return Ok(loaded);
                }
                let Some(&index) = self.input_indices.get(name) else {
                    return fail(format!("Unknown input: {name}"));
                };
                let ty_def = self.template.inputs[index].1;
                let ty = ty_def.value_type();
                let max_length = ty_def.max_length();
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::LoadInput {
                        dst,
                        input_ref: index as u8,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length,
                })
            }
            Node::RowInput(name) => {
                if loop_kind != Some(LoopKind::Rows) {
                    return fail("Row inputs are only valid inside forEach");
                }
                let Some(&index) = self.row_input_indices.get(name) else {
                    return fail(format!("Unknown row input: {name}"));
                };
                let ty_def = self.template.batch.as_ref().unwrap().row_inputs[index].1;
                let ty = ty_def.value_type();
                let max_length = ty_def.max_length();
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::LoadInput {
                        dst,
                        input_ref: ITERATION_ACCOUNT_BIT | (index as u8),
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length,
                })
            }
            Node::Variable(name) => bindings
                .get(name)
                .copied()
                .ok_or_else(|| CompileError::new(format!("Unknown variable: {name}"))),
            Node::Literal(lit) => {
                let key = literal_key(lit);
                if let Some(&loaded) = self.hoisted_constants.get(&key) {
                    return Ok(loaded);
                }
                self.emit_literal(lit)
            }
            Node::AccountField(acct, field) => {
                let acct_ref = self.encode_account_ref(acct, loop_kind)?;
                let (sub, ty) = match field {
                    AccountField::Key => (META_KEY, ValueType::Pubkey),
                    AccountField::Owner => (META_OWNER, ValueType::Pubkey),
                    AccountField::Lamports => (META_LAMPORTS, ValueType::U64),
                    AccountField::DataLength => (META_DATA_LEN, ValueType::U64),
                    AccountField::IsEmpty => (META_IS_EMPTY, ValueType::Bool),
                    AccountField::IsWritable => (META_IS_WRITABLE, ValueType::Bool),
                };
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::AccountMeta {
                        sub,
                        dst,
                        arg: acct_ref,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::LoopIndex => {
                if loop_kind.is_none() {
                    return fail("loopIndex is only valid inside a loop");
                }
                let dst = self.alloc_vreg(ValueType::U64);
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::AccountMeta {
                        sub: META_LOOP_INDEX,
                        dst,
                        arg: 0,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::U64,
                    max_length: 0,
                })
            }
            Node::AccountGroupLength(group) => {
                let group_idx = self.group_index(group)?;
                let dst = self.alloc_vreg(ValueType::U64);
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::AccountMeta {
                        sub: META_GROUP_LEN,
                        dst,
                        arg: group_idx,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::U64,
                    max_length: 0,
                })
            }
            Node::AccountData {
                account,
                offset,
                ty: read_ty,
            } => {
                let acct_ref = self.encode_account_ref(account, loop_kind)?;
                let constraint = self.constraint_for(account, loop_kind)?.clone();
                require_pinned_for_read(account, &constraint)?;
                let ty = read_result_type(*read_ty);
                let kind = read_kind_code(*read_ty);
                let dst = self.alloc_vreg(ty);
                match offset.as_ref() {
                    Offset::Static(off) => {
                        if *off < 0 || *off > i64::from(u16::MAX) {
                            return fail("Static accountData offset must be u16");
                        }
                        self.raise_data_floor(account, (*off as u32) + read_ty.width() as u32);
                        self.push_ir(
                            2,
                            Some(dst),
                            Vec::new(),
                            None,
                            IrOp::ReadAccount {
                                sub_flags: kind,
                                dst,
                                acct_ref,
                                dyn_off: None,
                                static_off: *off as u16,
                                dyn_len: None,
                                static_len: 0,
                            },
                        );
                    }
                    Offset::Dynamic(off_expr) => {
                        let off = self.compile_expression(off_expr, loop_kind, bindings)?;
                        require_type(off, ValueType::U64, "accountData offset")?;
                        self.push_ir(
                            2,
                            Some(dst),
                            vec![VRegRef {
                                bank: BANK_W64,
                                vreg: off.vreg,
                            }],
                            None,
                            IrOp::ReadAccount {
                                sub_flags: kind | READ_FLAG_DYN_OFFSET,
                                dst,
                                acct_ref,
                                dyn_off: Some(off.vreg),
                                static_off: 0,
                                dyn_len: None,
                                static_len: 0,
                            },
                        );
                    }
                }
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::AccountDataBytes {
                account,
                offset,
                length,
            } => {
                let acct_ref = self.encode_account_ref(account, loop_kind)?;
                let constraint = self.constraint_for(account, loop_kind)?.clone();
                require_pinned_for_read(account, &constraint)?;
                if constraint.writable || constraint.dynamic_writable {
                    return fail(format!(
                        "accountDataBytes reads only read-only accounts; {} is declared writable or dynamicWritable",
                        account.name()
                    ));
                }
                if self.analysis.has_cpis && !constraint.strict_readonly {
                    return fail(format!(
                        "accountDataBytes in a template with CPIs requires strictReadonly: true on account {}",
                        account.name()
                    ));
                }
                let mut sub_flags = READ_BYTES;
                let mut reads = Vec::new();
                let (dyn_off, static_off) = match offset.as_ref() {
                    Offset::Static(off) => (None, *off as u16),
                    Offset::Dynamic(off_expr) => {
                        let off = self.compile_expression(off_expr, loop_kind, bindings)?;
                        require_type(off, ValueType::U64, "accountDataBytes offset")?;
                        sub_flags |= READ_FLAG_DYN_OFFSET;
                        reads.push(VRegRef {
                            bank: BANK_W64,
                            vreg: off.vreg,
                        });
                        (Some(off.vreg), 0u16)
                    }
                };
                let (dyn_len, static_len, max_length) = match length.as_ref() {
                    Length::Static(len) => (None, *len as u16, *len as usize),
                    Length::Dynamic(len_expr) => {
                        let len = self.compile_expression(len_expr, loop_kind, bindings)?;
                        require_type(len, ValueType::U64, "accountDataBytes length")?;
                        sub_flags |= READ_FLAG_DYN_LEN;
                        reads.push(VRegRef {
                            bank: BANK_W64,
                            vreg: len.vreg,
                        });
                        (Some(len.vreg), 0u16, MAX_RETURN_DATA_LEN)
                    }
                };
                if dyn_off.is_none() && dyn_len.is_none() {
                    self.raise_data_floor(account, u32::from(static_off) + u32::from(static_len));
                }
                let dst = self.alloc_vreg(ValueType::Bytes);
                self.push_ir(
                    2,
                    Some(dst),
                    reads,
                    None,
                    IrOp::ReadAccount {
                        sub_flags,
                        dst,
                        acct_ref,
                        dyn_off,
                        static_off,
                        dyn_len,
                        static_len,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_BYTES,
                    vreg: dst.vreg,
                    ty: ValueType::Bytes,
                    max_length,
                })
            }
            Node::ReadBytes {
                value,
                offset,
                ty: read_ty,
            } => {
                let src = self.compile_expression(value, loop_kind, bindings)?;
                require_type(src, ValueType::Bytes, "readBytes source")?;
                let ty = read_result_type(*read_ty);
                let kind = read_kind_code(*read_ty);
                let dst = self.alloc_vreg(ty);
                match offset.as_ref() {
                    Offset::Static(off) => {
                        self.push_ir(
                            2,
                            Some(dst),
                            vec![VRegRef {
                                bank: BANK_BYTES,
                                vreg: src.vreg,
                            }],
                            None,
                            IrOp::ReadBytes {
                                sub_flags: kind,
                                dst,
                                src_bytes: src.vreg,
                                dyn_off: None,
                                static_off: *off as u16,
                            },
                        );
                    }
                    Offset::Dynamic(off_expr) => {
                        let off = self.compile_expression(off_expr, loop_kind, bindings)?;
                        require_type(off, ValueType::U64, "readBytes offset")?;
                        self.push_ir(
                            2,
                            Some(dst),
                            vec![
                                VRegRef {
                                    bank: BANK_BYTES,
                                    vreg: src.vreg,
                                },
                                VRegRef {
                                    bank: BANK_W64,
                                    vreg: off.vreg,
                                },
                            ],
                            None,
                            IrOp::ReadBytes {
                                sub_flags: kind | READ_FLAG_DYN_OFFSET,
                                dst,
                                src_bytes: src.vreg,
                                dyn_off: Some(off.vreg),
                                static_off: 0,
                            },
                        );
                    }
                }
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::SliceBytes {
                value,
                offset,
                length,
            } => {
                let src = self.compile_expression(value, loop_kind, bindings)?;
                require_type(src, ValueType::Bytes, "sliceBytes source")?;
                let mut flags = 0u8;
                let mut reads = vec![VRegRef {
                    bank: BANK_BYTES,
                    vreg: src.vreg,
                }];
                let (dyn_off, static_off) = match offset.as_ref() {
                    Offset::Static(off) => (None, *off as u16),
                    Offset::Dynamic(off_expr) => {
                        let off = self.compile_expression(off_expr, loop_kind, bindings)?;
                        require_type(off, ValueType::U64, "sliceBytes offset")?;
                        flags |= SLICE_FLAG_DYN_OFFSET;
                        reads.push(VRegRef {
                            bank: BANK_W64,
                            vreg: off.vreg,
                        });
                        (Some(off.vreg), 0u16)
                    }
                };
                let (dyn_len, static_len, max_length) = match length.as_ref() {
                    Length::Static(len) => (None, *len as u16, src.max_length.min(*len as usize)),
                    Length::Dynamic(len_expr) => {
                        let len = self.compile_expression(len_expr, loop_kind, bindings)?;
                        require_type(len, ValueType::U64, "sliceBytes length")?;
                        flags |= SLICE_FLAG_DYN_LEN;
                        reads.push(VRegRef {
                            bank: BANK_W64,
                            vreg: len.vreg,
                        });
                        (Some(len.vreg), 0u16, src.max_length)
                    }
                };
                let dst = self.alloc_vreg(ValueType::Bytes);
                self.push_ir(
                    2,
                    Some(dst),
                    reads,
                    None,
                    IrOp::SliceBytes {
                        flags,
                        dst_bytes: dst.vreg,
                        src_bytes: src.vreg,
                        dyn_off,
                        static_off,
                        dyn_len,
                        static_len,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_BYTES,
                    vreg: dst.vreg,
                    ty: ValueType::Bytes,
                    max_length,
                })
            }
            Node::ReturnData { offset, ty: read_ty } => {
                if !self.has_invoked {
                    return fail("returnData requires a prior unconditional invoke");
                }
                if (*offset as usize) + read_ty.width() > MAX_RETURN_DATA_LEN {
                    return fail(format!(
                        "returnData read extends past {MAX_RETURN_DATA_LEN} bytes"
                    ));
                }
                let buf = self.alloc_vreg(ValueType::Bytes);
                self.push_ir(
                    1,
                    Some(buf),
                    Vec::new(),
                    None,
                    IrOp::CaptureReturnData {
                        dst_bytes: buf.vreg,
                        expected_prog: NO_INDEX,
                    },
                );
                let ty = read_result_type(*read_ty);
                let kind = read_kind_code(*read_ty);
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    2,
                    Some(dst),
                    vec![buf],
                    None,
                    IrOp::ReadBytes {
                        sub_flags: kind,
                        dst,
                        src_bytes: buf.vreg,
                        dyn_off: None,
                        static_off: *offset as u16,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::BytesLength(value) => {
                let val = self.compile_expression(value, loop_kind, bindings)?;
                require_type(val, ValueType::Bytes, "bytesLength")?;
                let dst = self.alloc_vreg(ValueType::U64);
                self.push_ir(
                    1,
                    Some(dst),
                    vec![VRegRef {
                        bank: BANK_BYTES,
                        vreg: val.vreg,
                    }],
                    None,
                    IrOp::BytesLen {
                        dst_w64: dst.vreg,
                        src_bytes: val.vreg,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::U64,
                    max_length: 0,
                })
            }
            Node::ClockSlot | Node::ClockUnixTimestamp | Node::ClockEpoch => {
                let (sub, ty) = match current.0 {
                    Node::ClockSlot => (CLOCK_SLOT, ValueType::U64),
                    Node::ClockUnixTimestamp => (CLOCK_UNIX_TIMESTAMP, ValueType::I64),
                    Node::ClockEpoch => (CLOCK_EPOCH, ValueType::U64),
                    _ => unreachable!(),
                };
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::Clock {
                        sub,
                        dst_w64: dst.vreg,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::Sha256(parts) => {
                let (segment_start, max_length) =
                    self.compile_data_parts(parts, loop_kind, bindings)?;
                if max_length > MAX_RETURN_DATA_LEN {
                    return fail(format!(
                        "sha256 input can encode {max_length} bytes; maximum is {MAX_RETURN_DATA_LEN}"
                    ));
                }
                let dst = self.alloc_vreg(ValueType::Pubkey);
                self.push_ir(
                    2,
                    Some(dst),
                    Vec::new(),
                    Some((segment_start, parts.len())),
                    IrOp::Sha256 {
                        dst_pk: dst.vreg,
                        seg_start: segment_start as u16,
                        seg_len: parts.len() as u8,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_PK,
                    vreg: dst.vreg,
                    ty: ValueType::Pubkey,
                    max_length: 0,
                })
            }
            Node::VerifyMerkle {
                leaf,
                root,
                proof,
                mode,
            } => {
                let leaf_res = self.compile_expression(leaf, loop_kind, bindings)?;
                let root_res = self.compile_expression(root, loop_kind, bindings)?;
                let proof_res = self.compile_expression(proof, loop_kind, bindings)?;
                require_type(leaf_res, ValueType::Pubkey, "verifyMerkle leaf")?;
                require_type(root_res, ValueType::Pubkey, "verifyMerkle root")?;
                require_type(proof_res, ValueType::Bytes, "verifyMerkle proof")?;
                let flags = match mode {
                    MerkleMode::Sorted => 0,
                    MerkleMode::Positional => MERKLE_FLAG_POSITIONAL,
                };
                let dst = self.alloc_vreg(ValueType::Bool);
                self.push_ir(
                    2,
                    Some(dst),
                    vec![
                        VRegRef {
                            bank: BANK_PK,
                            vreg: leaf_res.vreg,
                        },
                        VRegRef {
                            bank: BANK_PK,
                            vreg: root_res.vreg,
                        },
                        VRegRef {
                            bank: BANK_BYTES,
                            vreg: proof_res.vreg,
                        },
                    ],
                    None,
                    IrOp::VerifyMerkle {
                        flags,
                        dst_w64: dst.vreg,
                        leaf_pk: leaf_res.vreg,
                        root_pk: root_res.vreg,
                        proof_bytes: proof_res.vreg,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::Bool,
                    max_length: 0,
                })
            }
            Node::Pda {
                program,
                seeds,
                bump,
            } => {
                let prog_ref = self.encode_account_ref(program, loop_kind)?;
                let prog_constraint = self.constraint_for(program, loop_kind)?.clone();
                require_pinned_program(program, &prog_constraint, "PDA program")?;
                if seeds.is_empty() || seeds.len() > MAX_PDA_SEEDS {
                    return fail(format!(
                        "PDA derivation requires 1 to {MAX_PDA_SEEDS} seeds"
                    ));
                }
                let bump_res = match bump {
                    Some(b) => {
                        let res = self.compile_expression(b, loop_kind, bindings)?;
                        require_type(res, ValueType::U64, "PDA bump")?;
                        Some(res)
                    }
                    None => None,
                };
                let mut compiled_seeds = Vec::with_capacity(seeds.len());
                for s in seeds {
                    let val = self.compile_expression(s, loop_kind, bindings)?;
                    let seed_len = if val.ty == ValueType::Bytes {
                        val.max_length
                    } else {
                        fixed_value_length(val.ty)
                    };
                    if seed_len > MAX_PDA_SEED_LEN {
                        return fail(format!(
                            "PDA seed can exceed {MAX_PDA_SEED_LEN} bytes"
                        ));
                    }
                    compiled_seeds.push(val);
                }
                let segment_start = self.segments.len();
                for s in &compiled_seeds {
                    self.segments.push(seed_segment(*s));
                }
                let seg_len = compiled_seeds.len();
                let dst = self.alloc_vreg(ValueType::Pubkey);
                let op = if bump_res.is_some() {
                    OP_CREATE_PDA
                } else {
                    OP_DERIVE_PDA
                };
                let reads = bump_res
                    .map(|b| {
                        vec![VRegRef {
                            bank: BANK_W64,
                            vreg: b.vreg,
                        }]
                    })
                    .unwrap_or_default();
                self.push_ir(
                    2,
                    Some(dst),
                    reads,
                    Some((segment_start, seg_len)),
                    IrOp::Pda {
                        op,
                        dst_pk: dst.vreg,
                        prog_ref,
                        seg_start: segment_start as u16,
                        seg_len: seg_len as u8,
                        bump_w64: bump_res.map(|b| b.vreg),
                    },
                );
                Ok(ExprResult {
                    bank: BANK_PK,
                    vreg: dst.vreg,
                    ty: ValueType::Pubkey,
                    max_length: 0,
                })
            }
            Node::Not(value) => {
                let val = self.compile_expression(value, loop_kind, bindings)?;
                require_type(val, ValueType::Bool, "not")?;
                let dst = self.alloc_vreg(ValueType::Bool);
                self.push_ir(
                    1,
                    Some(dst),
                    vec![VRegRef {
                        bank: BANK_W64,
                        vreg: val.vreg,
                    }],
                    None,
                    IrOp::R3Reg {
                        op: OP_ALU_64,
                        dst,
                        a: VRegRef {
                            bank: BANK_W64,
                            vreg: val.vreg,
                        },
                        b: None,
                        sub: ALU64_BOOL_NOT,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::Bool,
                    max_length: 0,
                })
            }
            Node::Neg(value) => {
                let val = self.compile_expression(value, loop_kind, bindings)?;
                match val.ty {
                    ValueType::I64 => {
                        let dst = self.alloc_vreg(ValueType::I64);
                        self.push_ir(
                            1,
                            Some(dst),
                            vec![VRegRef {
                                bank: BANK_W64,
                                vreg: val.vreg,
                            }],
                            None,
                            IrOp::R3Reg {
                                op: OP_ALU_64,
                                dst,
                                a: VRegRef {
                                    bank: BANK_W64,
                                    vreg: val.vreg,
                                },
                                b: None,
                                sub: ALU64_NEG_I64,
                            },
                        );
                        Ok(ExprResult {
                            bank: BANK_W64,
                            vreg: dst.vreg,
                            ty: ValueType::I64,
                            max_length: 0,
                        })
                    }
                    ValueType::I128 => {
                        let dst = self.alloc_vreg(ValueType::I128);
                        self.push_ir(
                            1,
                            Some(dst),
                            vec![VRegRef {
                                bank: BANK_W128,
                                vreg: val.vreg,
                            }],
                            None,
                            IrOp::R3Reg {
                                op: OP_ALU_128,
                                dst,
                                a: VRegRef {
                                    bank: BANK_W128,
                                    vreg: val.vreg,
                                },
                                b: None,
                                sub: ALU128_NEG_I128,
                            },
                        );
                        Ok(ExprResult {
                            bank: BANK_W128,
                            vreg: dst.vreg,
                            ty: ValueType::I128,
                            max_length: 0,
                        })
                    }
                    other => fail(format!("neg requires i64 or i128; received {}", other.name())),
                }
            }
            Node::Abs(value) => {
                let val = self.compile_expression(value, loop_kind, bindings)?;
                match val.ty {
                    ValueType::I64 => {
                        let dst = self.alloc_vreg(ValueType::U64);
                        self.push_ir(
                            1,
                            Some(dst),
                            vec![VRegRef {
                                bank: BANK_W64,
                                vreg: val.vreg,
                            }],
                            None,
                            IrOp::R3Reg {
                                op: OP_ALU_64,
                                dst,
                                a: VRegRef {
                                    bank: BANK_W64,
                                    vreg: val.vreg,
                                },
                                b: None,
                                sub: ALU64_ABS_I64,
                            },
                        );
                        Ok(ExprResult {
                            bank: BANK_W64,
                            vreg: dst.vreg,
                            ty: ValueType::U64,
                            max_length: 0,
                        })
                    }
                    ValueType::I128 => {
                        let dst = self.alloc_vreg(ValueType::U128);
                        self.push_ir(
                            1,
                            Some(dst),
                            vec![VRegRef {
                                bank: BANK_W128,
                                vreg: val.vreg,
                            }],
                            None,
                            IrOp::R3Reg {
                                op: OP_ALU_128,
                                dst,
                                a: VRegRef {
                                    bank: BANK_W128,
                                    vreg: val.vreg,
                                },
                                b: None,
                                sub: ALU128_ABS_I128,
                            },
                        );
                        Ok(ExprResult {
                            bank: BANK_W128,
                            vreg: dst.vreg,
                            ty: ValueType::U128,
                            max_length: 0,
                        })
                    }
                    other => fail(format!("abs requires i64 or i128; received {}", other.name())),
                }
            }
            Node::MultiplyDivide {
                left,
                right,
                divisor,
                round_up,
            } => {
                let l = self.compile_expression(left, loop_kind, bindings)?;
                let r = self.compile_expression(right, loop_kind, bindings)?;
                let d = self.compile_expression(divisor, loop_kind, bindings)?;
                if l.ty != r.ty || l.ty != d.ty || !is_unsigned(l.ty) {
                    return fail("multiplyDivide requires three u64 or three u128 operands");
                }
                let is_128 = l.ty == ValueType::U128;
                let bank = if is_128 { BANK_W128 } else { BANK_W64 };
                let flags = (if *round_up { MUL_DIV_FLAG_ROUND_UP } else { 0 })
                    | (if is_128 { MUL_DIV_FLAG_IS_U128 } else { 0 });
                let dst = self.alloc_vreg(l.ty);
                self.push_ir(
                    2,
                    Some(dst),
                    vec![
                        VRegRef { bank, vreg: l.vreg },
                        VRegRef { bank, vreg: r.vreg },
                        VRegRef { bank, vreg: d.vreg },
                    ],
                    None,
                    IrOp::MulDiv {
                        flags,
                        bank,
                        dst: dst.vreg,
                        a: l.vreg,
                        b: r.vreg,
                        c: d.vreg,
                    },
                );
                Ok(ExprResult {
                    bank,
                    vreg: dst.vreg,
                    ty: l.ty,
                    max_length: 0,
                })
            }
            Node::PowerOfTen { exponent, u64_out } => {
                let exp = self.compile_expression(exponent, loop_kind, bindings)?;
                require_type(exp, ValueType::U64, "powerOfTen")?;
                let out_ty = if *u64_out {
                    ValueType::U64
                } else {
                    ValueType::U128
                };
                let dst = self.alloc_vreg(out_ty);
                self.push_ir(
                    1,
                    Some(dst),
                    vec![VRegRef {
                        bank: BANK_W64,
                        vreg: exp.vreg,
                    }],
                    None,
                    IrOp::Pow10 {
                        flag: if *u64_out {
                            POW10_FLAG_U64
                        } else {
                            POW10_FLAG_U128
                        },
                        dst,
                        exp_w64: exp.vreg,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty: out_ty,
                    max_length: 0,
                })
            }
            Node::SignedDelta {
                after,
                before,
                target,
            } => {
                let a = self.compile_expression(after, loop_kind, bindings)?;
                let b = self.compile_expression(before, loop_kind, bindings)?;
                if a.ty != b.ty {
                    return fail("signedDelta requires matching operand types");
                }
                let (mode, out_ty) = match (a.ty, target) {
                    (ValueType::U64, Some(SignedDeltaTarget::I64)) => {
                        (DELTA_U64_TO_I64, ValueType::I64)
                    }
                    (ValueType::U64, _) => (DELTA_U64_TO_I128, ValueType::I128),
                    (ValueType::I64, Some(SignedDeltaTarget::I64)) => {
                        return fail("signedDelta(i64, i64) outputs i128");
                    }
                    (ValueType::I64, _) => (DELTA_I64_TO_I128, ValueType::I128),
                    (ValueType::U128, Some(SignedDeltaTarget::I64)) => {
                        return fail("signedDelta(u128, u128) outputs i128");
                    }
                    (ValueType::U128, _) => (DELTA_U128_TO_I128, ValueType::I128),
                    (other, _) => {
                        return fail(format!(
                            "signedDelta requires u64, i64, or u128 operands; received {}",
                            other.name()
                        ));
                    }
                };
                let dst = self.alloc_vreg(out_ty);
                self.push_ir(
                    1,
                    Some(dst),
                    vec![
                        VRegRef {
                            bank: a.bank,
                            vreg: a.vreg,
                        },
                        VRegRef {
                            bank: b.bank,
                            vreg: b.vreg,
                        },
                    ],
                    None,
                    IrOp::R3Reg {
                        op: OP_SIGNED_DELTA,
                        dst,
                        a: VRegRef {
                            bank: a.bank,
                            vreg: a.vreg,
                        },
                        b: Some(VRegRef {
                            bank: b.bank,
                            vreg: b.vreg,
                        }),
                        sub: mode,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty: out_ty,
                    max_length: 0,
                })
            }
            Node::Cast { to, value } => {
                let val = self.compile_expression(value, loop_kind, bindings)?;
                if !is_numeric(val.ty) {
                    return fail("cast requires a numeric expression");
                }
                let target_ty = match to {
                    CastType::U64 => ValueType::U64,
                    CastType::I64 => ValueType::I64,
                    CastType::U128 => ValueType::U128,
                    CastType::I128 => ValueType::I128,
                };
                if val.ty == target_ty {
                    return Ok(val);
                }
                let dst = self.alloc_vreg(target_ty);
                let (op, sub) = match (val.ty, target_ty) {
                    (ValueType::U64, ValueType::I64) => (OP_ALU_64, ALU64_CAST_U64_TO_I64),
                    (ValueType::I64, ValueType::U64) => (OP_ALU_64, ALU64_CAST_I64_TO_U64),
                    (ValueType::U64, ValueType::U128) => (OP_ALU_128, ALU128_CAST_U64_TO_U128),
                    (ValueType::I64, ValueType::U128) => (OP_ALU_128, ALU128_CAST_I64_TO_U128),
                    (ValueType::U64, ValueType::I128) => (OP_ALU_128, ALU128_CAST_U64_TO_I128),
                    (ValueType::I64, ValueType::I128) => (OP_ALU_128, ALU128_CAST_I64_TO_I128),
                    (ValueType::U128, ValueType::U64) => (OP_ALU_128, ALU128_CAST_U128_TO_U64),
                    (ValueType::U128, ValueType::I64) => (OP_ALU_128, ALU128_CAST_U128_TO_I64),
                    (ValueType::I128, ValueType::I64) => (OP_ALU_128, ALU128_CAST_I128_TO_I64),
                    (ValueType::I128, ValueType::U64) => (OP_ALU_128, ALU128_CAST_I128_TO_U64),
                    (ValueType::U128, ValueType::I128) => (OP_ALU_128, ALU128_CAST_U128_TO_I128),
                    (ValueType::I128, ValueType::U128) => (OP_ALU_128, ALU128_CAST_I128_TO_U128),
                    _ => unreachable!(),
                };
                self.push_ir(
                    1,
                    Some(dst),
                    vec![VRegRef {
                        bank: val.bank,
                        vreg: val.vreg,
                    }],
                    None,
                    IrOp::R3Reg {
                        op,
                        dst,
                        a: VRegRef {
                            bank: val.bank,
                            vreg: val.vreg,
                        },
                        b: None,
                        sub,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty: target_ty,
                    max_length: 0,
                })
            }
            Node::Select {
                condition,
                if_true,
                if_false,
            } => {
                let cond = self.compile_expression(condition, loop_kind, bindings)?;
                let t = self.compile_expression(if_true, loop_kind, bindings)?;
                let f = self.compile_expression(if_false, loop_kind, bindings)?;
                require_type(cond, ValueType::Bool, "select condition")?;
                require_type(f, t.ty, "select branches")?;
                let dst = self.alloc_vreg(t.ty);
                self.push_ir(
                    2,
                    Some(dst),
                    vec![
                        VRegRef {
                            bank: BANK_W64,
                            vreg: cond.vreg,
                        },
                        VRegRef {
                            bank: t.bank,
                            vreg: t.vreg,
                        },
                        VRegRef {
                            bank: f.bank,
                            vreg: f.vreg,
                        },
                    ],
                    None,
                    IrOp::Select {
                        bank: dst.bank,
                        dst: dst.vreg,
                        cond_w64: cond.vreg,
                        if_true: t.vreg,
                        if_false: f.vreg,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty: t.ty,
                    max_length: t.max_length.max(f.max_length),
                })
            }
            Node::InstructionCount(sysvar) | Node::CurrentInstructionIndex(sysvar) => {
                let sysvar_ref = self.encode_sysvar(sysvar)?;
                let sub = match current.0 {
                    Node::InstructionCount(_) => IX_META_COUNT,
                    Node::CurrentInstructionIndex(_) => IX_META_CURRENT_IDX,
                    _ => unreachable!(),
                };
                let dst = self.alloc_vreg(ValueType::U64);
                self.push_ir(
                    2,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::IxMeta {
                        sub,
                        dst,
                        sysvar_ref,
                        ix_w64: None,
                        pos_w64: None,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::U64,
                    max_length: 0,
                })
            }
            Node::Instruction {
                sysvar,
                index,
                field,
            } => {
                let sysvar_ref = self.encode_sysvar(sysvar)?;
                let ix = self.compile_expression(index, loop_kind, bindings)?;
                require_type(ix, ValueType::U64, "instruction index")?;
                let (sub, ty) = match field {
                    InstructionField::Program => (IX_META_PROGRAM, ValueType::Pubkey),
                    InstructionField::AccountCount => (IX_META_ACCT_COUNT, ValueType::U64),
                    InstructionField::DataLength => (IX_META_DATA_LEN, ValueType::U64),
                };
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    2,
                    Some(dst),
                    vec![VRegRef {
                        bank: BANK_W64,
                        vreg: ix.vreg,
                    }],
                    None,
                    IrOp::IxMeta {
                        sub,
                        dst,
                        sysvar_ref,
                        ix_w64: Some(ix.vreg),
                        pos_w64: None,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::InstructionAccount {
                sysvar,
                index,
                position,
                flags,
            } => {
                let sysvar_ref = self.encode_sysvar(sysvar)?;
                let ix = self.compile_expression(index, loop_kind, bindings)?;
                let pos = self.compile_expression(position, loop_kind, bindings)?;
                require_type(ix, ValueType::U64, "instruction index")?;
                require_type(pos, ValueType::U64, "instruction account position")?;
                let (sub, ty) = if *flags {
                    (IX_META_ACCT_FLAGS, ValueType::U64)
                } else {
                    (IX_META_ACCT_KEY, ValueType::Pubkey)
                };
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    2,
                    Some(dst),
                    vec![
                        VRegRef {
                            bank: BANK_W64,
                            vreg: ix.vreg,
                        },
                        VRegRef {
                            bank: BANK_W64,
                            vreg: pos.vreg,
                        },
                    ],
                    None,
                    IrOp::IxMeta {
                        sub,
                        dst,
                        sysvar_ref,
                        ix_w64: Some(ix.vreg),
                        pos_w64: Some(pos.vreg),
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::InstructionData {
                sysvar,
                index,
                offset,
                ty: read_ty,
            } => {
                let sysvar_ref = self.encode_sysvar(sysvar)?;
                let ix = self.compile_expression(index, loop_kind, bindings)?;
                let off = self.compile_expression(offset, loop_kind, bindings)?;
                require_type(ix, ValueType::U64, "instruction index")?;
                require_type(off, ValueType::U64, "instructionData offset")?;
                let kind = read_kind_code(*read_ty);
                let ty = read_result_type(*read_ty);
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    2,
                    Some(dst),
                    vec![
                        VRegRef {
                            bank: BANK_W64,
                            vreg: ix.vreg,
                        },
                        VRegRef {
                            bank: BANK_W64,
                            vreg: off.vreg,
                        },
                    ],
                    None,
                    IrOp::IxRead {
                        sub_flags: kind,
                        dst,
                        sysvar_ref,
                        ix_w64: ix.vreg,
                        off_w64: off.vreg,
                        dyn_len: None,
                        static_len: 0,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::InstructionDataBytes {
                sysvar,
                index,
                offset,
                length,
            } => {
                let sysvar_ref = self.encode_sysvar(sysvar)?;
                let ix = self.compile_expression(index, loop_kind, bindings)?;
                let off = self.compile_expression(offset, loop_kind, bindings)?;
                require_type(ix, ValueType::U64, "instruction index")?;
                require_type(off, ValueType::U64, "instructionDataBytes offset")?;
                let mut reads = vec![
                    VRegRef {
                        bank: BANK_W64,
                        vreg: ix.vreg,
                    },
                    VRegRef {
                        bank: BANK_W64,
                        vreg: off.vreg,
                    },
                ];
                let mut sub_flags = READ_BYTES;
                let (dyn_len, static_len, max_length) = match length.as_ref() {
                    Length::Static(len) => (None, *len as u16, *len as usize),
                    Length::Dynamic(len_expr) => {
                        let len = self.compile_expression(len_expr, loop_kind, bindings)?;
                        require_type(len, ValueType::U64, "instructionDataBytes length")?;
                        sub_flags |= READ_FLAG_DYN_LEN;
                        reads.push(VRegRef {
                            bank: BANK_W64,
                            vreg: len.vreg,
                        });
                        (Some(len.vreg), 0u16, MAX_RETURN_DATA_LEN)
                    }
                };
                let dst = self.alloc_vreg(ValueType::Bytes);
                self.push_ir(
                    2,
                    Some(dst),
                    reads,
                    None,
                    IrOp::IxRead {
                        sub_flags,
                        dst,
                        sysvar_ref,
                        ix_w64: ix.vreg,
                        off_w64: off.vreg,
                        dyn_len,
                        static_len,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_BYTES,
                    vreg: dst.vreg,
                    ty: ValueType::Bytes,
                    max_length,
                })
            }
            Node::GrantMeta(field) => {
                let (sub, ty) = match field {
                    GrantMetaField::Owner => (META_GRANT_OWNER, ValueType::Pubkey),
                    GrantMetaField::Delegate => (META_GRANT_DELEGATE, ValueType::Pubkey),
                    GrantMetaField::Caller => (META_GRANT_CALLER, ValueType::Pubkey),
                    GrantMetaField::ReadySlot => (META_GRANT_READY_SLOT, ValueType::U64),
                    GrantMetaField::ExpiryTs => (META_GRANT_EXPIRY_TS, ValueType::I64),
                    GrantMetaField::RunsUsed => (META_GRANT_RUNS_USED, ValueType::U64),
                    GrantMetaField::MaxRuns => (META_GRANT_MAX_RUNS, ValueType::U64),
                };
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::AccountMeta { sub, dst, arg: 0 },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::ReadBoundParam {
                offset,
                ty: read_ty,
            } => {
                let ty = read_result_type(*read_ty);
                let kind = read_kind_code(*read_ty);
                let dst = self.alloc_vreg(ty);
                match offset.as_ref() {
                    Offset::Static(off) => {
                        if *off < 0 || (*off as usize) + read_ty.width() > MAX_BOUND_PARAMS_BYTES {
                            return fail(format!(
                                "readBoundParam {} at offset {off} exceeds {MAX_BOUND_PARAMS_BYTES} bytes",
                                read_ty.name()
                            ));
                        }
                        self.push_ir(
                            2,
                            Some(dst),
                            Vec::new(),
                            None,
                            IrOp::ReadBoundParam {
                                sub_flags: kind,
                                dst,
                                dyn_off: None,
                                static_off: *off as u16,
                                dyn_len: None,
                                static_len: 0,
                            },
                        );
                    }
                    Offset::Dynamic(off_expr) => {
                        let off = self.compile_expression(off_expr, loop_kind, bindings)?;
                        require_type(off, ValueType::U64, "readBoundParam offset")?;
                        self.push_ir(
                            2,
                            Some(dst),
                            vec![VRegRef {
                                bank: BANK_W64,
                                vreg: off.vreg,
                            }],
                            None,
                            IrOp::ReadBoundParam {
                                sub_flags: kind | READ_FLAG_DYN_OFFSET,
                                dst,
                                dyn_off: Some(off.vreg),
                                static_off: 0,
                                dyn_len: None,
                                static_len: 0,
                            },
                        );
                    }
                }
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::ReadBoundParamBytes { offset, length } => {
                let mut sub_flags = READ_BYTES;
                let mut reads = Vec::new();
                let (dyn_off, static_off) = match offset.as_ref() {
                    Offset::Static(off) => {
                        if *off < 0 || (*off as usize) > MAX_BOUND_PARAMS_BYTES {
                            return fail(format!("readBoundParamBytes offset {off} out of range"));
                        }
                        (None, *off as u16)
                    }
                    Offset::Dynamic(off_expr) => {
                        let off = self.compile_expression(off_expr, loop_kind, bindings)?;
                        require_type(off, ValueType::U64, "readBoundParamBytes offset")?;
                        sub_flags |= READ_FLAG_DYN_OFFSET;
                        reads.push(VRegRef {
                            bank: BANK_W64,
                            vreg: off.vreg,
                        });
                        (Some(off.vreg), 0u16)
                    }
                };
                let (dyn_len, static_len, max_length) = match length.as_ref() {
                    Length::Static(len) => {
                        if *len < 1 || (*len as usize) > MAX_BOUND_PARAMS_BYTES {
                            return fail(format!(
                                "readBoundParamBytes length {len} must be 1..={MAX_BOUND_PARAMS_BYTES}"
                            ));
                        }
                        (None, *len as u16, *len as usize)
                    }
                    Length::Dynamic(len_expr) => {
                        let len = self.compile_expression(len_expr, loop_kind, bindings)?;
                        require_type(len, ValueType::U64, "readBoundParamBytes length")?;
                        sub_flags |= READ_FLAG_DYN_LEN;
                        reads.push(VRegRef {
                            bank: BANK_W64,
                            vreg: len.vreg,
                        });
                        (Some(len.vreg), 0u16, MAX_BOUND_PARAMS_BYTES)
                    }
                };
                if dyn_off.is_none()
                    && dyn_len.is_none()
                    && usize::from(static_off) + usize::from(static_len) > MAX_BOUND_PARAMS_BYTES
                {
                    return fail(format!(
                        "readBoundParamBytes [{static_off}..{}] exceeds {MAX_BOUND_PARAMS_BYTES} bytes",
                        usize::from(static_off) + usize::from(static_len)
                    ));
                }
                let dst = self.alloc_vreg(ValueType::Bytes);
                self.push_ir(
                    2,
                    Some(dst),
                    reads,
                    None,
                    IrOp::ReadBoundParam {
                        sub_flags,
                        dst,
                        dyn_off,
                        static_off,
                        dyn_len,
                        static_len,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_BYTES,
                    vreg: dst.vreg,
                    ty: ValueType::Bytes,
                    max_length,
                })
            }
            Node::ReadGrantState {
                offset,
                ty: read_ty,
            } => {
                if *offset < 0 || (*offset as usize) + read_ty.width() > MAX_GRANT_STATE_LEN {
                    return fail(format!(
                        "readGrantState {} at offset {offset} exceeds {MAX_GRANT_STATE_LEN} bytes",
                        read_ty.name()
                    ));
                }
                let ty = read_result_type(*read_ty);
                let kind = read_kind_code(*read_ty);
                let dst = self.alloc_vreg(ty);
                self.push_ir(
                    2,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::ReadGrantState {
                        kind,
                        dst,
                        offset: *offset as u16,
                    },
                );
                Ok(ExprResult {
                    bank: dst.bank,
                    vreg: dst.vreg,
                    ty,
                    max_length: 0,
                })
            }
            Node::DutchBounty {
                min,
                max,
                duration,
                ready_slot,
            } => {
                let min_res = self.compile_expression(min, loop_kind, bindings)?;
                let max_res = self.compile_expression(max, loop_kind, bindings)?;
                let dur_res = self.compile_expression(duration, loop_kind, bindings)?;
                require_type(min_res, ValueType::U64, "dutchBounty min")?;
                require_type(max_res, ValueType::U64, "dutchBounty max")?;
                require_type(dur_res, ValueType::U64, "dutchBounty duration")?;
                let mut reads = vec![
                    VRegRef {
                        bank: BANK_W64,
                        vreg: min_res.vreg,
                    },
                    VRegRef {
                        bank: BANK_W64,
                        vreg: max_res.vreg,
                    },
                    VRegRef {
                        bank: BANK_W64,
                        vreg: dur_res.vreg,
                    },
                ];
                let (flags, ready_w64) = match ready_slot {
                    Some(ready_expr) => {
                        let ready_res = self.compile_expression(ready_expr, loop_kind, bindings)?;
                        require_type(ready_res, ValueType::U64, "dutchBounty readySlot")?;
                        reads.push(VRegRef {
                            bank: BANK_W64,
                            vreg: ready_res.vreg,
                        });
                        (DUTCH_FLAG_EXPLICIT_READY_SLOT, Some(ready_res.vreg))
                    }
                    None => (0u8, None),
                };
                let dst = self.alloc_vreg(ValueType::U64);
                self.push_ir(
                    2,
                    Some(dst),
                    reads,
                    None,
                    IrOp::DutchBounty {
                        flags,
                        dst_w64: dst.vreg,
                        min_w64: min_res.vreg,
                        max_w64: max_res.vreg,
                        dur_w64: dur_res.vreg,
                        ready_w64,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::U64,
                    max_length: 0,
                })
            }
            Node::Binary { op, left, right } => {
                self.compile_binary(*op, left, right, loop_kind, bindings)
            }
            Node::Invalid(message) => fail(message.clone()),
        }
    }

    fn compile_binary(
        &mut self,
        op: BinaryOp,
        left_expr: &Expr,
        right_expr: &Expr,
        loop_kind: Option<LoopKind>,
        bindings: &HashMap<String, ExprResult>,
    ) -> Result<ExprResult, CompileError> {
        let left = self.compile_expression(left_expr, loop_kind, bindings)?;
        let imm_candidate = imm_rhs_literal(op, right_expr);
        let imm_unhoisted = imm_candidate.and_then(|(imm, lit)| {
            (!self.hoisted_constants.contains_key(&literal_key(lit))).then_some(imm)
        });

        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            let right = self.compile_expression(right_expr, loop_kind, bindings)?;
            require_type(left, ValueType::Bool, op.name())?;
            require_type(right, ValueType::Bool, op.name())?;
            let sub = if op == BinaryOp::And {
                ALU64_BOOL_AND
            } else {
                ALU64_BOOL_OR
            };
            let dst = self.alloc_vreg(ValueType::Bool);
            self.push_ir(
                1,
                Some(dst),
                vec![
                    VRegRef {
                        bank: BANK_W64,
                        vreg: left.vreg,
                    },
                    VRegRef {
                        bank: BANK_W64,
                        vreg: right.vreg,
                    },
                ],
                None,
                IrOp::R3Reg {
                    op: OP_ALU_64,
                    dst,
                    a: VRegRef {
                        bank: BANK_W64,
                        vreg: left.vreg,
                    },
                    b: Some(VRegRef {
                        bank: BANK_W64,
                        vreg: right.vreg,
                    }),
                    sub,
                },
            );
            return Ok(ExprResult {
                bank: BANK_W64,
                vreg: dst.vreg,
                ty: ValueType::Bool,
                max_length: 0,
            });
        }

        if matches!(op, BinaryOp::ShiftLeft | BinaryOp::ShiftRight) {
            if !is_unsigned(left.ty) {
                return fail(format!("{} requires a u64 or u128 value", op.name()));
            }
            let is_128 = left.ty == ValueType::U128;
            let op_code = if is_128 { OP_ALU_128 } else { OP_ALU_64 };
            let sub = match (is_128, op) {
                (true, BinaryOp::ShiftLeft) => ALU128_SHL_U128,
                (true, BinaryOp::ShiftRight) => ALU128_SHR_U128,
                (false, BinaryOp::ShiftLeft) => ALU64_SHL_U64,
                (false, BinaryOp::ShiftRight) => ALU64_SHR_U64,
                _ => unreachable!(),
            };
            let dst = self.alloc_vreg(left.ty);
            if let Some(imm) = imm_unhoisted.filter(|i| i.ty == ValueType::U64) {
                self.push_ir(
                    2,
                    Some(dst),
                    vec![VRegRef {
                        bank: left.bank,
                        vreg: left.vreg,
                    }],
                    None,
                    IrOp::R3Imm {
                        op: op_code,
                        dst,
                        a: VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        sub: sub | ALU_FLAG_IMM_RHS,
                        imm: imm.word,
                    },
                );
            } else {
                let right = self.compile_expression(right_expr, loop_kind, bindings)?;
                require_type(right, ValueType::U64, &format!("{} amount", op.name()))?;
                self.push_ir(
                    1,
                    Some(dst),
                    vec![
                        VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        VRegRef {
                            bank: BANK_W64,
                            vreg: right.vreg,
                        },
                    ],
                    None,
                    IrOp::R3Reg {
                        op: op_code,
                        dst,
                        a: VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        b: Some(VRegRef {
                            bank: BANK_W64,
                            vreg: right.vreg,
                        }),
                        sub,
                    },
                );
            }
            return Ok(ExprResult {
                bank: dst.bank,
                vreg: dst.vreg,
                ty: left.ty,
                max_length: 0,
            });
        }

        if matches!(op, BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor) {
            if !is_unsigned(left.ty) {
                return fail(format!(
                    "{} requires matching u64 or u128 operands",
                    op.name()
                ));
            }
            let is_128 = left.ty == ValueType::U128;
            let op_code = if is_128 { OP_ALU_128 } else { OP_ALU_64 };
            let sub = match (is_128, op) {
                (true, BinaryOp::BitAnd) => ALU128_BIT_AND_U128,
                (true, BinaryOp::BitOr) => ALU128_BIT_OR_U128,
                (true, BinaryOp::BitXor) => ALU128_BIT_XOR_U128,
                (false, BinaryOp::BitAnd) => ALU64_BIT_AND_U64,
                (false, BinaryOp::BitOr) => ALU64_BIT_OR_U64,
                (false, BinaryOp::BitXor) => ALU64_BIT_XOR_U64,
                _ => unreachable!(),
            };
            let dst = self.alloc_vreg(left.ty);
            if let Some(imm) = imm_unhoisted.filter(|i| i.ty == left.ty) {
                self.push_ir(
                    2,
                    Some(dst),
                    vec![VRegRef {
                        bank: left.bank,
                        vreg: left.vreg,
                    }],
                    None,
                    IrOp::R3Imm {
                        op: op_code,
                        dst,
                        a: VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        sub: sub | ALU_FLAG_IMM_RHS,
                        imm: imm.word,
                    },
                );
            } else {
                let right = self.compile_expression(right_expr, loop_kind, bindings)?;
                if left.ty != right.ty {
                    return fail(format!(
                        "{} requires matching u64 or u128 operands",
                        op.name()
                    ));
                }
                self.push_ir(
                    1,
                    Some(dst),
                    vec![
                        VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        VRegRef {
                            bank: right.bank,
                            vreg: right.vreg,
                        },
                    ],
                    None,
                    IrOp::R3Reg {
                        op: op_code,
                        dst,
                        a: VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        b: Some(VRegRef {
                            bank: right.bank,
                            vreg: right.vreg,
                        }),
                        sub,
                    },
                );
            }
            return Ok(ExprResult {
                bank: dst.bank,
                vreg: dst.vreg,
                ty: left.ty,
                max_length: 0,
            });
        }

        if let Some(base_index) = match op {
            BinaryOp::Add => Some(0u8),
            BinaryOp::Subtract => Some(1),
            BinaryOp::Multiply => Some(2),
            BinaryOp::Divide => Some(3),
            BinaryOp::Remainder => Some(4),
            BinaryOp::Min => Some(5),
            BinaryOp::Max => Some(6),
            _ => None,
        } {
            if !is_numeric(left.ty) {
                return fail(format!("{} requires matching numeric types", op.name()));
            }
            let is_128 = matches!(left.ty, ValueType::U128 | ValueType::I128);
            let is_signed = matches!(left.ty, ValueType::I64 | ValueType::I128);
            let op_code = if is_128 { OP_ALU_128 } else { OP_ALU_64 };
            let sub = (if is_signed { 12 } else { 0 }) + base_index;
            let dst = self.alloc_vreg(left.ty);
            if let Some(imm) = imm_unhoisted.filter(|i| i.ty == left.ty) {
                self.push_ir(
                    2,
                    Some(dst),
                    vec![VRegRef {
                        bank: left.bank,
                        vreg: left.vreg,
                    }],
                    None,
                    IrOp::R3Imm {
                        op: op_code,
                        dst,
                        a: VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        sub: sub | ALU_FLAG_IMM_RHS,
                        imm: imm.word,
                    },
                );
            } else {
                let right = self.compile_expression(right_expr, loop_kind, bindings)?;
                if left.ty != right.ty {
                    return fail(format!("{} requires matching numeric types", op.name()));
                }
                self.push_ir(
                    1,
                    Some(dst),
                    vec![
                        VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        VRegRef {
                            bank: right.bank,
                            vreg: right.vreg,
                        },
                    ],
                    None,
                    IrOp::R3Reg {
                        op: op_code,
                        dst,
                        a: VRegRef {
                            bank: left.bank,
                            vreg: left.vreg,
                        },
                        b: Some(VRegRef {
                            bank: right.bank,
                            vreg: right.vreg,
                        }),
                        sub,
                    },
                );
            }
            return Ok(ExprResult {
                bank: dst.bank,
                vreg: dst.vreg,
                ty: left.ty,
                max_length: 0,
            });
        }

        // Comparison ops: equal, notEqual, lessThan, lessThanOrEqual, greaterThan, greaterThanOrEqual.
        let cc = match op {
            BinaryOp::Equal => CMP_EQ,
            BinaryOp::NotEqual => CMP_NE,
            BinaryOp::LessThan => CMP_LT,
            BinaryOp::LessThanOrEqual => CMP_LTE,
            BinaryOp::GreaterThan => CMP_GT,
            BinaryOp::GreaterThanOrEqual => CMP_GTE,
            _ => unreachable!(),
        };
        let is_equality = matches!(op, BinaryOp::Equal | BinaryOp::NotEqual);

        if matches!(left.ty, ValueType::Pubkey | ValueType::Bytes) {
            let right = self.compile_expression(right_expr, loop_kind, bindings)?;
            if left.ty != right.ty {
                return fail(format!("{} requires matching types", op.name()));
            }
            if !is_equality {
                return fail(format!("{} requires numeric operands", op.name()));
            }
            let sub = (if left.ty == ValueType::Bytes {
                EQ_FIXED_FLAG_BYTES
            } else {
                0
            }) | (if op == BinaryOp::NotEqual {
                EQ_FIXED_FLAG_NE
            } else {
                0
            });
            let dst = self.alloc_vreg(ValueType::Bool);
            self.push_ir(
                1,
                Some(dst),
                vec![
                    VRegRef {
                        bank: left.bank,
                        vreg: left.vreg,
                    },
                    VRegRef {
                        bank: right.bank,
                        vreg: right.vreg,
                    },
                ],
                None,
                IrOp::R3Reg {
                    op: OP_EQ_FIXED,
                    dst,
                    a: VRegRef {
                        bank: left.bank,
                        vreg: left.vreg,
                    },
                    b: Some(VRegRef {
                        bank: right.bank,
                        vreg: right.vreg,
                    }),
                    sub,
                },
            );
            return Ok(ExprResult {
                bank: BANK_W64,
                vreg: dst.vreg,
                ty: ValueType::Bool,
                max_length: 0,
            });
        }

        if left.ty == ValueType::Bool {
            let right = self.compile_expression(right_expr, loop_kind, bindings)?;
            if right.ty != ValueType::Bool {
                return fail(format!("{} requires matching types", op.name()));
            }
            if !is_equality {
                return fail(format!("{} requires numeric operands", op.name()));
            }
            let sub = cc | CMP_FLAG_BOOL;
            let dst = self.alloc_vreg(ValueType::Bool);
            self.push_ir(
                1,
                Some(dst),
                vec![
                    VRegRef {
                        bank: BANK_W64,
                        vreg: left.vreg,
                    },
                    VRegRef {
                        bank: BANK_W64,
                        vreg: right.vreg,
                    },
                ],
                None,
                IrOp::R3Reg {
                    op: OP_CMP_64,
                    dst,
                    a: VRegRef {
                        bank: BANK_W64,
                        vreg: left.vreg,
                    },
                    b: Some(VRegRef {
                        bank: BANK_W64,
                        vreg: right.vreg,
                    }),
                    sub,
                },
            );
            return Ok(ExprResult {
                bank: BANK_W64,
                vreg: dst.vreg,
                ty: ValueType::Bool,
                max_length: 0,
            });
        }

        // Numeric comparisons.
        let is_128 = matches!(left.ty, ValueType::U128 | ValueType::I128);
        let is_signed = matches!(left.ty, ValueType::I64 | ValueType::I128);
        let op_code = if is_128 { OP_CMP_128 } else { OP_CMP_64 };
        let sub = cc | (if is_signed { CMP_FLAG_SIGNED } else { 0 });
        let dst = self.alloc_vreg(ValueType::Bool);
        if let Some(imm) = imm_unhoisted.filter(|i| i.ty == left.ty) {
            self.push_ir(
                2,
                Some(dst),
                vec![VRegRef {
                    bank: left.bank,
                    vreg: left.vreg,
                }],
                None,
                IrOp::R3Imm {
                    op: op_code,
                    dst,
                    a: VRegRef {
                        bank: left.bank,
                        vreg: left.vreg,
                    },
                    sub: sub | CMP_FLAG_IMM_RHS,
                    imm: imm.word,
                },
            );
        } else {
            let right = self.compile_expression(right_expr, loop_kind, bindings)?;
            if left.ty != right.ty {
                return fail(format!("{} requires matching types", op.name()));
            }
            self.push_ir(
                1,
                Some(dst),
                vec![
                    VRegRef {
                        bank: left.bank,
                        vreg: left.vreg,
                    },
                    VRegRef {
                        bank: right.bank,
                        vreg: right.vreg,
                    },
                ],
                None,
                IrOp::R3Reg {
                    op: op_code,
                    dst,
                    a: VRegRef {
                        bank: left.bank,
                        vreg: left.vreg,
                    },
                    b: Some(VRegRef {
                        bank: right.bank,
                        vreg: right.vreg,
                    }),
                    sub,
                },
            );
        }
        Ok(ExprResult {
            bank: BANK_W64,
            vreg: dst.vreg,
            ty: ValueType::Bool,
            max_length: 0,
        })
    }

    fn emit_literal(&mut self, value: &Literal) -> Result<ExprResult, CompileError> {
        match value {
            Literal::Bool(b) => {
                let dst = self.alloc_vreg(ValueType::Bool);
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::ConstB4 {
                        kind: CONST_BOOL,
                        dst,
                        arg: u8::from(*b),
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::Bool,
                    max_length: 0,
                })
            }
            Literal::U64(v) => {
                let dst = self.alloc_vreg(ValueType::U64);
                let pool_idx = self.add_const_u64(*v)?;
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::ConstB4 {
                        kind: CONST_U64,
                        dst,
                        arg: pool_idx,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::U64,
                    max_length: 0,
                })
            }
            Literal::I64(v) => {
                let dst = self.alloc_vreg(ValueType::I64);
                let pool_idx = self.add_const_u64(*v as u64)?;
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::ConstB4 {
                        kind: CONST_I64,
                        dst,
                        arg: pool_idx,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W64,
                    vreg: dst.vreg,
                    ty: ValueType::I64,
                    max_length: 0,
                })
            }
            Literal::Pubkey(pk) => {
                let dst = self.alloc_vreg(ValueType::Pubkey);
                let pk_idx = self.add_pubkey(*pk)?;
                self.push_ir(
                    1,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::ConstB4 {
                        kind: CONST_PUBKEY,
                        dst,
                        arg: pk_idx,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_PK,
                    vreg: dst.vreg,
                    ty: ValueType::Pubkey,
                    max_length: 0,
                })
            }
            Literal::U128(v) => {
                let dst = self.alloc_vreg(ValueType::U128);
                let offset = self.add_blob(&v.to_le_bytes())?;
                self.push_ir(
                    2,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::ConstBlob {
                        kind: CONST_U128,
                        dst,
                        offset,
                        len: 16,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W128,
                    vreg: dst.vreg,
                    ty: ValueType::U128,
                    max_length: 0,
                })
            }
            Literal::I128(v) => {
                let dst = self.alloc_vreg(ValueType::I128);
                let offset = self.add_blob(&v.to_le_bytes())?;
                self.push_ir(
                    2,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::ConstBlob {
                        kind: CONST_I128,
                        dst,
                        offset,
                        len: 16,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_W128,
                    vreg: dst.vreg,
                    ty: ValueType::I128,
                    max_length: 0,
                })
            }
            Literal::Bytes(bytes) => {
                let dst = self.alloc_vreg(ValueType::Bytes);
                let offset = self.add_blob(bytes)?;
                let len = bytes.len();
                self.push_ir(
                    2,
                    Some(dst),
                    Vec::new(),
                    None,
                    IrOp::ConstBlob {
                        kind: CONST_BYTES,
                        dst,
                        offset,
                        len: len as u16,
                    },
                );
                Ok(ExprResult {
                    bank: BANK_BYTES,
                    vreg: dst.vreg,
                    ty: ValueType::Bytes,
                    max_length: len,
                })
            }
        }
    }

    /// Two-zone per-bank linear-scan register allocator matching `clients/js/src/compiler.ts`.
    fn allocate_registers(&self) -> Result<Allocation, CompileError> {
        let mut counts = [0u8; 4];
        let mut carry_limits = [0u8; 4];
        let mut assigned: [Vec<u8>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];

        for bank in [BANK_W64, BANK_W128, BANK_PK, BANK_BYTES] {
            let vcount = self.next_vreg[bank as usize];
            if vcount == 0 {
                continue;
            }

            let mut first = vec![usize::MAX; vcount];
            let mut last = vec![-1isize; vcount];
            let touch = |vreg: usize, pc: usize, first: &mut [usize], last: &mut [isize]| {
                if pc < first[vreg] {
                    first[vreg] = pc;
                }
                if (pc as isize) > last[vreg] {
                    last[vreg] = pc as isize;
                }
            };

            for inst in &self.ir {
                for r in &inst.reads {
                    if r.bank == bank {
                        touch(r.vreg, inst.pc, &mut first, &mut last);
                    }
                }
                if let Some((start, len)) = inst.seg_range {
                    for seg in &self.segments[start..start + len] {
                        if seg.bank == Some(bank) {
                            touch(seg.vreg, inst.pc, &mut first, &mut last);
                        }
                    }
                }
                if let Some(w) = inst.write {
                    if w.bank == bank {
                        touch(w.vreg, inst.pc, &mut first, &mut last);
                    }
                }
            }

            for span in &self.if_assign_spans {
                for r in &span.assigned {
                    if r.bank == bank {
                        touch(r.vreg, span.endif_pc, &mut first, &mut last);
                    }
                }
            }

            let mut is_zone0 = vec![false; vcount];
            for lp in &self.loop_spans {
                for r in &lp.carried {
                    if r.bank == bank {
                        is_zone0[r.vreg] = true;
                        touch(r.vreg, lp.start_pc, &mut first, &mut last);
                        touch(r.vreg, lp.end_pc, &mut first, &mut last);
                    }
                }
                for v in 0..vcount {
                    if first[v] < lp.start_pc && last[v] >= lp.body_start_pc as isize {
                        is_zone0[v] = true;
                        if last[v] < lp.end_pc as isize {
                            last[v] = lp.end_pc as isize;
                        }
                    }
                }
            }

            // Re-scan loops in case extending one loop's range caused a vreg to cross a later loop.
            for lp in &self.loop_spans {
                for v in 0..vcount {
                    if first[v] < lp.start_pc && last[v] >= lp.body_start_pc as isize {
                        is_zone0[v] = true;
                        if last[v] < lp.end_pc as isize {
                            last[v] = lp.end_pc as isize;
                        }
                    }
                }
            }

            let mut map = vec![NO_INDEX; vcount];
            let linear_scan = |vregs: &mut Vec<usize>, offset: usize, map: &mut [u8]| -> usize {
                vregs.sort_by(|&x, &y| first[x].cmp(&first[y]).then_with(|| x.cmp(&y)));
                let mut busy_until: Vec<isize> = Vec::new();
                for &v in vregs.iter() {
                    let slot = match busy_until.iter().position(|&end| end < first[v] as isize) {
                        Some(s) => {
                            busy_until[s] = last[v];
                            s
                        }
                        None => {
                            let s = busy_until.len();
                            busy_until.push(last[v]);
                            s
                        }
                    };
                    map[v] = (offset + slot) as u8;
                }
                busy_until.len()
            };

            let mut zone0_vregs = Vec::new();
            let mut zone1_vregs = Vec::new();
            for v in 0..vcount {
                if last[v] < 0 {
                    continue;
                }
                if is_zone0[v] {
                    zone0_vregs.push(v);
                } else {
                    zone1_vregs.push(v);
                }
            }

            let zone0_count = linear_scan(&mut zone0_vregs, 0, &mut map);
            let zone1_count = linear_scan(&mut zone1_vregs, zone0_count, &mut map);
            let total = zone0_count + zone1_count;
            let limit = bank_limit(bank);
            if total > limit {
                let busiest = self.busiest_source_entry(&first, &last);
                let label_suffix = match &busiest.label {
                    Some(l) => format!(" ({l})"),
                    None => String::new(),
                };
                return fail(format!(
                    "Template uses more than {limit} {} registers: {total} values are live at once at {}{label_suffix}",
                    bank_name(bank),
                    busiest.path
                ));
            }
            carry_limits[bank as usize] = if self.loop_spans.is_empty() {
                0
            } else {
                zone0_count as u8
            };
            counts[bank as usize] = total as u8;
            assigned[bank as usize] = map;
        }

        Ok(Allocation {
            counts,
            carry_limits,
            assigned,
        })
    }

    fn busiest_source_entry(&self, first: &[usize], last: &[isize]) -> SourceMapEntry {
        let mut best = self.source_map.first().cloned().unwrap_or(SourceMapEntry {
            pc: 0,
            path: "template".into(),
            label: None,
        });
        let mut best_count = -1isize;
        for entry in &self.source_map {
            let mut live = 0isize;
            for v in 0..first.len() {
                if first[v] <= entry.pc && (entry.pc as isize) <= last[v] {
                    live += 1;
                }
            }
            if live > best_count
                || (live == best_count
                    && !best.path.starts_with("steps")
                    && entry.path.starts_with("steps"))
            {
                best_count = live;
                best = entry.clone();
            }
        }
        best
    }

    fn group_index(&self, group: &str) -> Result<u8, CompileError> {
        self.account_group_indices
            .get(group)
            .map(|&i| i as u8)
            .ok_or_else(|| CompileError::new(format!("Unknown account group: {group}")))
    }

    fn encode_sysvar(&self, reference: &AccountRef) -> Result<u8, CompileError> {
        let valid = match reference {
            AccountRef::Fixed(_) => self
                .constraint_for(reference, None)
                .ok()
                .and_then(|c| c.address)
                .is_some_and(|addr| addr == INSTRUCTIONS_SYSVAR_ID),
            AccountRef::Iteration(_) => false,
        };
        if !valid {
            return fail(format!(
                "Account {} must be a fixed account pinned to the Instructions sysvar (INSTRUCTIONS_SYSVAR_ID)",
                reference.name()
            ));
        }
        self.encode_account_ref(reference, None)
    }

    fn raise_data_floor(&mut self, reference: &AccountRef, end: u32) {
        let key = match reference {
            AccountRef::Fixed(name) => fixed_key(name),
            AccountRef::Iteration(name) => row_key(name),
        };
        let slot = self.required_data_length.entry(key).or_insert(0);
        if end > *slot {
            *slot = end;
        }
    }

    fn encode_account_ref(
        &self,
        reference: &AccountRef,
        loop_kind: Option<LoopKind>,
    ) -> Result<u8, CompileError> {
        match reference {
            AccountRef::Fixed(name) => self
                .fixed_indices
                .get(name)
                .map(|&i| i as u8)
                .ok_or_else(|| CompileError::new(format!("Unknown fixed account: {name}"))),
            AccountRef::Iteration(name) => {
                if loop_kind != Some(LoopKind::Rows) {
                    return fail("Iteration accounts are only valid inside forEach");
                }
                self.batch_indices
                    .get(name)
                    .map(|&i| ITERATION_ACCOUNT_BIT | (i as u8))
                    .ok_or_else(|| CompileError::new(format!("Unknown batch account: {name}")))
            }
        }
    }

    fn constraint_for(
        &self,
        reference: &AccountRef,
        loop_kind: Option<LoopKind>,
    ) -> Result<&Account, CompileError> {
        match reference {
            AccountRef::Fixed(name) => self
                .fixed_indices
                .get(name)
                .map(|&i| &self.template.accounts[i].1)
                .ok_or_else(|| CompileError::new(format!("Unknown fixed account: {name}"))),
            AccountRef::Iteration(name) => {
                if loop_kind != Some(LoopKind::Rows) {
                    return fail("Iteration accounts are only valid inside forEach");
                }
                self.batch_indices
                    .get(name)
                    .map(|&i| &self.template.batch.as_ref().unwrap().row[i].1)
                    .ok_or_else(|| CompileError::new(format!("Unknown batch account: {name}")))
            }
        }
    }

    fn add_const_u64(&mut self, value: u64) -> Result<u8, CompileError> {
        if let Some(&idx) = self.const_u64_indices.get(&value) {
            return Ok(idx);
        }
        let idx = self.consts_u64.len();
        if idx >= MAX_CONSTS_U64 {
            return fail(format!(
                "Template uses more than {MAX_CONSTS_U64} u64 constants"
            ));
        }
        self.consts_u64.push(value);
        self.const_u64_indices.insert(value, idx as u8);
        Ok(idx as u8)
    }

    fn add_pubkey(&mut self, value: [u8; 32]) -> Result<u8, CompileError> {
        if let Some(&idx) = self.pubkey_indices.get(&value) {
            return Ok(idx);
        }
        let idx = self.pubkeys.len();
        if idx >= MAX_PUBKEYS {
            return fail(format!(
                "Template contains more than {MAX_PUBKEYS} pubkey constants"
            ));
        }
        self.pubkeys.push(value);
        self.pubkey_indices.insert(value, idx as u8);
        Ok(idx as u8)
    }

    fn add_blob(&mut self, value: &[u8]) -> Result<u16, CompileError> {
        let offset = self.blob.len();
        self.blob.extend_from_slice(value);
        if self.blob.len() > usize::from(u16::MAX) {
            return fail("Template blob exceeds 65535 bytes");
        }
        Ok(offset as u16)
    }
}

fn compile_input(ty: Type) -> [u8; 4] {
    let max_len = match ty {
        Type::Bytes(len) => len,
        _ => 0,
    };
    let [lo, hi] = max_len.to_le_bytes();
    [input_type_code(ty), 0, lo, hi]
}

fn seed_segment(value: ExprResult) -> IrSegment {
    let kind = match value.ty {
        ValueType::Bool => DATA_REG_BOOL,
        ValueType::U64 => DATA_REG_U64,
        ValueType::I64 => DATA_REG_I64,
        ValueType::U128 => DATA_REG_U128,
        ValueType::I128 => DATA_REG_I128,
        ValueType::Pubkey => DATA_REG_PUBKEY,
        ValueType::Bytes => DATA_REG_BYTES,
    };
    IrSegment {
        kind,
        bank: Some(value.bank),
        vreg: value.vreg,
        offset: 0,
        len: 0,
    }
}

fn require_type(value: ExprResult, expected: ValueType, context: &str) -> Result<(), CompileError> {
    if value.ty != expected {
        return fail(format!(
            "{context} requires {}; received {}",
            expected.name(),
            value.ty.name()
        ));
    }
    Ok(())
}

fn require_pinned_program(
    reference: &AccountRef,
    constraint: &Account,
    role: &str,
) -> Result<(), CompileError> {
    if !constraint.executable {
        return fail(format!("{role} account must require executable=true"));
    }
    if constraint.address.is_none() && !constraint.unsafe_unpinned {
        return fail(format!(
            "{role} account {} must pin an address; set unsafe_unpinned() to accept any program",
            reference.name()
        ));
    }
    Ok(())
}

fn require_pinned_for_read(reference: &AccountRef, constraint: &Account) -> Result<(), CompileError> {
    let has_owner =
        constraint.owner.is_some() || constraint.owners.as_ref().is_some_and(|o| !o.is_empty());
    if !has_owner && constraint.address.is_none() && !constraint.unsafe_unpinned {
        return fail(format!(
            "Account {} is read as data but pins neither owner nor address; set unsafe_unpinned() to read untrusted data",
            reference.name()
        ));
    }
    Ok(())
}

fn fixed_key(name: &str) -> String {
    format!("account:{name}")
}

fn row_key(name: &str) -> String {
    format!("row:{name}")
}
