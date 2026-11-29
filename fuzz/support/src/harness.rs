//! Shared assertions for all four `BVM2` fuzz targets and the stable replay tests.

use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
};

use ballista_common::{
    instruction::BallistaInstruction,
    template::{
        decode_ballista_error, disassemble, encode_error, CapabilityManifest, FeeConfigAccount,
        GrantAccount, PostConditionTrailer, ProgramView, TemplateAccount, TemplateAccountHeader,
        TemplateError, BALLISTA_PROGRAM_ADDRESS, CAP_IMMUTABLE, CAP_VAULT_ELIGIBLE,
        CAP_VAULT_ELIGIBLE_REQUIREMENTS, MAX_TEMPLATE_PAYLOAD_LEN, TEMPLATE_FLAG_IMMUTABLE,
        VERIFIER_ERROR_BASE, VERIFIER_ERROR_NAMES,
    },
};

use crate::{ceiling, checker, model::Program, negative};

/// Rules whose violation is a known, reported finding not fixed yet. Empty for `BVM2`.
pub const KNOWN_FINDINGS: &[&str] = &[];

fn strict(rule: &str) -> bool {
    static STRICT: OnceLock<Option<String>> = OnceLock::new();
    match STRICT
        .get_or_init(|| std::env::var("BALLISTA_FUZZ_STRICT").ok())
        .as_deref()
    {
        None | Some("0") | Some("") => false,
        Some("1") => true,
        Some(rules) => rules.split(',').any(|named| named.trim() == rule),
    }
}

/// Whether a violation of `rule` stops the fuzzer.
pub fn is_fatal(rule: &str) -> bool {
    strict(rule) || !KNOWN_FINDINGS.contains(&rule)
}

/// Prints a known finding the first time this process sees its rule.
pub fn note_known(violation: &checker::Violation) {
    static SEEN: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if seen.get_or_insert_with(HashSet::new).insert(violation.rule) {
        eprintln!("known finding, not fatal: {violation}");
    }
}

/// Every section slice of two `ProgramView`s points to the exact same bytes.
pub fn same_sections(left: &ProgramView<'_>, right: &ProgramView<'_>) -> bool {
    core::ptr::eq(left.header, right.header)
        && core::ptr::eq(left.accounts, right.accounts)
        && core::ptr::eq(left.inputs, right.inputs)
        && core::ptr::eq(left.consts_u64, right.consts_u64)
        && core::ptr::eq(left.code, right.code)
        && core::ptr::eq(left.cpis, right.cpis)
        && core::ptr::eq(left.cpi_accounts, right.cpi_accounts)
        && core::ptr::eq(left.data_segments, right.data_segments)
        && core::ptr::eq(left.pubkeys, right.pubkeys)
        && core::ptr::eq(left.blob, right.blob)
}

