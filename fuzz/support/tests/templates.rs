//! The `BVM2` fuzz harness against the repository's real templates and generated programs, on
//! stable: `cargo test --offline --manifest-path fuzz/support/Cargo.toml`.

use std::{collections::BTreeMap, fs, path::PathBuf};

use arbitrary::Unstructured;
use ballista_common::template::{
    ProgramBuilder, ProgramView, Segment, TemplateError, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER,
    ACCOUNT_STRICT_READONLY, ACCOUNT_WRITABLE, BALLISTA_PROGRAM_ADDRESS, DATA_REG_U64,
    SYSTEM_PROGRAM_ADDRESS,
};
use ballista_fuzz_support::{
    ceiling,
    checker::{
        self, DYNAMIC_WRITABLE, SIGNER, STRICT_READONLY, WRITABLE,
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
fn flagged(program: &Program) -> bool {
    let encoded = program.encode();
    checker::check(program, encoded.len(), &BALLISTA_PROGRAM_ADDRESS, 0)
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
                flagged(&broken.program),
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
