//! The main seeded BVM2 executor fuzz loop. Each seed deterministically generates a BVM2
//! template that verifies, uploads and finalizes it, generates a run (accounts, run data,
//! surrounding instructions, with duplicates and deliberate mutations), runs it, and checks every
//! invariant and the independent BVM2 reference model.

use std::collections::BTreeMap;

use ballista_common::kernel::instruction_word_len;
use ballista_common::template::{
    ProgramView, ITERATION_ACCOUNT_BIT, META_GROUP_LEN, OP_ACCOUNT_META, OP_GUARD_SIGNER_GROUP,
};
use ballista_fuzz_gen::scenario::generate_scenario;
use ballista_fuzz_gen::source::{Gen, SplitMix64};
use ballista_fuzz_gen::template::{generate_template_with, Config};
use mollusk_svm::result::types::TransactionProgramResult;
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

use super::harness::{Harness, BALLISTA_ID};
use super::invariants::{self, Compared};

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn limits_mode() -> bool {
    std::env::var("FV_LIMITS").as_deref() == Ok("1")
}

struct SeedResult {
    hard: Vec<String>,
    stats: Stats,
}

#[derive(Default, Clone)]
struct Stats {
    cases: usize,
    fallbacks: usize,
    succeeded: usize,
    failed: usize,
    ballista_codes: usize,
    runs_with_cpis: usize,
    compared_runs: usize,
    compared_cpis: usize,
    compared_row_program_cpis: usize,
    compared_wide_cpis: usize,
    compared_data: usize,
    compared_flags: usize,
    compared_emits: usize,
    compared_return_data: usize,
    compared_loop_passes: usize,
    predicted_failures: usize,
    exact_failures: usize,
    classified_failures: usize,
    group_templates: usize,
    group_opcodes: usize,
    compared_group_values: usize,
    compared_group_runs: usize,
    skipped: BTreeMap<String, usize>,
    in_run_failures: BTreeMap<String, usize>,
    failures: BTreeMap<String, usize>,
    max_code_words: usize,
    max_registers: usize,
    max_cpi_accounts: usize,
    max_worst_case_cpis: usize,
    row_program_cpis: usize,
}

impl Stats {
    fn add(&mut self, other: Stats) {
        self.cases += other.cases;
        self.fallbacks += other.fallbacks;
        self.succeeded += other.succeeded;
        self.failed += other.failed;
        self.ballista_codes += other.ballista_codes;
        self.runs_with_cpis += other.runs_with_cpis;
        self.compared_runs += other.compared_runs;
        self.compared_cpis += other.compared_cpis;
        self.compared_row_program_cpis += other.compared_row_program_cpis;
        self.compared_wide_cpis += other.compared_wide_cpis;
        self.compared_data += other.compared_data;
        self.compared_flags += other.compared_flags;
        self.compared_emits += other.compared_emits;
        self.compared_return_data += other.compared_return_data;
        self.compared_loop_passes += other.compared_loop_passes;
        self.predicted_failures += other.predicted_failures;
        self.exact_failures += other.exact_failures;
        self.classified_failures += other.classified_failures;
        self.group_templates += other.group_templates;
        self.group_opcodes += other.group_opcodes;
        self.compared_group_values += other.compared_group_values;
        self.compared_group_runs += other.compared_group_runs;
        for (key, count) in other.skipped {
            *self.skipped.entry(key).or_default() += count;
        }
        for (key, count) in other.in_run_failures {
            *self.in_run_failures.entry(key).or_default() += count;
        }
        for (key, count) in other.failures {
            *self.failures.entry(key).or_default() += count;
        }
        self.max_code_words = self.max_code_words.max(other.max_code_words);
        self.max_registers = self.max_registers.max(other.max_registers);
        self.max_cpi_accounts = self.max_cpi_accounts.max(other.max_cpi_accounts);
        self.max_worst_case_cpis = self.max_worst_case_cpis.max(other.max_worst_case_cpis);
        self.row_program_cpis += other.row_program_cpis;
    }