/// `parse` target: tries raw bytes as a `BVM2` payload, a v3 template account, instruction data,
/// and a Lighthouse v2 post-condition trailer. Nothing may panic, `parse_finalized` agrees with
/// `parse`, and the independent `model::Program` decodes and re-encodes every accepted payload
/// byte for byte.
pub fn parse(data: &[u8]) {
    let parsed = ProgramView::parse(data);
    let fast = ProgramView::parse_finalized(data);
    match (&parsed, &fast) {
        (Ok(view), Some(fast)) => {
            assert!(
                same_sections(view, fast),
                "parse_finalized splits the payload as parse does"
            );
        }
        (Ok(_), None) => panic!("parse_finalized refuses a payload parse accepts"),
        (Err(error), Some(_)) => assert!(
            matches!(
                error,
                TemplateError::PayloadTooLarge(_)
                    | TemplateError::InvalidReservedBytes
                    | TemplateError::SectionLengthMismatch
            ),
            "parse_finalized accepts a payload parse refuses for its structure: {error:?}"
        ),
        (Err(_), None) => {}
    }

    let model = Program::decode(data);
    match (&parsed, &model) {
        (Ok(view), Ok(model)) => {
            assert_eq!(view.accounts.len(), model.accounts.len());
            assert_eq!(view.inputs.len(), model.inputs.len());
            assert_eq!(view.consts_u64.len(), model.consts_u64.len());
            assert_eq!(view.code.len(), model.code.len());
            assert_eq!(view.cpis.len(), model.cpis.len());
            assert_eq!(view.cpi_accounts.len(), model.cpi_accounts.len());
            assert_eq!(view.data_segments.len(), model.segments.len());
            assert_eq!(view.pubkeys.len(), model.pubkeys.len());
            assert_eq!(view.blob, model.blob.as_slice());
            assert_eq!(
                model.encode(),
                data,
                "the model re-encodes a payload byte for byte"
            );
        }
        (Ok(_), Err(error)) => {
            panic!("the model cannot split a payload parse accepts: {error:?}")
        }
        (Err(error), Ok(model)) => {
            let header = &model.header;
            let refusable = data.len() > MAX_TEMPLATE_PAYLOAD_LEN
                || header.magic != crate::model::MAGIC
                || header.version != crate::model::VERSION
                || header.flags & !checker::FLAG_EMIT_EVENT != 0;
            assert!(refusable, "parse refuses a well-shaped payload with {error:?}");
        }
        (Err(_), Err(_)) => {}
    }

    // Same bytes as a v3 template account.
    if let Ok(account) = TemplateAccount::parse(data) {
        if let Ok(program) = account.finalized_program() {
            let fast = TemplateAccount::finalized_program_unchecked(data)
                .expect("fast path reads every finalized account the full parse reads");
            assert!(same_sections(&program, &fast));
        }
    }
    let _ = TemplateAccount::finalized_program_unchecked(data);

    // Same bytes as a v1 grant account or v1 fee config account.
    let _ = GrantAccount::parse(data);
    let _ = FeeConfigAccount::parse(data);

    // Same bytes as Ballista instruction data (`0..=15`).
    let _ = BallistaInstruction::parse(data);

    // Same bytes as a Lighthouse v2 post-condition trailer.
    if let Ok(trailer) = PostConditionTrailer::parse(data) {
        assert_eq!(trailer.iter().count(), trailer.count());
    }
    let _ = PostConditionTrailer::parse_for_accounts(data, 64);
}

