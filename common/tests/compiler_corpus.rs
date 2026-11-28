//! Verifies every `BVM2` payload in the compiler fuzz corpus, and ensures any legacy `BVM1`
//! fixture is cleanly rejected with `TemplateError::InvalidMagic` without panicking.

use ballista_common::template::{
    disassemble, ProgramView, TemplateError, BALLISTA_PROGRAM_ADDRESS, TEMPLATE_PROGRAM_MAGIC,
};

const COMMITTED: &str = include_str!("../../fixtures/compiler-fuzz-corpus.json");
const VARIANTS: [&str; 3] = ["natural", "forced", "materialized"];

fn payloads(corpus: &str) -> Vec<(u64, &'static str, &str)> {
    let mut found = Vec::new();
    for line in corpus.lines().filter(|line| line.contains("\"seed\":")) {
        let seed = line
            .split("\"seed\":")
            .nth(1)
            .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|digits| digits.parse().ok())
            .expect("a case has a numeric seed");
        for variant in VARIANTS {
            let key = format!("\"{variant}\":{{\"payload\":\"");
            if let Some(start) = line.find(&key) {
                let rest = &line[start + key.len()..];
                found.push((
                    seed,
                    variant,
                    &rest[..rest.find('"').expect("closing quote")],
                ));
            }
        }
    }
    found
}

fn decode_hex(value: &str) -> Vec<u8> {
    assert!(value.len() % 2 == 0, "odd-length hex");
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let high = (pair[0] as char).to_digit(16).expect("hex");
            let low = (pair[1] as char).to_digit(16).expect("hex");
            ((high << 4) | low) as u8
        })
        .collect()
}

#[test]
fn every_bvm2_payload_verifies_and_legacy_bvm1_rejects_cleanly() {
    let external = std::env::var("COMPILER_FUZZ_CORPUS").ok().map(|path| {
        std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {path}: {error}"))
    });
    let require_bvm2 = external.is_some();
    let corpus = external.as_deref().unwrap_or(COMMITTED);
    let payloads = payloads(corpus);
    assert!(!payloads.is_empty(), "the corpus holds no payloads");

    let mut rejected = Vec::new();
    let mut bvm2_counts = [0usize; 3];
    let mut legacy_bvm1 = 0usize;

    for (seed, variant, hex) in &payloads {
        let bytes = decode_hex(hex);
        if !require_bvm2 && bytes.starts_with(b"BVM1") {
            assert_eq!(
                ProgramView::parse(&bytes).unwrap_err(),
                TemplateError::InvalidMagic,
                "seed {seed} {variant}: legacy BVM1 must be refused with InvalidMagic"
            );
            assert!(ProgramView::parse_finalized(&bytes).is_none());
            legacy_bvm1 += 1;
            continue;
        }
        assert!(
            bytes.starts_with(&TEMPLATE_PROGRAM_MAGIC),
            "seed {seed} {variant}: expected BVM2 magic"
        );
        match ProgramView::parse(&bytes)
            .and_then(|program| program.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None).map(|m| (program, m)))
        {
            Ok((program, manifest)) => {
                assert!(ProgramView::parse_finalized(&bytes).is_some());
                let _ = disassemble(&program, Some(&manifest));
                bvm2_counts[VARIANTS.iter().position(|name| name == variant).unwrap()] += 1;
            }
            Err(error) => rejected.push(format!("seed {seed} {variant}: {error:?}")),
        }
    }

    println!(
        "compiler corpus: {} BVM2 verified ({} natural, {} forced, {} materialized), {} legacy BVM1 rejected cleanly, {} failed",
        bvm2_counts.iter().sum::<usize>(),
        bvm2_counts[0],
        bvm2_counts[1],
        bvm2_counts[2],
        legacy_bvm1,
        rejected.len()
    );
    assert!(
        rejected.is_empty(),
        "the verifier rejected {} compiled payloads:\n{}",
        rejected.len(),
        rejected.join("\n")
    );
}
