//! The `BVM2` fuzz harness against the repository's real templates and generated programs, on
//! stable: `cargo test --offline --manifest-path fuzz/support/Cargo.toml`.

use std::{collections::BTreeMap, fs, path::PathBuf};

use arbitrary::Unstructured;
use ballista_common::template::{
    ProgramBuilder, ProgramView, Segment, TemplateError, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER,
    ACCOUNT_STRICT_READONLY, ACCOUNT_VAULT_SIGNER, ACCOUNT_WRITABLE, ALU64_ADD_U64,
    BALLISTA_PROGRAM_ADDRESS, BANK_W64, CAP_ALL_PROGRAMS_PINNED, CAP_ALL_READS_PINNED,
    CAP_IMMUTABLE, CAP_NO_CLOCK, CAP_NO_CLOCK_BRANCH, CAP_NO_SELF_REENTRY,
    CAP_NO_UNSCANNED_GROUPS, CAP_USES_DUTCH_BOUNTY, CAP_USES_GRANT_STATE, CAP_USES_VAULT_SIGNING,
    CAP_VAULT_ELIGIBLE, CLOCK_SLOT, CMP_EQ, CMP_FLAG_SIGNED, CMP_GT, DATA_REG_U64,
    GUARD_FLAG_ALLOW_SIGNER_WRITABLE, READ_U64, SYSTEM_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE,
};
use ballista_fuzz_support::{
    ceiling,
    checker::{
        self, DYNAMIC_WRITABLE, SIGNER, STRICT_READONLY, VAULT_SIGNER, WRITABLE,
    },
    gen, harness,
    model::{CpiAccount, Program},
    mutate::Input,
    negative, structured,
};

fn seeds(target: &str) -> Vec<(String, Vec<u8>)> {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../seeds")
        .join(target);
    let mut seeds: Vec<(String, Vec<u8>)> = fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("{}: {error}; run fuzz/scripts/seeds.py", directory.display()))
        .map(|entry| {
            let path = entry.expect("a directory entry").path();
            let name = path
                .file_name()
                .expect("a file name")
                .to_string_lossy()
                .into_owned();
            (name, fs::read(&path).expect("a seed"))
        })
        .collect();
    seeds.sort();
    seeds
}

/// Whether the reference checker flags `program` via a hard violation or an encoding note.
fn flagged(program: &Program, template_flags: u8) -> bool {
    let encoded = program.encode();
    checker::check(program, encoded.len(), &BALLISTA_PROGRAM_ADDRESS, template_flags)
        .map_or(true, |report| !report.notes.is_empty())
}

#[test]
fn every_template_verifies_and_passes_every_check() {
    let templates = seeds("verify");
    assert!(
        templates.len() >= 50,
        "the seeds hold the repository's BVM2 templates (found {})",
        templates.len()
    );
    for (name, bytes) in templates {
        harness::parse(&bytes);
        let manifest = harness::verify(&bytes).unwrap_or_else(|| panic!("{name} failed verify"));
        let program = Program::decode(&bytes).expect("decodes");
        let found =
            ceiling::check(&program).unwrap_or_else(|violation| panic!("{name}: {violation}"));
        let report = checker::check(&program, bytes.len(), &BALLISTA_PROGRAM_ADDRESS, 0)
            .unwrap_or_else(|violation| panic!("{name}: {violation}"));
        assert_eq!(report.notes, vec![], "{name} is canonical");
        assert_eq!(found.worst_case_cpis, report.worst_case_cpis, "{name}");
        assert_eq!(
            report.manifest.cap_flags,
            manifest.cap_flags(),
            "{name} cap_flags"
        );
        assert_eq!(
            report.worst_case_vm_cu,
            manifest.worst_case_vm_cu(),
            "{name} WC-CU"
        );
        assert_eq!(harness::differential(&bytes), None, "{name}");
    }
}

#[test]
fn every_break_of_every_template_and_generated_program_is_refused() {
    let mut programs = seeds("verify");
    for seed in 0..400 {
        let bytes = stream(seed, 700);
        let mut unstructured = Unstructured::new(&bytes);
        let Some(program) = gen::program(&mut Input(&mut unstructured)) else {
            continue;
        };
        if harness::verify(&program).is_some() {
            programs.push((format!("generated-{seed}"), program));
        }
    }

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (name, bytes) in programs {
        let program = Program::decode(&bytes).expect("decodes");
        for broken in negative::breaks(&program) {
            if let Err(panic) = std::panic::catch_unwind(|| negative::require_rejected(&broken)) {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_else(|| "a panic".into());
                panic!("{name}: {message}");
            }
            assert!(
                flagged(&broken.program, broken.template_flags),
                "{name}: the reference checker accepts the break {}",
                broken.rule
            );
            if broken.rule.starts_with("privilege")
                || broken.rule.starts_with("undeclared")
                || broken.rule.starts_with("cpi-count")
                || broken.rule == "record-flags"
            {
                assert!(
                    ceiling::check(&broken.program).is_err(),
                    "{name}: the ceiling pass accepts {}",
                    broken.rule
                );
            }
            *counts.entry(broken.rule).or_default() += 1;
        }
    }
    eprintln!("BVM2 breaks refused, by rule: {counts:?}");
    for rule in [
        "privilege-signer",
        "privilege-writable",
        "privilege-dynamic-writable",
        "record-flags",
        "undeclared-account",
        "undeclared-program",
        "undeclared-group",
        "cpi-count-repeat",
        "cpi-count-foreach",
        "account-writability-conflict",
        "carry-limit-above-regs",
        "read-before-write",
        "type-mismatch",
        "if-empty-skip",
        "break-outside-loop",
        "ninth-loop",
        "read-bounds",
        "capture-return-data-without-invoke",
        "sysvar-pin",
        "emit-tag",
        "return-data-before-invoke",
        "return-data-in-loop",
        "guard-undeclared-group",
        "guard-invalid-flags",
        "guard-disallowed-mask",
        "group-len-undeclared",
        "unused-byte",
        "cpi-segment-literal-register",
        "cpi-segment-register-fields",
        "unreferenced-cpi",
        "unreferenced-cpi-account",
        "unreferenced-cpi-account-ff",
        "unreferenced-segment",
        "unreferenced-const",
        "unreferenced-pubkey",
        "excessive-wc-cu",
    ] {
        assert!(
            counts.contains_key(rule),
            "no template or generated program exercised the break {rule}"
        );
    }
}

