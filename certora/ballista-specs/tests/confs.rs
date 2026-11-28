//! Configuration invariants for `certora/ballista-specs/*.conf`:
//! 1. Every `pub fn rule_*` defined in `src/rules/*.rs` sits in **exact 1** `.conf` file, and
//!    every rule named in a `.conf` file is defined in `src/rules/*.rs`.
//! 2. Every `.conf` file enables `"-solanaAssertOnPanic true"`, enforces `"-solanaStackSize 4096"`,
//!    and pins `"cargo_tools_version": "v1.54"`.
//! 3. Report-only diagnostic probes sit strictly in confs marked `--report-only` in CI.
//!
//! Run: `cargo test -p ballista-specs --features rt --test confs`

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn rule_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0;
    while let Some(found) = text[index..].find("rule_") {
        let start = index + found;
        let boundary =
            start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        let mut end = start;
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
        {
            end += 1;
        }
        if boundary {
            names.push(text[start..end].to_string());
        }
        index = end.max(start + 1);
    }
    names
}

fn defined_rules() -> Vec<String> {
    let mut rules = Vec::new();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/rules");
    for entry in fs::read_dir(directory).expect("rules directory") {
        let text = fs::read_to_string(entry.expect("entry").path()).expect("source file");
        for line in text.lines() {
            if let Some(rest) = line.trim_start().strip_prefix("pub fn ") {
                if rest.starts_with("rule_") {
                    rules.extend(rule_names(rest).into_iter().take(1));
                }
            }
        }
    }
    rules.sort();
    rules
}

#[test]
fn every_rule_runs_in_exactly_one_configuration() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut placed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut conf_count = 0usize;

    for entry in fs::read_dir(directory).expect("crate directory") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|extension| extension == "conf") {
            conf_count += 1;
            let text = fs::read_to_string(&path).expect("configuration");
            let rules = &text[text.find("\"rule\"").expect("a rule list")..];
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            for rule in rule_names(rules) {
                placed.entry(rule).or_default().push(name.clone());
            }
        }
    }

    assert_eq!(conf_count, 4, "expected 4 BVM2 conf files");
    let defined = defined_rules();
    assert!(defined.len() >= 50, "expected >= 50 BVM2 + Phase 2 rules, found {}", defined.len());

    for rule in &defined {
        match placed.get(rule).map(Vec::as_slice) {
            Some([_]) => {}
            Some(confs) => panic!("{rule} is in {} configurations: {confs:?}", confs.len()),
            None => panic!("{rule} is in no configuration"),
        }
    }
    for rule in placed.keys() {
        assert!(
            defined.contains(rule),
            "a configuration names {rule}, which no source defines"
        );
    }
}

#[test]
fn every_conf_enables_assert_on_panic_4k_stack_and_v154() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    for entry in fs::read_dir(directory).expect("crate directory") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|extension| extension != "conf") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = fs::read_to_string(&path).expect("configuration");
        assert!(
            text.contains("\"-solanaAssertOnPanic true\""),
            "{name} must enable -solanaAssertOnPanic true"
        );
        assert!(
            text.contains("\"-solanaStackSize 4096\""),
            "{name} must enforce -solanaStackSize 4096"
        );
        assert!(
            text.contains("\"cargo_tools_version\": \"v1.54\""),
            "{name} must pin cargo_tools_version v1.54"
        );
    }
}

const REPORT_ONLY_PROBES: [&str; 1] = ["rule_kernel_dutch_bounty_full_symbolic_divisor_divlu"];

fn report_only_confs() -> Vec<String> {
    let workflow = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/certora.yml");
    let text = fs::read_to_string(workflow).expect("certora workflow");
    let mut confs = Vec::new();
    let mut conf: Option<&str> = None;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("- conf: ") {
            conf = Some(name);
        } else if let (Some(name), Some(check)) = (conf, line.strip_prefix("check: ")) {
            if check == "--report-only" {
                confs.push(name.to_string());
            }
            conf = None;
        }
    }
    confs
}

#[test]
fn report_only_probes_never_gate() {
    let report_only = report_only_confs();
    assert!(
        report_only.contains(&"run-blocked.conf".to_string()),
        "report-only confs: {report_only:?}"
    );
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    for entry in fs::read_dir(directory).expect("crate directory") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|extension| extension != "conf") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = fs::read_to_string(&path).expect("configuration");
        let rules = rule_names(&text[text.find("\"rule\"").expect("a rule list")..]);
        for probe in REPORT_ONLY_PROBES {
            if rules.iter().any(|rule| rule == probe) {
                assert!(report_only.contains(&name), "{probe} is in {name}, which gates");
            }
        }
    }
}

#[test]
fn verify_result_size_matches_cvlr_summary() {
    assert_eq!(
        core::mem::size_of::<Result<ballista_common::template::CapabilityManifest, ballista_common::template::TemplateError>>(),
        56
    );
}