    fn record(&mut self, compared: Compared) {
        self.compared_runs += usize::from(compared.run);
        self.compared_cpis += compared.cpis;
        self.compared_row_program_cpis += compared.row_program_cpis;
        self.compared_wide_cpis += compared.wide_cpis;
        self.compared_data += compared.data;
        self.compared_flags += compared.flags;
        self.compared_emits += compared.emits;
        self.compared_return_data += usize::from(compared.return_data);
        self.compared_loop_passes += compared.loop_passes;
        self.predicted_failures += usize::from(compared.predicted_failure);
        self.exact_failures += usize::from(compared.exact_failure);
        self.classified_failures += usize::from(compared.classified_failure);
        self.compared_group_values += compared.group_values;
        self.compared_group_runs += usize::from(compared.group_values > 0);
    }
}

struct Floor {
    what: &'static str,
    normal: usize,
    limits: usize,
    count: fn(&Stats) -> usize,
}

const FLOORS: [Floor; 10] = [
    Floor {
        what: "successful runs the model compared",
        normal: 50,
        limits: 30,
        count: |s| s.compared_runs,
    },
    Floor {
        what: "CPIs compared by program and accounts",
        normal: 60,
        limits: 150,
        count: |s| s.compared_cpis,
    },
    Floor {
        what: "CPIs compared byte for byte",
        normal: 50,
        limits: 120,
        count: |s| s.compared_data,
    },
    Floor {
        what: "probe calls whose received flags were compared",
        normal: 30,
        limits: 100,
        count: |s| s.compared_flags,
    },
    Floor {
        what: "EMIT lines compared byte for byte",
        normal: 40,
        limits: 60,
        count: |s| s.compared_emits,
    },
    Floor {
        what: "return data compared byte for byte",
        normal: 5,
        limits: 3,
        count: |s| s.compared_return_data,
    },
    Floor {
        what: "loop passes on compared runs",
        normal: 40,
        limits: 150,
        count: |s| s.compared_loop_passes,
    },
    Floor {
        what: "failures the model predicted",
        normal: 80,
        limits: 80,
        count: |s| s.predicted_failures,
    },
    Floor {
        what: "predicted failures the run matched exactly",
        normal: 30,
        limits: 20,
        count: |s| s.exact_failures,
    },
    Floor {
        what: "failed runs whose Ballista code was classified",
        normal: 80,
        limits: 80,
        count: |s| s.classified_failures,
    },
];

const FLOOR_MIN_CASES: usize = 1_000;