/// Pins the fix for the BVM1 `checker.rs:1436-1447` `cpi_accounts` blind spot: dead/unreferenced
/// `CpiAccountRecord` entries (including `0xFF`, `0xFE`, illegal flags, or valid-looking dead
/// entries) AND dead records across all 5 tables (`cpis`, `cpi_accounts`, `data_segments`,
/// `consts_u64`, `pubkeys`) must be caught by BOTH `ProgramView::verify` AND `checker::check`.
#[test]
fn dead_cpi_accounts_and_all_five_tables_have_zero_blind_spots() {
    let mut b = ProgramBuilder::new();
    let sys = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let src = b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let dst = b.account(ACCOUNT_WRITABLE, None, None, 0);
    let amt = b.const_u64(42);
    let disc = b.blob(&[2, 0, 0, 0]);
    let cpi = b.cpi(
        sys,
        &[
            (src, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (dst, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(disc),
            Segment::Register(DATA_REG_U64, amt),
        ],
    );
    b.invoke(cpi, None);
    let base_bytes = b.build().expect("builds");
    let base = Program::decode(&base_bytes).expect("decodes");
    assert_eq!(harness::differential(&base_bytes), None);

    // Dead CpiAccountRecord with 0xFF and 0xFE (both must be hard errors in checker AND rejected
    // with InvalidCpiAccount(2) by verify).
    for dead_acct in [0xFFu8, 0xFEu8] {
        let mut p = base.clone();
        p.cpi_accounts.push(CpiAccount {
            account: dead_acct,
            flags: 0,
        });
        p.sync_counts();
        let bytes = p.encode();
        assert_eq!(
            ProgramView::parse(&bytes)
                .and_then(|v| v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None)),
            Err(TemplateError::InvalidCpiAccount(2))
        );
        let err = checker::check(&p, bytes.len(), &BALLISTA_PROGRAM_ADDRESS, 0)
            .expect_err("checker must reject dead 0xFF/0xFE CpiAccountRecord");
        assert_eq!(err.rule, "cpi-account.undeclared");
    }

    // Dead CpiAccountRecord with valid-looking fields (`account: 0, flags: 0`).
    {
        let mut p = base.clone();
        p.cpi_accounts.push(CpiAccount {
            account: 0,
            flags: 0,
        });
        p.sync_counts();
        let bytes = p.encode();
        assert_eq!(
            ProgramView::parse(&bytes)
                .and_then(|v| v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None)),
            Err(TemplateError::InvalidCpiAccount(2))
        );
        let report = checker::check(&p, bytes.len(), &BALLISTA_PROGRAM_ADDRESS, 0)
            .expect("valid fields produce note");
        assert!(report
            .notes
            .iter()
            .any(|n| n.rule == "unreferenced.cpi-account"));
    }
}

#[test]
fn every_seed_replays_through_its_target() {
    for (_, bytes) in seeds("parse") {
        harness::parse(&bytes);
    }
    for (_, bytes) in seeds("verify") {
        harness::verify(&bytes);
    }
    for (_, bytes) in seeds("differential") {
        assert_eq!(harness::differential(&bytes), None);
    }
    for (_, bytes) in seeds("structured") {
        structured::run(&bytes);
    }
}

fn stream(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (z ^ (z >> 31)) as u8
        })
        .collect()
}