/// Verifies `data` under explicit `template_flags` (`0` or `TEMPLATE_FLAG_IMMUTABLE`), checking
/// determinism, staged v3 upload/finalize parity, `CapabilityManifest` bounds, `CAP_VAULT_ELIGIBLE`
/// transitions, disassembly, and exact verifier error code decoding.
pub fn verify_with_flags(data: &[u8], template_flags: u8) -> Option<CapabilityManifest> {
    let direct = ProgramView::parse(data)
        .and_then(|program| program.verify(&BALLISTA_PROGRAM_ADDRESS, template_flags, None));
    assert_eq!(
        ProgramView::parse(data)
            .and_then(|program| program.verify(&BALLISTA_PROGRAM_ADDRESS, template_flags, None)),
        direct,
        "verification is deterministic"
    );

    if (1..=MAX_TEMPLATE_PAYLOAD_LEN).contains(&data.len()) {
        let mut header = TemplateAccountHeader::new_uploading(
            [7; 32],
            1,
            254,
            template_flags,
            data.len(),
            [9; 32],
        )
        .expect("a payload within the limit gets an account header");
        header.set_written_len(data.len()).expect("every byte written");
        let mut account = header.as_bytes().to_vec();
        account.extend_from_slice(data);
        let staged = {
            let stored = TemplateAccount::parse(&account).expect("an uploaded account parses");
            assert!(!stored.header().is_finalized());
            assert_eq!(stored.header().written_len(), stored.header().payload_len());
            assert!(TemplateAccount::finalized_program_unchecked(&account).is_none());
            ProgramView::parse(stored.payload()).and_then(|program| {
                program.verify(&BALLISTA_PROGRAM_ADDRESS, template_flags, None)
            })
        };
        assert_eq!(staged, direct, "create and finalize reach the same verdict");

        if let Ok(manifest) = direct {
            header.finalize(manifest).expect("finalize");
            let header_len = header.as_bytes().len();
            account[..header_len].copy_from_slice(header.as_bytes());
            let (fast_hdr, fast) = TemplateAccount::finalized_unchecked(&account)
                .expect("a run reads every template finalization accepted");
            assert_eq!(fast_hdr.manifest(), &manifest);
            let full = ProgramView::parse(data).expect("verified, so parsed");
            assert_eq!(fast.header, full.header);
            assert_eq!(fast.code, full.code);
            assert_eq!(fast.blob, full.blob);
        }
    }

    match direct {
        Ok(manifest) => {
            let view = ProgramView::parse(data).expect("verified, so parsed");
            assert_eq!(manifest.reserved, 0);
            assert!(manifest.worst_case_vm_cu() <= checker::limit::WORST_CASE_VM_CU);
            assert!(manifest.max_expanded_cpis as usize <= checker::limit::EXPANDED_CPIS);
            assert!(manifest.max_cpi_accounts as usize <= checker::limit::CPI_ACCOUNTS);
            assert!(manifest.max_cpi_data_len() as usize <= checker::limit::CPI_DATA);

            if template_flags == 0 {
                assert_eq!(manifest.cap_flags() & (CAP_IMMUTABLE | CAP_VAULT_ELIGIBLE), 0);

                // Verifying with `TEMPLATE_FLAG_IMMUTABLE` flips `CAP_IMMUTABLE` (and
                // `CAP_VAULT_ELIGIBLE` iff all 6 requirements are now satisfied).
                let imm = view
                    .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
                    .expect("immutable verification agrees");
                let mut expected_imm = manifest.cap_flags() | CAP_IMMUTABLE;
                if (expected_imm & CAP_VAULT_ELIGIBLE_REQUIREMENTS)
                    == CAP_VAULT_ELIGIBLE_REQUIREMENTS
                {
                    expected_imm |= CAP_VAULT_ELIGIBLE;
                }
                assert_eq!(imm.cap_flags(), expected_imm);
                assert_eq!(imm.worst_case_vm_cu(), manifest.worst_case_vm_cu());
                assert_eq!(imm.max_expanded_cpis, manifest.max_expanded_cpis);
                assert_eq!(imm.callee_set_hash, manifest.callee_set_hash);
            } else if template_flags & TEMPLATE_FLAG_IMMUTABLE != 0 {
                assert_ne!(manifest.cap_flags() & CAP_IMMUTABLE, 0);
                let eligible = (manifest.cap_flags() & CAP_VAULT_ELIGIBLE_REQUIREMENTS)
                    == CAP_VAULT_ELIGIBLE_REQUIREMENTS;
                assert_eq!((manifest.cap_flags() & CAP_VAULT_ELIGIBLE) != 0, eligible);
            }

            // Disassembler must never panic on any verified program.
            let text = disassemble(&view, Some(&manifest));
            assert!(text.starts_with("; BVM2 v2 "));
            Some(manifest)
        }
        Err(error) => {
            let (kind, context) = error.code();
            assert!(
                (VERIFIER_ERROR_BASE..VERIFIER_ERROR_BASE + VERIFIER_ERROR_NAMES.len() as u32)
                    .contains(&kind),
                "{error:?} maps to {kind}"
            );
            let decoded =
                decode_ballista_error(encode_error(kind, context)).expect("a verifier code decodes");
            assert_eq!(decoded.context, context);
            let debug = format!("{error:?}");
            let bare = debug.split('(').next().unwrap_or_default();
            assert_eq!(bare, decoded.name, "{error:?} decodes as {}", decoded.name);
            None
        }
    }
}

/// `verify` target: verifies `data` with `template_flags = 0`, and if rejected by the Strict
/// Vault Gate (`VaultPolicyNotEligible`), also checks `TEMPLATE_FLAG_IMMUTABLE` so Phase 2
/// policy-vault templates are fully exercised.
pub fn verify(data: &[u8]) -> Option<CapabilityManifest> {
    if let Some(manifest) = verify_with_flags(data, 0) {
        return Some(manifest);
    }
    if matches!(
        ProgramView::parse(data).and_then(|p| p.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None)),
        Err(TemplateError::VaultPolicyNotEligible(_))
    ) {
        return verify_with_flags(data, TEMPLATE_FLAG_IMMUTABLE);
    }
    None
}

fn count_ceiling(found: &ceiling::Ceiling) {
    static PROGRAMS: AtomicU64 = AtomicU64::new(0);
    static SITES: AtomicU64 = AtomicU64::new(0);
    static RECORDS: AtomicU64 = AtomicU64::new(0);
    static AT_BOUND: AtomicU64 = AtomicU64::new(0);
    let programs = PROGRAMS.fetch_add(1, Ordering::Relaxed) + 1;
    let sites =
        SITES.fetch_add(found.invoke_sites as u64, Ordering::Relaxed) + found.invoke_sites as u64;
    let records =
        RECORDS.fetch_add(found.records as u64, Ordering::Relaxed) + found.records as u64;
    let at_bound = AT_BOUND.fetch_add(u64::from(found.worst_case_cpis == 64), Ordering::Relaxed)
        + u64::from(found.worst_case_cpis == 64);
    if programs.is_power_of_two() && programs >= 1 << 10 {
        eprintln!(
            "ceiling pass: {programs} accepted programs, {sites} invoke sites, {records} account records, \
             {at_bound} at exactly 64 worst-case CPIs"
        );
    }
}