fn run_seed(harness: &Harness, config: &Config, seed: u64) -> SeedResult {
    harness.reset();
    let world = super::harness::world();
    let mut source = SplitMix64::new(seed);
    let mut gen = Gen::new(&mut source);
    let plan = generate_template_with(&mut gen, &world, config);
    let mut stats = Stats {
        cases: 1,
        fallbacks: usize::from(plan.fell_back),
        ..Stats::default()
    };
    if let Ok(program) = ProgramView::parse(&plan.bytes) {
        stats.max_code_words = program.code.len();
        stats.max_registers = program.header.regs_w64()
            + program.header.regs_w128()
            + program.header.regs_pk()
            + program.header.regs_bytes();
        stats.max_cpi_accounts = program
            .cpis
            .iter()
            .map(|cpi| cpi.account_len as usize)
            .max()
            .unwrap_or(0);
        stats.max_worst_case_cpis = program
            .verify(&BALLISTA_ID.to_bytes(), 0, None)
            .map(|manifest| manifest.max_expanded_cpis as usize)
            .unwrap_or(0);
        stats.row_program_cpis = program
            .cpis
            .iter()
            .filter(|cpi| cpi.program_account & ITERATION_ACCOUNT_BIT != 0)
            .count();
        let mut pc = 0;
        let mut group_ops = 0;
        while pc < program.code.len() {
            let w0 = u32::from_le_bytes(program.code[pc]);
            let op = (w0 & 0xFF) as u8;
            let sub = ((w0 >> 8) & 0xFF) as u8;
            if op == OP_GUARD_SIGNER_GROUP || (op == OP_ACCOUNT_META && sub == META_GROUP_LEN) {
                group_ops += 1;
            }
            pc += instruction_word_len(w0).unwrap_or(1);
        }
        stats.group_opcodes = group_ops;
        stats.group_templates = usize::from(group_ops > 0);
    }

    let creator = Pubkey::new_from_array([0x11; 32]);
    let template_id = 1u16;
    let (template, finalized) = match harness.upload(&creator, template_id, &plan.bytes) {
        Ok(uploaded) => uploaded,
        Err(error) => {
            return SeedResult {
                hard: vec![format!(
                    "seed {seed}: a generated template failed to upload: {error}"
                )],
                stats,
            };
        }
    };

    let scenario = generate_scenario(&mut gen, &world, &plan, template.to_bytes());

    let inputs = invariants::decode_inputs(&plan, &scenario);
    let outcome = harness.run(&scenario, &template, &finalized);
    let report = invariants::check(
        harness, &world, &plan, &scenario, &template, &finalized, &inputs, &outcome,
    );

    let succeeded = outcome.result.program_result.is_ok();
    let code = match &outcome.result.program_result {
        TransactionProgramResult::Failure(_, ProgramError::Custom(code)) => Some(*code),
        _ => None,
    };
    let kind = code.map(|code| code & 0xffff);
    if !succeeded {
        let raiser = super::harness::log_trace(&outcome)
            .first_failure
            .map(|(program, _, _)| program_name(&world, &program))
            .unwrap_or("?");
        let error = match &outcome.result.program_result {
            TransactionProgramResult::Failure(_, ProgramError::Custom(code))
                if (6000..=6200).contains(&(code & 0xffff)) =>
            {
                format!("{}", code & 0xffff)
            }
            TransactionProgramResult::Failure(_, ProgramError::Custom(code))
                if code & !0xff == ballista_fuzz_gen::template::probe::FAIL_BASE =>
            {
                "FAIL op".to_string()
            }
            TransactionProgramResult::Failure(_, error) => format!("{error:?}"),
            TransactionProgramResult::UnknownError(_, error) => format!("{error:?}"),
            TransactionProgramResult::Success => unreachable!(),
        };
        stats.failures.insert(format!("{raiser}: {error}"), 1);
    }
    stats.succeeded = usize::from(succeeded);
    stats.failed = usize::from(!succeeded);
    stats.ballista_codes = usize::from(kind.is_some_and(|kind| (6000..=6137).contains(&kind)));
    stats.runs_with_cpis = usize::from(!super::harness::captured_cpis(&outcome).is_empty());
    stats.record(report.compared);
    if let Some(reason) = report.skipped {
        stats.skipped.insert(reason, 1);
    }
    if let (Some(code), Some(kind)) = (code, kind) {
        if (6000..=6033).contains(&kind) && !matches!(kind, 6000..=6010 | 6012 | 6023 | 6031..=6033)
        {
            let opcode = ProgramView::parse(&plan.bytes).ok().and_then(|program| {
                program
                    .code
                    .get((code >> 16) as usize)
                    .map(|w| (u32::from_le_bytes(*w) & 0xFF) as u8)
            });
            stats
                .in_run_failures
                .insert(format!("kind={kind} op={opcode:?}"), 1);
        }
    }
    let hard = report
        .hard
        .into_iter()
        .map(|message| format!("seed {seed}: {message}"))
        .collect();
    SeedResult { hard, stats }
}

fn program_name(world: &ballista_fuzz_gen::template::World, address: &Pubkey) -> &'static str {
    use ballista_fuzz_gen::template::{Program, ALL_PROGRAMS};
    let program = ALL_PROGRAMS
        .into_iter()
        .find(|&program| Pubkey::new_from_array(world.program(program)) == *address);
    match program {
        Some(Program::Ballista) => "ballista",
        Some(Program::Probe | Program::ProbeCopy) => "probe",
        Some(Program::System) => "system",
        Some(Program::Token) => "token",
        None => "other",
    }
}