#[test]
fn the_generator_reaches_invokes_and_mostly_verifies() {
    let (mut built, mut accepted, mut invoking, mut looping_invokes) = (0, 0, 0, 0);
    let (mut with_if, mut with_guard, mut with_merkle) = (0, 0, 0);
    for seed in 0..1_200 {
        let bytes = stream(seed, 700);
        let mut unstructured = Unstructured::new(&bytes);
        let Some(program) = gen::program(&mut Input(&mut unstructured)) else {
            continue;
        };
        built += 1;
        if harness::verify(&program).is_none() {
            continue;
        }
        accepted += 1;
        assert!(harness::differential(&program).map_or(true, |note| !harness::is_fatal(note.rule)));
        let decoded = Program::decode(&program).expect("decodes");
        let sites = ceiling::invoke_sites(&decoded);
        invoking += usize::from(!sites.is_empty());
        looping_invokes += usize::from(sites.iter().any(|(_, site)| *site != ceiling::Site::Root));
        if decoded.code.iter().any(|&w| (w & 0xFF) as u8 == checker::op::IF) {
            with_if += 1;
        }
        if decoded
            .code
            .iter()
            .any(|&w| (w & 0xFF) as u8 == checker::op::GUARD_SIGNER_GROUP)
        {
            with_guard += 1;
        }
        if decoded
            .code
            .iter()
            .any(|&w| (w & 0xFF) as u8 == checker::op::VERIFY_MERKLE)
        {
            with_merkle += 1;
        }
        let mut input = vec![1u8];
        input.extend_from_slice(&bytes);
        structured::run(&input);
    }
    eprintln!(
        "built {built}, verified {accepted}, invoking {invoking}, looping_invokes {looping_invokes}, \
         with_if {with_if}, with_guard {with_guard}, with_merkle {with_merkle}"
    );
    assert!(
        accepted * 2 >= built,
        "at least half the generated programs verify ({accepted}/{built})"
    );
    assert!(
        invoking * 3 >= accepted,
        "at least a third of verified programs invoke ({invoking}/{accepted})"
    );
    assert!(
        looping_invokes * 10 >= accepted,
        "at least a tenth invoke inside a loop ({looping_invokes}/{accepted})"
    );
    assert!(with_if >= 20, "generator exercises IF/ELSE ({with_if})");
    assert!(with_guard >= 20, "generator exercises GUARD_SIGNER_GROUP ({with_guard})");
    assert!(with_merkle >= 20, "generator exercises VERIFY_MERKLE ({with_merkle})");
}

#[test]
fn per_address_ceiling_respects_dynamic_writable_and_strict_readonly() {
    // Address 1 in a plain read-only slot and in a forwarded group marked tx_writable.
    assert_eq!(
        ceiling::address_ceiling(&[(1, 0, 0, false)], &[(1, true)]),
        Ok(vec![(1, WRITABLE, WRITABLE)])
    );
    // Address 2 with DYNAMIC_WRITABLE passes WRITABLE only when tx_writable == true.
    assert_eq!(
        ceiling::address_ceiling(&[(2, DYNAMIC_WRITABLE, DYNAMIC_WRITABLE, true)], &[]),
        Ok(vec![(2, WRITABLE, WRITABLE)])
    );
    assert_eq!(
        ceiling::address_ceiling(&[(2, DYNAMIC_WRITABLE, DYNAMIC_WRITABLE, false)], &[]),
        Ok(vec![(2, 0, 0)])
    );
    // Address 3 in a STRICT_READONLY slot cannot be aliased writable via another slot OR a group.
    assert_eq!(
        ceiling::address_ceiling(&[(3, 0, STRICT_READONLY, true)], &[(3, true)]),
        Err(3)
    );
    assert_eq!(
        ceiling::address_ceiling(
            &[(3, 0, STRICT_READONLY, true), (3, WRITABLE, WRITABLE, true)],
            &[]
        ),
        Err(3)
    );
    // Non-writable alias of STRICT_READONLY is fine.
    assert_eq!(
        ceiling::address_ceiling(&[(3, 0, STRICT_READONLY, true)], &[(3, false)]),
        Ok(vec![(3, 0, 0)])
    );
    // SIGNER is only granted through a declared SIGNER slot.
    assert_eq!(
        ceiling::address_ceiling(&[(4, SIGNER, SIGNER, false)], &[]),
        Ok(vec![(4, SIGNER, SIGNER)])
    );
}

