//! Inspection and deterministic disassembly of compiled `BVM2` bytecode payloads.
//!
//! Mirrors `clients/js/src/disassemble.ts` (`inspectTemplate`, `disassembleTemplate`) and wraps
//! [`ballista_common::template::disassemble`] and [`ballista_common::template::format_manifest`].

use ballista_common::{
    kernel::instruction_word_len,
    template::{
        disassemble, encode_base58, CapabilityManifest, ProgramView, TemplateError,
        ITERATION_ACCOUNT_BIT, NO_INDEX, PROGRAM_FLAG_EMIT_EVENT, TEMPLATE_FLAG_IMMUTABLE,
    },
};
use solana_program::pubkey::Pubkey;

/// Per-bank register counts or loop carry limits across the four `BVM2` typed banks.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BankStats {
    pub w64: usize,
    pub w128: usize,
    pub pk: usize,
    pub bytes: usize,
}

/// Decoded header metrics, `CapabilityManifest`, pinned callees, and static worst-case VM CU
/// for a compiled `BVM2` payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemplateInspection {
    pub payload_bytes: usize,
    pub fixed_accounts: usize,
    pub batch_stride: usize,
    pub batch_max_iterations: usize,
    pub batch_min_iterations: usize,
    pub inputs: usize,
    pub row_inputs: usize,
    pub account_groups: usize,
    /// Total declared registers across all four typed banks.
    pub registers: usize,
    pub banks: BankStats,
    pub carry_limits: BankStats,
    pub consts_u64: usize,
    pub code_words: usize,
    pub instructions: usize,
    pub cpis: usize,
    pub pubkeys: usize,
    pub blob_bytes: usize,
    pub max_expanded_cpis: usize,
    pub max_cpi_accounts: usize,
    pub max_cpi_data_length: usize,
    pub max_signer_slots: usize,
    pub max_writable_slots: usize,
    pub pinned_callee_count: usize,
    pub pinned_callees: Vec<String>,
    pub callee_set_hash: String,
    pub cap_flags: u32,
    pub worst_case_vm_cu: u32,
    pub emit_event: bool,
    pub manifest: CapabilityManifest,
}

/// Inspects a compiled `BVM2` payload under the default Ballista program address (`immutable = false`).
pub fn inspect_template(bytes: &[u8]) -> Result<TemplateInspection, TemplateError> {
    inspect_template_with_options(bytes, &crate::ID, false)
}

/// Inspects a compiled `BVM2` payload under a specific `program_id` and `immutable` flag,
/// computing its exact [`CapabilityManifest`], sorted unique pinned callees, and static WC-CU.
pub fn inspect_template_with_options(
    bytes: &[u8],
    program_id: &Pubkey,
    immutable: bool,
) -> Result<TemplateInspection, TemplateError> {
    let program = ProgramView::parse(bytes)?;
    let template_flags = if immutable { TEMPLATE_FLAG_IMMUTABLE } else { 0 };
    let hasher = |slices: &[&[u8]]| solana_sha256_hasher::hashv(slices).to_bytes();
    let manifest = program.verify(&program_id.to_bytes(), template_flags, Some(&hasher))?;
    Ok(inspection_from_view(bytes.len(), &program, manifest))
}

pub(crate) fn inspection_from_view(
    payload_bytes: usize,
    program: &ProgramView<'_>,
    manifest: CapabilityManifest,
) -> TemplateInspection {
    let h = program.header;
    let mut instructions = 0usize;
    let mut pc = 0usize;
    while pc < program.code.len() {
        let w0 = u32::from_le_bytes(program.code[pc]);
        let step = instruction_word_len(w0)
            .filter(|&len| pc + len <= program.code.len())
            .unwrap_or(1);
        instructions += 1;
        pc += step;
    }

    let mut pinned_raw: Vec<[u8; 32]> = Vec::new();
    if manifest.pinned_callee_count > 0 {
        for cpi in program.cpis {
            let idx = if (cpi.program_account & ITERATION_ACCOUNT_BIT) != 0 {
                h.fixed_account_count() + usize::from(cpi.program_account & !ITERATION_ACCOUNT_BIT)
            } else {
                usize::from(cpi.program_account)
            };
            if let Some(acct) = program.accounts.get(idx) {
                if acct.address_index != NO_INDEX {
                    if let Some(pk) = program.pubkeys.get(usize::from(acct.address_index)) {
                        if !pinned_raw.contains(&pk.bytes) {
                            pinned_raw.push(pk.bytes);
                        }
                    }
                }
            }
        }
        pinned_raw.sort_unstable();
    }
    let pinned_callees = pinned_raw.iter().map(encode_base58).collect();
    let callee_set_hash = hex_lower(&manifest.callee_set_hash);

    let banks = BankStats {
        w64: h.regs_w64(),
        w128: h.regs_w128(),
        pk: h.regs_pk(),
        bytes: h.regs_bytes(),
    };
    let carry_limits = BankStats {
        w64: h.carry_limit_w64(),
        w128: h.carry_limit_w128(),
        pk: h.carry_limit_pk(),
        bytes: h.carry_limit_bytes(),
    };

    TemplateInspection {
        payload_bytes,
        fixed_accounts: h.fixed_account_count(),
        batch_stride: h.batch_stride(),
        batch_max_iterations: h.batch_max_iterations(),
        batch_min_iterations: h.batch_min_iterations(),
        inputs: h.fixed_input_count(),
        row_inputs: h.row_input_count(),
        account_groups: h.account_group_count(),
        registers: banks.w64 + banks.w128 + banks.pk + banks.bytes,
        banks,
        carry_limits,
        consts_u64: h.const_u64_count(),
        code_words: h.code_word_count(),
        instructions,
        cpis: h.cpi_count(),
        pubkeys: h.pubkey_count(),
        blob_bytes: h.blob_len(),
        max_expanded_cpis: usize::from(manifest.max_expanded_cpis),
        max_cpi_accounts: usize::from(manifest.max_cpi_accounts),
        max_cpi_data_length: usize::from(manifest.max_cpi_data_len()),
        max_signer_slots: usize::from(manifest.max_signer_slots),
        max_writable_slots: usize::from(manifest.max_writable_slots),
        pinned_callee_count: usize::from(manifest.pinned_callee_count),
        pinned_callees,
        callee_set_hash,
        cap_flags: manifest.cap_flags(),
        worst_case_vm_cu: manifest.worst_case_vm_cu(),
        emit_event: (h.flags() & PROGRAM_FLAG_EMIT_EVENT) != 0,
        manifest,
    }
}

/// Disassembles a raw `BVM2` bytecode payload into deterministic human-readable text matching
/// `clients/js/src/disassemble.ts` byte-for-byte.
pub fn disassemble_template(
    bytes: &[u8],
    manifest: Option<&CapabilityManifest>,
) -> Result<String, TemplateError> {
    let view = ProgramView::parse(bytes)?;
    Ok(disassemble(&view, manifest))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use core::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}