/// Breaks one rule in `data`, a verified `BVM2` payload, and requires `verify` to reject it with
/// that rule's exact error.
pub fn negative(data: &[u8], choice: usize) {
    let Ok(program) = Program::decode(data) else {
        return;
    };
    let breaks = negative::breaks(&program);
    if let Some(broken) = breaks.get(choice % breaks.len().max(1)) {
        negative::require_rejected(broken);
    }
}

/// Differential check under explicit `template_flags`: whatever `verify` accepts must pass the
/// CPI ceiling pass and the independent reference checker, matching `CapabilityManifest` bit for
/// bit.
pub fn differential_with_flags(data: &[u8], template_flags: u8) -> Option<checker::Violation> {
    let manifest = verify_with_flags(data, template_flags)?;
    let model = Program::decode(data).expect("a verified payload fits the model");
    match ceiling::check(&model) {
        Ok(found) => {
            assert_eq!(
                found.worst_case_cpis, manifest.max_expanded_cpis as usize,
                "the verifier and the ceiling pass count different worst-case CPIs"
            );
            count_ceiling(&found);
        }
        Err(violation) => {
            panic!("verify accepted a program whose CPIs break the ceiling: {violation}")
        }
    }
    match checker::check(&model, data.len(), &BALLISTA_PROGRAM_ADDRESS, template_flags) {
        Ok(report) => {
            assert_eq!(
                report.worst_case_cpis, manifest.max_expanded_cpis as usize,
                "verifier vs checker worst-case CPIs mismatch"
            );
            assert_eq!(
                report.max_cpi_data_len,
                manifest.max_cpi_data_len() as usize,
                "verifier vs checker max CPI data mismatch"
            );
            assert_eq!(
                report.worst_case_vm_cu,
                manifest.worst_case_vm_cu(),
                "verifier vs checker WC-CU mismatch"
            );
            let m = &report.manifest;
            assert_eq!(
                m.cap_flags,
                manifest.cap_flags(),
                "verifier vs checker cap_flags mismatch"
            );
            assert_eq!(
                m.max_cpi_accounts, manifest.max_cpi_accounts,
                "verifier vs checker max_cpi_accounts mismatch"
            );
            assert_eq!(
                m.max_signer_slots, manifest.max_signer_slots,
                "verifier vs checker max_signer_slots mismatch"
            );
            assert_eq!(
                m.max_writable_slots, manifest.max_writable_slots,
                "verifier vs checker max_writable_slots mismatch"
            );
            assert_eq!(
                m.pinned_callee_count, manifest.pinned_callee_count,
                "verifier vs checker pinned_callee_count mismatch"
            );
            assert_eq!(
                m.callee_set_hash, manifest.callee_set_hash,
                "verifier vs checker callee_set_hash mismatch"
            );
            let mut known = None;
            for note in report.notes {
                if is_fatal(note.rule) {
                    panic!("verify accepted a program that breaks an encoding rule: {note}");
                }
                known.get_or_insert(note);
            }
            known
        }
        Err(violation) => {
            if is_fatal(violation.rule) {
                panic!("verify accepted a program the reference checker rejects: {violation}");
            }
            Some(violation)
        }
    }
}

/// `differential` target: whatever `verify` accepts (under `flags = 0`, or under
/// `TEMPLATE_FLAG_IMMUTABLE` for Phase 2 vault-feature templates) must pass the CPI ceiling pass
/// (always fatal) and the independent reference checker, matching `CapabilityManifest` bit for bit.
pub fn differential(data: &[u8]) -> Option<checker::Violation> {
    let manifest = verify(data)?;
    let template_flags = if manifest.cap_flags() & CAP_IMMUTABLE != 0 {
        TEMPLATE_FLAG_IMMUTABLE
    } else {
        0
    };
    if template_flags == TEMPLATE_FLAG_IMMUTABLE {
        let model = Program::decode(data).expect("a verified payload fits the model");
        let err = checker::check(&model, data.len(), &BALLISTA_PROGRAM_ADDRESS, 0)
            .expect_err("checker must enforce Strict Vault Gate when mutable");
        assert_eq!(err.rule, "vault.policy-not-eligible");
    }
    differential_with_flags(data, template_flags)
}