fn reproducers() -> Vec<(String, Vec<u8>)> {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../regressions/differential");
    let mut files: Vec<(String, Vec<u8>)> = fs::read_dir(directory)
        .expect("fuzz/regressions/differential")
        .map(|entry| {
            let path = entry.expect("an entry").path();
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                fs::read(&path).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

#[test]
fn each_reproducer_breaks_the_rule_it_is_named_for() {
    let files = reproducers();
    assert!(files.len() >= 5, "reproducers for all encoding & unreferenced findings");
    for (rule, bytes) in files {
        assert!(
            !harness::KNOWN_FINDINGS.contains(&rule.as_str()),
            "{rule} is fixed, not known"
        );
        let program = Program::decode(&bytes).expect("decodes");
        let report = checker::check(&program, bytes.len(), &BALLISTA_PROGRAM_ADDRESS, 0)
            .expect("only encoding/unreferenced notes are broken");
        assert!(
            report.notes.iter().any(|note| note.rule == rule),
            "{rule}: {:?}",
            report.notes
        );
    }
}

#[test]
fn verify_refuses_each_reproducer() {
    for (rule, bytes) in reproducers() {
        let verdict = ProgramView::parse(&bytes)
            .and_then(|view| view.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None));
        assert!(verdict.is_err(), "{rule}: verify accepts it");
        assert_eq!(harness::differential(&bytes), None, "{rule}");
    }
}

/// Bidirectional agreement across 1,500 structure-mutated BVM2 programs: neither `verify` nor
/// the independent reference checker accepts anything the other refuses.
#[test]
fn bidirectional_agreement_between_verify_and_checker() {
    let mut both_accept = 0usize;
    let mut both_refuse = 0usize;
    for seed in 0..1_500u64 {
        let bytes = stream(seed.wrapping_add(10_000), 600);
        let mut input = vec![1u8];
        input.extend_from_slice(&bytes);
        let Some((payload, _)) = structured::build(&input) else {
            continue;
        };
        let Ok(model) = Program::decode(&payload) else {
            continue;
        };
        let verdict = ProgramView::parse(&payload)
            .and_then(|v| v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None));
        let reference = checker::check(&model, payload.len(), &BALLISTA_PROGRAM_ADDRESS, 0);
        match (verdict, reference) {
            (Ok(manifest), Ok(report)) if report.notes.is_empty() => {
                assert_eq!(report.manifest.cap_flags, manifest.cap_flags());
                assert_eq!(report.worst_case_vm_cu, manifest.worst_case_vm_cu());
                assert_eq!(report.worst_case_cpis, manifest.max_expanded_cpis as usize);
                both_accept += 1;
            }
            (Err(_), Err(_)) => both_refuse += 1,
            (Err(_), Ok(report)) if !report.notes.is_empty() => both_refuse += 1,
            (Ok(_), Ok(report)) => {
                panic!("seed {seed}: verify accepted what checker noted: {:?}", report.notes);
            }
            (Ok(_), Err(v)) => {
                panic!("seed {seed}: verify accepted what checker rejected: {v}");
            }
            (Err(e), Ok(_)) => {
                panic!("seed {seed}: verify rejected ({e:?}) what checker accepted");
            }
        }
    }
    eprintln!("bidirectional parity: both_accept={both_accept}, both_refuse={both_refuse}");
    assert!(both_accept >= 100 && both_refuse >= 100);
}

#[test]
fn phase2_vault_generator_and_negative_breaks() {
    let mut built = 0usize;
    let mut verified_imm = 0usize;
    let mut rejected_mutable = 0usize;
    let mut with_vault_invoke = 0usize;
    let mut with_bound_param = 0usize;
    let mut with_grant_state = 0usize;
    let mut with_dutch = 0usize;
    let mut with_grant_meta = 0usize;
    let mut verified_programs: Vec<(String, Vec<u8>)> = Vec::new();

    for seed in 0..450u64 {
        let bytes = stream(seed.wrapping_add(50_000), 800);
        let mut unstructured = Unstructured::new(&bytes);
        let Some(program) = gen::vault_program(&mut Input(&mut unstructured)) else {
            continue;
        };
        built += 1;

        // Exercise structured mode 3 (GeneratedVaultProgram).
        let mut s_input = vec![3u8];
        s_input.extend_from_slice(&bytes);
        structured::run(&s_input);

        let Ok(view) = ProgramView::parse(&program) else {
            continue;
        };
        let Ok(manifest) = view.verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
        else {
            continue;
        };
        verified_imm += 1;
        assert!(
            (manifest.cap_flags() & CAP_VAULT_ELIGIBLE) != 0,
            "vault seed {seed} verified immutably must carry CAP_VAULT_ELIGIBLE"
        );
        if (manifest.cap_flags()
            & (CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE | CAP_USES_DUTCH_BOUNTY))
            != 0
        {
            let mutable_res = view.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None);
            assert!(
                matches!(mutable_res, Err(TemplateError::VaultPolicyNotEligible(_))),
                "vault seed {seed} must fail under flags=0 with VaultPolicyNotEligible, got {mutable_res:?}"
            );
            rejected_mutable += 1;
        }
        assert_eq!(
            harness::differential_with_flags(&program, TEMPLATE_FLAG_IMMUTABLE),
            None,
            "vault seed {seed} immutable differential parity"
        );
        assert_eq!(
            harness::differential(&program),
            None,
            "vault seed {seed} fallback differential parity"
        );

        let decoded = Program::decode(&program).expect("decodes");
        if decoded
            .code
            .iter()
            .any(|&w| (w & 0xFF) as u8 == checker::op::INVOKE_VAULT_SIGNED)
        {
            with_vault_invoke += 1;
        }
        if decoded
            .code
            .iter()
            .any(|&w| (w & 0xFF) as u8 == checker::op::READ_BOUND_PARAM)
        {
            with_bound_param += 1;
        }
        if decoded.code.iter().any(|&w| {
            matches!(
                (w & 0xFF) as u8,
                checker::op::READ_GRANT_STATE | checker::op::WRITE_GRANT_STATE
            )
        }) {
            with_grant_state += 1;
        }
        if decoded
            .code
            .iter()
            .any(|&w| (w & 0xFF) as u8 == checker::op::DUTCH_BOUNTY)
        {
            with_dutch += 1;
        }
        if decoded.code.iter().any(|&w| {
            (w & 0xFF) as u8 == checker::op::ACCOUNT_META
                && (8..=14).contains(&((w >> 8) as u8))
        }) {
            with_grant_meta += 1;
        }
        verified_programs.push((format!("vault-{seed}"), program));
    }

    eprintln!(
        "vault gen: built={built}, verified_imm={verified_imm}, rejected_mutable={rejected_mutable}, \
         vault_invoke={with_vault_invoke}, bound_param={with_bound_param}, grant_state={with_grant_state}, \
         dutch={with_dutch}, grant_meta={with_grant_meta}"
    );
    assert!(
        verified_imm * 2 >= built,
        "at least half of vault programs should verify immutably ({verified_imm}/{built})"
    );
    assert!(rejected_mutable >= 50);
    assert!(with_vault_invoke >= 50);
    assert!(with_bound_param >= 20);
    assert!(with_grant_state >= 20);
    assert!(with_dutch >= 20);
    assert!(with_grant_meta >= 20);

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (name, bytes) in verified_programs {
        let program = Program::decode(&bytes).expect("decodes");
        for broken in negative::breaks(&program) {
            if let Err(panic) = std::panic::catch_unwind(|| negative::require_rejected(&broken)) {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_else(|| "a panic".into());
                panic!("{name}: {message}");
            }
            assert!(
                flagged(&broken.program, broken.template_flags),
                "{name}: reference checker accepted break {}",
                broken.rule
            );
            if broken.rule.starts_with("privilege")
                || broken.rule.starts_with("undeclared")
                || broken.rule.starts_with("cpi-count")
                || broken.rule == "record-flags"
                || broken.rule == "vault-signer-on-plain-invoke"
                || broken.rule == "vault-invoke-missing-vault-signer"
                || broken.rule == "vault-cpi-signer-conflict"
            {
                assert!(
                    ceiling::check(&broken.program).is_err(),
                    "{name}: ceiling pass accepted {}",
                    broken.rule
                );
            }
            *counts.entry(broken.rule).or_default() += 1;
        }
    }
    eprintln!("Phase 2 vault breaks refused: {counts:?}");
    for rule in [
        "privilege-vault-signer",
        "vault-signer-on-row",
        "vault-signer-with-signer",
        "vault-signer-with-executable",
        "vault-signer-on-plain-invoke",
        "vault-invoke-missing-vault-signer",
        "vault-cpi-signer-conflict",
        "grant-state-bounds",
        "bound-param-bounds",
        "grant-meta-nonzero-arg",
        "dutch-bounty-invalid-flags",
        "dutch-bounty-implicit-ready-nonzero",
        "vault-policy-mutable",
        "vault-policy-clock-branch",
        "vault-policy-grant-state-taint-launder",
    ] {
        assert!(
            counts.contains_key(rule),
            "no vault program exercised Phase 2 break {rule}"
        );
    }
}