#[test]
fn fuzz_executor_differential() {
    assert_eq!(super::harness::BALLISTA_ID, BALLISTA_ID);
    let harness = Harness::new();
    assert!(
        harness.has_probe,
        "the probe program is not built; build it with\n  cargo build-sbf --manifest-path fuzz-executor/probe/Cargo.toml"
    );
    let limits = limits_mode();
    let config = if limits {
        Config::limits()
    } else {
        Config::default()
    };

    if let Ok(seed) = std::env::var("FV_SEED") {
        let seed: u64 = seed.parse().expect("FV_SEED must be a number");
        let result = run_seed(&harness, &config, seed);
        let s = &result.stats;
        eprintln!(
            "seed {seed}: succeeded={} compared run={} cpis={} data={} flags={} return_data={} loop_passes={} \
             group_values={} predicted_failure={} classified_failure={} skipped={:?} in_run={:?}",
            s.succeeded,
            s.compared_runs,
            s.compared_cpis,
            s.compared_data,
            s.compared_flags,
            s.compared_return_data,
            s.compared_loop_passes,
            s.compared_group_values,
            s.predicted_failures,
            s.classified_failures,
            s.skipped,
            s.in_run_failures
        );
        assert!(
            result.hard.is_empty(),
            "findings:\n{}",
            result.hard.join("\n")
        );
        return;
    }

    let cases = env_u64("FV_CASES", 1500);
    let start = env_u64("FV_START", 0);
    let mut hard = Vec::new();
    let mut stats = Stats::default();
    for offset in 0..cases {
        let seed = start.wrapping_add(offset);
        let result = run_seed(&harness, &config, seed);
        stats.add(result.stats);
        hard.extend(result.hard);
        if hard.len() > 40 {
            break;
        }
    }

    let mode = if limits { "limits" } else { "normal" };
    let features = if std::env::var("BALLISTA_MAINNET_FEATURES").as_deref() == Ok("1") {
        "mainnet"
    } else {
        "all"
    };
    eprintln!(
        "ran {} cases from seed {start} ({mode} templates, {features} features); {} generator fallbacks",
        stats.cases, stats.fallbacks
    );
    eprintln!(
        "outcomes: {} succeeded, {} failed ({} with a Ballista code); {} runs made CPIs",
        stats.succeeded, stats.failed, stats.ballista_codes, stats.runs_with_cpis,
    );
    eprintln!(
        "compared: {} runs, {} CPIs ({} into row-account programs, {} with 16+ accounts), {} CPI data, {} probe flag sets, \
         {} EMIT lines, {} return data, {} loop passes; {} predicted failures ({} matched exactly); {} failures classified",
        stats.compared_runs,
        stats.compared_cpis,
        stats.compared_row_program_cpis,
        stats.compared_wide_cpis,
        stats.compared_data,
        stats.compared_flags,
        stats.compared_emits,
        stats.compared_return_data,
        stats.compared_loop_passes,
        stats.predicted_failures,
        stats.exact_failures,
        stats.classified_failures,
    );
    eprintln!(
        "account groups: {} templates hold {} group opcodes; the model evaluated {} on {} compared runs",
        stats.group_templates, stats.group_opcodes, stats.compared_group_values, stats.compared_group_runs,
    );
    eprintln!(
        "largest template: {} code words, {} total registers, {} accounts in one CPI, {} worst-case CPIs; {} CPIs into row-account programs",
        stats.max_code_words, stats.max_registers, stats.max_cpi_accounts, stats.max_worst_case_cpis, stats.row_program_cpis
    );
    for (reason, count) in &stats.skipped {
        eprintln!("model skipped a successful run ({reason}): {count}");
    }
    for (key, count) in &stats.failures {
        eprintln!("failure {key}: {count}");
    }
    for (key, count) in &stats.in_run_failures {
        eprintln!("in-run failure {key}: {count}");
    }
    assert!(
        hard.is_empty(),
        "findings (replay with FV_SEED=<n>, and FV_LIMITS=1 if set):\n{}",
        hard.join("\n")
    );

    if stats.cases < FLOOR_MIN_CASES {
        eprintln!(
            "note: {} cases is under {FLOOR_MIN_CASES}; the comparison floors were not checked",
            stats.cases
        );
        return;
    }
    let mut short = Vec::new();
    for floor in &FLOORS {
        let per_thousand = if limits { floor.limits } else { floor.normal };
        if per_thousand == 0 {
            continue;
        }
        let needed = per_thousand * stats.cases / 1000;
        let got = (floor.count)(&stats);
        eprintln!("floor: {} {got} (needs {needed})", floor.what);
        if got < needed {
            short.push(format!(
                "{}: {got}, under the floor of {needed} ({per_thousand} per 1,000 cases)",
                floor.what
            ));
        }
    }
    assert!(
        short.is_empty(),
        "the oracles compared too little:\n{}",
        short.join("\n")
    );
}