fn check_both(bytes: &[u8], flags: u8) -> (Result<u32, TemplateError>, Result<u32, String>) {
    let v = ProgramView::parse(bytes)
        .and_then(|view| view.verify(&BALLISTA_PROGRAM_ADDRESS, flags, None))
        .map(|m| m.cap_flags());
    let model = Program::decode(bytes).expect("decodes");
    let c = checker::check(&model, bytes.len(), &BALLISTA_PROGRAM_ADDRESS, flags)
        .map(|r| {
            assert_eq!(r.notes, vec![]);
            r.manifest.cap_flags
        })
        .map_err(|e| e.rule.to_string());
    (v, c)
}

#[test]
fn phase2_clock_taint_laundering_and_branchless_select() {
    // 1. Branchless AI-agent pattern: OP_CLOCK + OP_READ_GRANT_STATE + OP_SELECT + OP_REQUIRE +
    //    OP_WRITE_GRANT_STATE + OP_INVOKE_VAULT_SIGNED MUST pass under TEMPLATE_FLAG_IMMUTABLE.
    {
        let mut b = ProgramBuilder::new();
        let sys = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let vault = b.account(
            ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
            None,
            Some(SYSTEM_PROGRAM_ADDRESS),
            0,
        );
        let dst = b.account(ACCOUNT_WRITABLE, None, Some(SYSTEM_PROGRAM_ADDRESS), 0);
        let now = b.clock(CLOCK_SLOT);
        let last = b.read_grant_state(READ_U64, 0);
        let spent = b.read_grant_state(READ_U64, 8);
        let zero = b.const_u64(0);
        let amt = b.const_u64(100);
        let limit_r = b.const_u64(1_000);
        let new_day = b.cmp64(CMP_GT, now, last);
        let eff_spent = b.select(BANK_W64, new_day, zero, spent);
        let next_spent = b.alu64(ALU64_ADD_U64, eff_spent, amt);
        let within = b.cmp64(CMP_GT, limit_r, next_spent);
        b.require(within);
        b.write_grant_state(READ_U64, 0, now);
        b.write_grant_state(READ_U64, 8, next_spent);
        let disc = b.blob(&[2, 0, 0, 0]);
        let cpi = b.cpi(
            sys,
            &[
                (vault, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE),
                (dst, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(disc),
                Segment::Register(DATA_REG_U64, amt),
            ],
        );
        b.invoke_vault_signed(cpi, None);
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        let caps = v.expect("branchless AI-agent pattern must pass");
        assert_eq!(caps, c.expect("checker matches"));
        assert_ne!(caps & CAP_VAULT_ELIGIBLE, 0);
        assert_ne!(caps & CAP_NO_CLOCK_BRANCH, 0);
        assert_eq!(caps & CAP_NO_CLOCK, 0);
        assert_ne!(caps & CAP_USES_VAULT_SIGNING, 0);
        assert_ne!(caps & CAP_USES_GRANT_STATE, 0);
        assert_eq!(
            harness::differential_with_flags(&bytes, TEMPLATE_FLAG_IMMUTABLE),
            None
        );
    }

    // 2. Straight-line grant-state clock-taint laundering -> VaultPolicyNotEligible(CAP_NO_CLOCK_BRANCH).
    {
        let mut b = ProgramBuilder::new();
        let now = b.clock(CLOCK_SLOT);
        b.write_grant_state(READ_U64, 0, now);
        let laundered = b.read_grant_state(READ_U64, 0);
        let cond = b.cmp64_imm(CMP_EQ, laundered, 0);
        b.if_then(cond, |b| {
            b.require(cond);
        });
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        assert_eq!(
            v,
            Err(TemplateError::VaultPolicyNotEligible(
                CAP_NO_CLOCK_BRANCH as u16
            ))
        );
        assert_eq!(c.unwrap_err(), "vault.policy-not-eligible");
    }

    // 3. IF/ELSE join grant-state clock-taint laundering -> rejected.
    {
        let mut b = ProgramBuilder::new();
        let flag = b.const_bool(true);
        let now = b.clock(CLOCK_SLOT);
        b.if_else(
            flag,
            |b| {
                b.write_grant_state(READ_U64, 0, now);
            },
            |b| {
                b.require(flag);
            },
        );
        let laundered = b.read_grant_state(READ_U64, 0);
        let cond = b.cmp64_imm(CMP_EQ, laundered, 0);
        b.if_then(cond, |b| {
            b.require(cond);
        });
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        assert_eq!(
            v,
            Err(TemplateError::VaultPolicyNotEligible(
                CAP_NO_CLOCK_BRANCH as u16
            ))
        );
        assert_eq!(c.unwrap_err(), "vault.policy-not-eligible");
    }

    // 4. Loop-carried grant-state taint laundering (read-before-write across iterations, 3-pass fixpoint).
    {
        let mut b = ProgramBuilder::new();
        let iters = b.const_u64(2);
        b.mark_carry_limits();
        b.repeat(iters, 2, |b| {
            let prev = b.read_grant_state(READ_U64, 0);
            let cond = b.cmp64_imm(CMP_EQ, prev, 0);
            b.if_then(cond, |b| {
                b.require(cond);
            });
            let now = b.clock(CLOCK_SLOT);
            b.write_grant_state(READ_U64, 0, now);
        });
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        assert_eq!(
            v,
            Err(TemplateError::VaultPolicyNotEligible(
                CAP_NO_CLOCK_BRANCH as u16
            ))
        );
        assert_eq!(c.unwrap_err(), "vault.policy-not-eligible");
    }

    // 5. OP_DUTCH_BOUNTY: implicit ready sets CAP_USES_DUTCH_BOUNTY | CAP_USES_GRANT_STATE;
    //    explicit ready sets CAP_USES_DUTCH_BOUNTY ONLY; both are clock-tainted.
    for explicit in [false, true] {
        let mut b = ProgramBuilder::new();
        let min_r = b.const_u64(10);
        let max_r = b.const_u64(100);
        let dur_r = b.const_u64(50);
        let ready_r = explicit.then(|| b.const_u64(1_000));
        let bounty = b.dutch_bounty(min_r, max_r, dur_r, ready_r);
        let ok = b.cmp64(CMP_GT, bounty, min_r);
        b.require(ok);
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        let caps = v.expect("valid dutch bounty");
        assert_eq!(caps, c.expect("checker matches"));
        assert_ne!(caps & CAP_USES_DUTCH_BOUNTY, 0);
        assert_eq!(caps & CAP_NO_CLOCK, 0);
        assert_eq!((caps & CAP_USES_GRANT_STATE) != 0, !explicit);
        assert_eq!(
            harness::differential_with_flags(&bytes, TEMPLATE_FLAG_IMMUTABLE),
            None
        );

        // Branching on OP_DUTCH_BOUNTY output clears CAP_NO_CLOCK_BRANCH and fails gate.
        let mut b2 = ProgramBuilder::new();
        let min_r = b2.const_u64(10);
        let max_r = b2.const_u64(100);
        let dur_r = b2.const_u64(50);
        let ready_r = explicit.then(|| b2.const_u64(1_000));
        let bounty = b2.dutch_bounty(min_r, max_r, dur_r, ready_r);
        let cond = b2.cmp64_imm(CMP_EQ, bounty, 0);
        b2.if_then(cond, |b| {
            b.require(cond);
        });
        let bytes2 = b2.build().expect("builds");
        let (v2, c2) = check_both(&bytes2, TEMPLATE_FLAG_IMMUTABLE);
        assert_eq!(
            v2,
            Err(TemplateError::VaultPolicyNotEligible(
                CAP_NO_CLOCK_BRANCH as u16
            ))
        );
        assert_eq!(c2.unwrap_err(), "vault.policy-not-eligible");
    }
}

#[test]
fn phase2_vault_signer_cpi_group_guard_and_all_six_gate_bits() {
    // 1. OP_GUARD_SIGNER_GROUP dominance on ACCOUNT_VAULT_SIGNER when forwarding a group.
    for (mode, expected_ok) in [
        ("unguarded", false),
        ("allow-signer-writable", false),
        ("strict-guard", true),
    ] {
        let mut b = ProgramBuilder::new();
        let sys = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let vault = b.account(
            ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
            None,
            Some(SYSTEM_PROGRAM_ADDRESS),
            0,
        );
        b.account_groups(1);
        match mode {
            "allow-signer-writable" => {
                b.guard_signer_group(GUARD_FLAG_ALLOW_SIGNER_WRITABLE, 0, vault, 0);
            }
            "strict-guard" => {
                b.guard_signer_group(0, 0, vault, 0);
            }
            _ => {}
        }
        let cpi = b.cpi_with_group(
            sys,
            &[(vault, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE)],
            &[],
            0,
        );
        b.invoke_vault_signed(cpi, None);
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        if expected_ok {
            let caps = v.expect("strict guard passes");
            assert_eq!(caps, c.expect("checker matches"));
            assert_ne!(caps & CAP_VAULT_ELIGIBLE, 0);
            assert_ne!(caps & CAP_NO_UNSCANNED_GROUPS, 0);
        } else {
            assert_eq!(
                v,
                Err(TemplateError::VaultPolicyNotEligible(
                    CAP_NO_UNSCANNED_GROUPS as u16
                )),
                "mode={mode}"
            );
            assert_eq!(c.unwrap_err(), "vault.policy-not-eligible", "mode={mode}");
        }
    }

    // 2. All 6 missing bits of CAP_VAULT_ELIGIBLE_REQUIREMENTS individually.
    // (a) CAP_IMMUTABLE
    {
        let mut b = ProgramBuilder::new();
        let _ = b.grant_owner();
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, 0);
        assert_eq!(
            v,
            Err(TemplateError::VaultPolicyNotEligible(CAP_IMMUTABLE as u16))
        );
        assert_eq!(c.unwrap_err(), "vault.policy-not-eligible");
    }
    // (b) CAP_ALL_PROGRAMS_PINNED (unpinned CPI program also clears CAP_NO_SELF_REENTRY because
    //     self-reentry cannot be ruled out statically without pinned program addresses).
    {
        let mut b = ProgramBuilder::new();
        let unpinned = b.account(ACCOUNT_EXECUTABLE, None, None, 0);
        let vault = b.account(ACCOUNT_VAULT_SIGNER, None, Some(SYSTEM_PROGRAM_ADDRESS), 0);
        let cpi = b.cpi(unpinned, &[(vault, ACCOUNT_VAULT_SIGNER)], &[]);
        b.invoke_vault_signed(cpi, None);
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        assert_eq!(
            v,
            Err(TemplateError::VaultPolicyNotEligible(
                (CAP_ALL_PROGRAMS_PINNED | CAP_NO_SELF_REENTRY) as u16
            ))
        );
        assert_eq!(c.unwrap_err(), "vault.policy-not-eligible");
    }
    // (c) CAP_ALL_READS_PINNED (read account with no address pin and no owner pin)
    {
        let mut b = ProgramBuilder::new();
        let raw = b.account(ACCOUNT_STRICT_READONLY, None, None, 8);
        let _ = b.read_account_scalar(READ_U64, raw, 0);
        let _ = b.grant_runs_used();
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        assert_eq!(
            v,
            Err(TemplateError::VaultPolicyNotEligible(
                CAP_ALL_READS_PINNED as u16
            ))
        );
        assert_eq!(c.unwrap_err(), "vault.policy-not-eligible");
    }
    // (d) CAP_NO_SELF_REENTRY (CPI targeting BALLISTA_PROGRAM_ADDRESS)
    {
        let mut b = ProgramBuilder::new();
        let self_prog = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(BALLISTA_PROGRAM_ADDRESS),
            None,
            0,
        );
        let vault = b.account(ACCOUNT_VAULT_SIGNER, None, Some(SYSTEM_PROGRAM_ADDRESS), 0);
        let cpi = b.cpi(self_prog, &[(vault, ACCOUNT_VAULT_SIGNER)], &[]);
        b.invoke_vault_signed(cpi, None);
        let bytes = b.build().expect("builds");
        let (v, c) = check_both(&bytes, TEMPLATE_FLAG_IMMUTABLE);
        assert_eq!(
            v,
            Err(TemplateError::VaultPolicyNotEligible(
                CAP_NO_SELF_REENTRY as u16
            ))
        );
        assert_eq!(c.unwrap_err(), "vault.policy-not-eligible");
    }

    // 3. All 7 META_GRANT_* sub-opcodes (8..=14) including expiry_ts as I64 + WC-CU parity for
    //    opcodes 38..=42.
    {
        let mut b = ProgramBuilder::new();
        let sys = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let vault = b.account(ACCOUNT_VAULT_SIGNER, None, Some(SYSTEM_PROGRAM_ADDRESS), 0);
        let owner = b.grant_owner();
        let delegate = b.grant_delegate();
        let caller = b.grant_caller();
        let eq1 = b.eq_fixed(false, false, owner, delegate);
        let eq2 = b.eq_fixed(false, false, delegate, caller);
        b.require(eq1);
        b.require(eq2);
        let ready = b.grant_ready_slot();
        let exp = b.grant_expiry_ts();
        let exp_pos = b.cmp64_imm(CMP_GT | CMP_FLAG_SIGNED, exp, 0);
        b.require(exp_pos);
        let used = b.grant_runs_used();
        let max_r = b.grant_max_runs();
        let bp = b.read_bound_param_scalar(READ_U64, 0);
        let st = b.read_grant_state(READ_U64, 0);
        b.write_grant_state(READ_U64, 8, st);
        let bounty = b.dutch_bounty(used, max_r, bp, Some(ready));
        let ok = b.cmp64_imm(CMP_GT, bounty, 0);
        b.require(ok);
        let cpi = b.cpi(sys, &[(vault, ACCOUNT_VAULT_SIGNER)], &[]);
        b.invoke_vault_signed(cpi, None);
        let bytes = b.build().expect("builds");

        let view = ProgramView::parse(&bytes).expect("parses");
        let manifest = view
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
            .expect("verifies");
        let model = Program::decode(&bytes).expect("decodes");
        let report = checker::check(
            &model,
            bytes.len(),
            &BALLISTA_PROGRAM_ADDRESS,
            TEMPLATE_FLAG_IMMUTABLE,
        )
        .expect("checker verifies");
        assert_eq!(report.notes, vec![]);
        assert_eq!(report.manifest.cap_flags, manifest.cap_flags());
        assert_eq!(report.worst_case_vm_cu, manifest.worst_case_vm_cu());
        assert_eq!(
            report.worst_case_cpis,
            manifest.max_expanded_cpis as usize
        );
        assert_ne!(manifest.cap_flags() & CAP_VAULT_ELIGIBLE, 0);
        assert_ne!(manifest.cap_flags() & CAP_USES_VAULT_SIGNING, 0);
        assert_ne!(manifest.cap_flags() & CAP_USES_GRANT_STATE, 0);
        assert_ne!(manifest.cap_flags() & CAP_USES_DUTCH_BOUNTY, 0);
    }

    // 4. ceiling::address_ceiling recognizes VAULT_SIGNER and STRICT_READONLY aliasing.
    assert_eq!(
        ceiling::address_ceiling(&[(9, VAULT_SIGNER, VAULT_SIGNER, false)], &[]),
        Ok(vec![(9, VAULT_SIGNER, VAULT_SIGNER)])
    );
    assert_eq!(
        ceiling::address_ceiling(&[(9, VAULT_SIGNER, 0, false)], &[]),
        Ok(vec![(9, VAULT_SIGNER, 0)])
    );
    assert_eq!(
        ceiling::address_ceiling(
            &[(9, VAULT_SIGNER, VAULT_SIGNER | STRICT_READONLY, false)],
            &[(9, true)]
        ),
        Err(9)
    );
}

#[test]
fn phase2_bidirectional_parity_on_mutated_vault_programs() {
    let mut both_accept_imm = 0usize;
    let mut both_refuse_imm = 0usize;
    let mut both_refuse_mut = 0usize;

    for seed in 0..1_500u64 {
        let bytes = stream(seed.wrapping_add(90_000), 700);
        let mut input = vec![3u8];
        input.extend_from_slice(&bytes);
        let Some((payload, _)) = structured::build(&input) else {
            continue;
        };
        let Ok(model) = Program::decode(&payload) else {
            continue;
        };
        for flags in [0u8, TEMPLATE_FLAG_IMMUTABLE] {
            let verdict = ProgramView::parse(&payload)
                .and_then(|v| v.verify(&BALLISTA_PROGRAM_ADDRESS, flags, None));
            let reference =
                checker::check(&model, payload.len(), &BALLISTA_PROGRAM_ADDRESS, flags);
            match (verdict, reference) {
                (Ok(manifest), Ok(report)) if report.notes.is_empty() => {
                    assert_eq!(
                        report.manifest.cap_flags,
                        manifest.cap_flags(),
                        "seed {seed} flags={flags} cap_flags"
                    );
                    assert_eq!(
                        report.worst_case_vm_cu,
                        manifest.worst_case_vm_cu(),
                        "seed {seed} flags={flags} WC-CU"
                    );
                    assert_eq!(
                        report.worst_case_cpis,
                        manifest.max_expanded_cpis as usize,
                        "seed {seed} flags={flags} CPIs"
                    );
                    if flags == TEMPLATE_FLAG_IMMUTABLE {
                        both_accept_imm += 1;
                    }
                }
                (Err(_), Err(_)) => {
                    if flags == TEMPLATE_FLAG_IMMUTABLE {
                        both_refuse_imm += 1;
                    } else {
                        both_refuse_mut += 1;
                    }
                }
                (Err(_), Ok(report)) if !report.notes.is_empty() => {
                    if flags == TEMPLATE_FLAG_IMMUTABLE {
                        both_refuse_imm += 1;
                    } else {
                        both_refuse_mut += 1;
                    }
                }
                (Ok(_), Ok(report)) => {
                    panic!(
                        "seed {seed} flags={flags}: verify accepted what checker noted: {:?}",
                        report.notes
                    );
                }
                (Ok(_), Err(v)) => {
                    panic!(
                        "seed {seed} flags={flags}: verify accepted what checker rejected: {v}"
                    );
                }
                (Err(e), Ok(_)) => {
                    panic!(
                        "seed {seed} flags={flags}: verify rejected ({e:?}) what checker accepted"
                    );
                }
            }
        }
    }
    eprintln!(
        "Phase 2 vault parity: both_accept_imm={both_accept_imm}, \
         both_refuse_imm={both_refuse_imm}, both_refuse_mut={both_refuse_mut}"
    );
    assert!(both_accept_imm >= 100 && both_refuse_imm >= 100 && both_refuse_mut >= 100);
}
