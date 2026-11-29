//! Invariants checked on every run outcome, and the reference-model comparison for BVM2.

use std::collections::{HashMap, HashSet};

use ballista_common::kernel::instruction_word_len;
use ballista_common::template::*;
use ballista_fuzz_gen::model::{
    self, Accounts, CpiData, ExpectedMeta, InputVal, Prediction, RunContext,
};
use ballista_fuzz_gen::scenario::{Kind, Scenario};
use ballista_fuzz_gen::template::{probe, Program, TemplatePlan, World, ALL_PROGRAMS};
use mollusk_svm::result::types::{TransactionProgramResult, TransactionResult};
use solana_account::Account;
use solana_instruction::error::InstructionError;
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

use super::harness::{
    captured_cpis, log_trace, program_pubkey, Harness, LogTrace, RunOutcome, BALLISTA_ID,
    PROBE_COPY_ID, PROBE_ID,
};

#[derive(Debug, Default)]
pub struct Report {
    pub hard: Vec<String>,
    pub compared: Compared,
    pub skipped: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Compared {
    pub run: bool,
    pub cpis: usize,
    pub row_program_cpis: usize,
    pub wide_cpis: usize,
    pub data: usize,
    pub flags: usize,
    pub emits: usize,
    pub return_data: bool,
    pub loop_passes: usize,
    pub predicted_failure: bool,
    pub exact_failure: bool,
    pub classified_failure: bool,
    pub group_values: usize,
}

impl Report {
    fn hard(&mut self, message: impl Into<String>) {
        self.hard.push(message.into());
    }
}

#[allow(clippy::too_many_arguments)]
pub fn check(
    harness: &Harness,
    world: &World,
    plan: &TemplatePlan,
    scenario: &Scenario,
    template: &Pubkey,
    finalized_before: &Account,
    inputs: &[InputVal],
    outcome: &RunOutcome,
) -> Report {
    let mut report = Report::default();
    let result = &outcome.result;
    let trace = log_trace(outcome);

    classify(result, &mut report);
    ballista_enforcement_error(outcome, &trace, &mut report);
    structural_failure(plan, outcome, &trace, &mut report);

    let succeeded = result.program_result.is_ok();

    if let Some(after) = result_account(result, template) {
        if after.data != finalized_before.data {
            report.hard(format!(
                "finalized template data changed: {} bytes -> {}",
                finalized_before.data.len(),
                after.data.len()
            ));
        }
        if after.owner != finalized_before.owner {
            report.hard(format!(
                "finalized template owner changed to {}",
                after.owner
            ));
        }
    }

    if succeeded {
        lamports_conserved(outcome, &mut report);
        readonly_unchanged(outcome, &mut report);
        output_rules(plan, scenario, template, outcome, &mut report);
        account_set_and_programs(world, scenario, template, outcome, &mut report);
    }
    reference_model(
        harness,
        world,
        plan,
        scenario,
        template,
        inputs,
        outcome,
        &trace,
        &mut report,
    );

    report
}

fn classify(result: &TransactionResult, report: &mut Report) {
    match &result.program_result {
        TransactionProgramResult::Success => {}
        TransactionProgramResult::Failure(_, _) => {}
        TransactionProgramResult::UnknownError(index, error) => {
            if matches!(error, InstructionError::ProgramFailedToComplete) {
                report.hard(format!(
                    "instruction {index} aborted (ProgramFailedToComplete): a panic or access violation"
                ));
            } else if !acceptable_instruction_error(error) {
                report.hard(format!(
                    "instruction {index} failed with an undocumented error: {error:?}"
                ));
            }
        }
    }
}

fn acceptable_instruction_error(error: &InstructionError) -> bool {
    use InstructionError::*;
    matches!(
        error,
        Custom(_)
            | MissingRequiredSignature
            | MissingAccount
            | PrivilegeEscalation
            | ReadonlyLamportChange
            | ReadonlyDataModified
            | ExternalAccountLamportSpend
            | ExternalAccountDataModified
            | AccountDataSizeChanged
            | AccountDataTooSmall
            | AccountBorrowFailed
            | AccountBorrowOutstanding
            | ReentrancyNotAllowed
            | UnsupportedProgramId
            | UnsupportedSysvar
            | IllegalOwner
            | ComputationalBudgetExceeded
            | MaxAccountsDataAllocationsExceeded
            | MaxInstructionTraceLengthExceeded
            | CallDepth
            | Immutable
            | InvalidRealloc
            | ExecutableDataModified
            | ExecutableLamportChange
            | AccountNotRentExempt
            | InvalidAccountOwner
            | UnbalancedInstruction
            | InvalidError
    )
}

fn ballista_enforcement_error(outcome: &RunOutcome, trace: &LogTrace, report: &mut Report) {
    use InstructionError::*;
    let TransactionProgramResult::UnknownError(index, error) = &outcome.result.program_result
    else {
        return;
    };
    let enforcement = matches!(
        error,
        PrivilegeEscalation
            | ReadonlyDataModified
            | ReadonlyLamportChange
            | ExternalAccountDataModified
            | ExternalAccountLamportSpend
            | ExecutableDataModified
            | ExecutableLamportChange
            | UnbalancedInstruction
    );
    if !enforcement || *index != outcome.top_index {
        return;
    }
    if let Some((program, height, message)) = &trace.first_failure {
        if *program == BALLISTA_ID {
            report.hard(format!(
                "Ballista itself raised {error:?} (stack height {height}): {message}"
            ));
        }
    }
}

/// P40 for BVM2: a verified template never fails with a structural error:
/// - `6002` (`InvalidTemplateProgram`), `6013` (`InvalidRegister`), `6014` (`TypeMismatch`),
///   `6019` (`CpiDataTooLarge`) are ALWAYS structural (note `bool` decode errors are now `6015`
///   `InvalidBoolData`, cleanly separated from `TypeMismatch`!).
/// - `6011` (`InvalidRuntimeAccount`) is structural unless the failing instruction is a
///   dynamic-offset `OP_READ_ACCOUNT`, or a fixed-offset `OP_READ_ACCOUNT` after a CPI could
///   have shrunk the account.
fn structural(program: &ProgramView, kind: u32, pc: usize, made_cpi: bool) -> bool {
    let word = program.code.get(pc).map(|w| u32::from_le_bytes(*w));
    match kind {
        6002 | 6013 | 6014 | 6019 => true,
        6011 => match word {
            Some(w0) if (w0 & 0xFF) as u8 == OP_READ_ACCOUNT => {
                let sub = ((w0 >> 8) & 0xFF) as u8;
                let dynamic = (sub & (READ_FLAG_DYN_OFFSET | READ_FLAG_DYN_LEN)) != 0;
                !dynamic && !made_cpi
            }
            Some(_) => true,
            None => false,
        },
        _ => false,
    }
}

fn is_pre_execution_kind(kind: u32) -> bool {
    matches!(kind, 6000 | 6001 | 6003..=6010 | 6012 | 6031 | 6032 | 6033)
}

fn structural_failure(
    plan: &TemplatePlan,
    outcome: &RunOutcome,
    trace: &LogTrace,
    report: &mut Report,
) {
    let TransactionProgramResult::Failure(index, ProgramError::Custom(raw)) =
        &outcome.result.program_result
    else {
        return;
    };
    let (kind, context) = (raw & 0xffff, (raw >> 16) as usize);
    if *index != outcome.top_index || !(6000..=6033).contains(&kind) {
        return;
    }
    if is_pre_execution_kind(kind) {
        return;
    }
    // `6023` (`AccountConstraintFailed`) before execution carries account index; in execution
    // (`OP_REVALIDATE_ACCOUNT`) it also carries account index or pc. Never structural.
    if kind == 6023 {
        return;
    }
    report.compared.classified_failure = true;
    let Ok(program) = ProgramView::parse(&plan.bytes) else {
        return;
    };
    if structural(&program, kind, context, trace.made_cpi) {
        let opcode = program
            .code
            .get(context)
            .map(|w| (u32::from_le_bytes(*w) & 0xFF) as u8);
        report.hard(format!(
            "a verified template failed with structural error {kind} at pc {context} (opcode {opcode:?}, made a CPI: {})",
            trace.made_cpi
        ));
    }
}

fn result_account<'a>(result: &'a TransactionResult, key: &Pubkey) -> Option<&'a Account> {
    result
        .resulting_accounts
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, account)| account)
}

fn lamports_conserved(outcome: &RunOutcome, report: &mut Report) {
    let mut before: u128 = 0;
    let mut after: u128 = 0;
    for (key, account) in &outcome.result.resulting_accounts {
        if let Some(pre) = outcome.before_accounts.get(key) {
            before += pre.lamports as u128;
            after += account.lamports as u128;
        }
    }
    if before != after {
        report.hard(format!("lamports not conserved: {before} -> {after}"));
    }
}

fn readonly_unchanged(outcome: &RunOutcome, report: &mut Report) {
    let Some(message) = &outcome.result.message else {
        return;
    };
    let keys = message.account_keys();
    for (index, key) in keys.iter().enumerate() {
        if message.is_writable(index) {
            continue;
        }
        let (Some(before), Some(after)) = (
            outcome.before_accounts.get(key),
            result_account(&outcome.result, key),
        ) else {
            continue;
        };
        if before.lamports != after.lamports
            || before.data != after.data
            || before.owner != after.owner
            || before.executable != after.executable
        {
            report.hard(format!("read-only account {key} changed"));
        }
    }
}

fn account_set_and_programs(
    world: &World,
    scenario: &Scenario,
    template: &Pubkey,
    outcome: &RunOutcome,
    report: &mut Report,
) {
    let mut allowed: HashSet<Pubkey> = scenario
        .slots
        .iter()
        .map(|&index| Pubkey::new_from_array(scenario.pool[index].address))
        .collect();
    allowed.insert(*template);
    let programs: HashSet<Pubkey> = ALL_PROGRAMS
        .iter()
        .map(|&program| program_pubkey(world, program))
        .collect();

    for cpi in captured_cpis(outcome) {
        if !programs.contains(&cpi.program) {
            report.hard(format!("run called an undeclared program {}", cpi.program));
        }
        for account in &cpi.accounts {
            if !allowed.contains(account) {
                report.hard(format!("run passed an account it never received: {account}"));
            }
        }
    }
}

struct ScenarioAccounts<'a> {
    scenario: &'a Scenario,
    dirty: HashSet<[u8; 32]>,
    writable: Vec<bool>,
}

impl<'a> ScenarioAccounts<'a> {
    fn new(scenario: &'a Scenario, outcome: &RunOutcome) -> Self {
        let mut dirty = HashSet::new();
        for extra in &scenario.before {
            if extra.data.first().is_some_and(|&op| op != probe::NOOP) {
                for &index in extra.accounts.iter().take(2) {
                    dirty.insert(scenario.pool[index].address);
                }
            }
        }
        let writable = ballista_writable(scenario, outcome);
        Self {
            scenario,
            dirty,
            writable,
        }
    }

    fn unknown(&self, index: usize) -> bool {
        self.scenario
            .slots
            .get(index)
            .map(|&i| {
                matches!(self.scenario.pool[i].kind, Kind::Template | Kind::Sysvar)
                    || self.dirty.contains(&self.scenario.pool[i].address)
            })
            .unwrap_or(false)
    }
}

fn ballista_writable(scenario: &Scenario, outcome: &RunOutcome) -> Vec<bool> {
    let pool = |index: usize| &scenario.pool[index];
    let policy = match (outcome.wrapped, scenario.wrap) {
        (true, Some(policy)) => policy,
        _ => {
            return scenario
                .slots
                .iter()
                .map(|&index| pool(index).writable)
                .collect()
        }
    };
    let forwarded: Vec<usize> = std::iter::once(scenario.template)
        .chain(scenario.slots.iter().copied())
        .collect();
    let mut by_address: HashMap<[u8; 32], bool> = HashMap::new();
    for (position, &index) in forwarded.iter().enumerate() {
        let demoted = position < 8 && policy & (1 << position) != 0;
        *by_address.entry(pool(index).address).or_default() |= pool(index).writable && !demoted;
    }
    scenario
        .slots
        .iter()
        .map(|&index| by_address[&pool(index).address])
        .collect()
}

impl Accounts for ScenarioAccounts<'_> {
    fn key(&self, index: usize) -> Option<[u8; 32]> {
        self.scenario
            .slots
            .get(index)
            .map(|&i| self.scenario.pool[i].address)
    }
    fn owner(&self, index: usize) -> Option<[u8; 32]> {
        let &i = self.scenario.slots.get(index)?;
        if matches!(self.scenario.pool[i].kind, Kind::Sysvar) {
            return None;
        }
        Some(self.scenario.pool[i].owner)
    }
    fn lamports(&self, index: usize) -> Option<u64> {
        if self.unknown(index) {
            return None;
        }
        self.scenario
            .slots
            .get(index)
            .map(|&i| self.scenario.pool[i].lamports)
    }
    fn data(&self, index: usize) -> Option<&[u8]> {
        if self.unknown(index) {
            return None;
        }
        self.scenario
            .slots
            .get(index)
            .map(|&i| self.scenario.pool[i].data.as_slice())
    }
    fn is_signer(&self, index: usize) -> Option<bool> {
        self.scenario
            .slots
            .get(index)
            .map(|&i| self.scenario.pool[i].signer)
    }
    fn is_writable(&self, index: usize) -> Option<bool> {
        self.writable.get(index).copied()
    }
    fn executable(&self, index: usize) -> Option<bool> {
        self.scenario
            .slots
            .get(index)
            .map(|&i| self.scenario.pool[i].executable)
    }
    fn count(&self) -> usize {
        self.scenario.slots.len()
    }
}

fn received_flags(metas: &[ExpectedMeta]) -> Vec<u8> {
    let mut merged: HashMap<[u8; 32], u8> = HashMap::new();
    for meta in metas {
        *merged.entry(meta.address).or_default() |=
            u8::from(meta.signer) | 2 * u8::from(meta.writable);
    }
    metas.iter().map(|meta| merged[&meta.address]).collect()
}

#[allow(clippy::too_many_arguments)]
fn reference_model(
    harness: &Harness,
    world: &World,
    plan: &TemplatePlan,
    scenario: &Scenario,
    template: &Pubkey,
    inputs: &[InputVal],
    outcome: &RunOutcome,
    trace: &LogTrace,
    report: &mut Report,
) {
    let succeeded = outcome.result.program_result.is_ok();
    let skip = |report: &mut Report, reason: &str| {
        if succeeded {
            report.skipped = Some(reason.to_string());
        }
    };
    if !harness.has_probe {
        return skip(report, "no probe");
    }
    if scenario.mutation.is_some() {
        return skip(report, "mutation");
    }
    let Ok(program) = ProgramView::parse(&plan.bytes) else {
        return skip(report, "unparsable");
    };
    if std::env::var("FV_DUMP").is_ok() {
        eprintln!(
            "dump: iterations={} groups={:?} fixed={} rows={} inputs={:?}",
            scenario.iterations,
            scenario.group_lengths,
            plan.fixed.len(),
            plan.row.len(),
            inputs
        );
        let mut pc = 0;
        while pc < program.code.len() {
            let w0 = u32::from_le_bytes(program.code[pc]);
            let op = (w0 & 0xFF) as u8;
            let len = instruction_word_len(w0).unwrap_or(1);
            eprintln!("  [{pc}] op={op} words={:02x?}", &program.code[pc..pc + len]);
            pc += len;
        }
    }
    let accounts = ScenarioAccounts::new(scenario, outcome);
    let context = RunContext {
        inputs,
        iterations: scenario.iterations,
        group_lengths: &scenario.group_lengths,
        clock_slot: super::harness::CLOCK_SLOT,
        clock_timestamp: super::harness::CLOCK_TIMESTAMP,
        clock_epoch: super::harness::CLOCK_EPOCH,
        template_address: Some(template.to_bytes()),
    };
    let prediction = model::predict(&program, &accounts, &context);
    let executing = match &outcome.result.program_result {
        TransactionProgramResult::Failure(index, ProgramError::Custom(raw))
            if *index == outcome.top_index =>
        {
            let kind = raw & 0xffff;
            ((6000..=6033).contains(&kind) && !is_pre_execution_kind(kind))
                .then_some((kind, (raw >> 16) as usize))
        }
        _ => None,
    };
    let (expected, emits, return_data, loop_passes, group_values) = match prediction {
        Prediction::Calls { exact, .. } if !succeeded => {
            if let (true, Some((kind, pc))) = (exact, executing) {
                // `AccountConstraintFailed` (6023) before execution is outside the model.
                if kind != 6023 {
                    report.hard(format!(
                        "the model ran the template on known values without a call or a failure, but the run failed with {kind} at pc {pc}"
                    ));
                }
            }
            return;
        }
        Prediction::Calls {
            cpis,
            emits,
            return_data,
            loop_passes,
            group_values,
            ..
        } => (cpis, emits, return_data, loop_passes, group_values),
        Prediction::Indeterminate(reason) => return skip(report, reason),
        Prediction::Fails(failure) => {
            if succeeded {
                report.hard(format!(
                    "the model predicted a failure ({}, {} at context {}) but the run succeeded",
                    failure.reason, failure.kind, failure.context
                ));
                return;
            }
            report.compared.predicted_failure = true;
            if let (true, Some((kind, ctx))) = (failure.exact, executing) {
                if kind == 6023 && failure.kind != 6023 {
                    // Pre-execution account validation failed before reaching execution.
                    return;
                }
                if (kind, ctx) == (failure.kind, failure.context) {
                    report.compared.exact_failure = true;
                    report.compared.group_values = failure.group_values;
                } else {
                    report.hard(format!(
                        "the run failed with {kind} at ctx {ctx}, but the model predicted {} at ctx {} ({})",
                        failure.kind, failure.context, failure.reason
                    ));
                }
            }
            return;
        }
    };
    let captured = captured_cpis(outcome);
    if captured.len() != expected.len() {
        let captured_programs: Vec<_> = captured
            .iter()
            .map(|cpi| program_of(world, &cpi.program))
            .collect();
        report.hard(format!(
            "CPI count: model {} vs run {} (iterations={}, calls={:?}, captured={:?})",
            expected.len(),
            captured.len(),
            scenario.iterations,
            plan.calls,
            captured_programs,
        ));
        return;
    }
    let mut probe_calls = trace.probe_flags.iter();
    for (index, (want, got)) in expected.iter().zip(&captured).enumerate() {
        let want_program = Pubkey::new_from_array(want.program);
        if want_program != got.program {
            report.hard(format!(
                "CPI {index} program: model {want_program} vs run {}",
                got.program
            ));
            continue;
        }
        let want_accounts: Vec<Pubkey> = want
            .accounts
            .iter()
            .map(|meta| Pubkey::new_from_array(meta.address))
            .collect();
        if want_accounts != got.accounts {
            report.hard(format!(
                "CPI {index} accounts: model {want_accounts:?} vs run {:?}",
                got.accounts
            ));
            continue;
        }
        if let CpiData::Concrete(data) = &want.data {
            if data != &got.data {
                report.hard(format!(
                    "CPI {index} data: model {:02x?} vs run {:02x?}",
                    data, got.data
                ));
            }
            report.compared.data += 1;
        }
        if got.program == PROBE_ID || got.program == PROBE_COPY_ID {
            let want_flags = received_flags(&want.accounts);
            match probe_calls.next() {
                Some(flags) if *flags == want_flags => report.compared.flags += 1,
                Some(flags) => report.hard(format!(
                    "CPI {index} flags (bit 0 signer, bit 1 writable): model {want_flags:?} vs probe received {flags:?}"
                )),
                None => report.hard(format!("CPI {index} to the probe logged no flags")),
            }
        }
        report.compared.cpis += 1;
        report.compared.row_program_cpis += usize::from(want.row_program);
        report.compared.wide_cpis += usize::from(want.accounts.len() >= 16);
    }
    // Every 2-slice EMIT line (origin = template_address, payload = bytes), in order.
    let (lines, _) = run_data_lines(outcome);
    let logged: Vec<&Vec<u8>> = lines
        .iter()
        .filter_map(|slices| match slices.as_slice() {
            [origin, payload] if origin.as_slice() == template.as_ref() => Some(payload),
            _ => None,
        })
        .collect();
    if logged.len() != emits.len() {
        report.hard(format!(
            "EMIT count: model {} vs run {}",
            emits.len(),
            logged.len()
        ));
    } else {
        for (index, (want, got)) in emits.iter().zip(logged).enumerate() {
            if let CpiData::Concrete(bytes) = want {
                if bytes != got {
                    report.hard(format!("EMIT {index}: model {bytes:02x?} vs run {got:02x?}"));
                }
                report.compared.emits += 1;
            }
        }
    }
    if plan.sets_return_data && scenario.after.is_empty() && !outcome.wrapped {
        if let CpiData::Concrete(bytes) = return_data {
            if bytes != outcome.result.return_data {
                report.hard(format!(
                    "return data: model {:02x?} vs run {:02x?}",
                    bytes, outcome.result.return_data
                ));
            }
            report.compared.return_data = true;
        }
    }
    report.compared.run = true;
    report.compared.loop_passes = loop_passes;
    report.compared.group_values = group_values;
}

/// BVM2 output rules:
/// - Every `OP_EMIT` line has 2 base64 slices: `[template_address (32B), payload (<= 1024B)]`
///   where payload starts with one of the template's literal tags (never `BEV`).
/// - If `PROGRAM_FLAG_EMIT_EVENT` is set, exactly one 1-slice 48-byte `BEV2` event is logged
///   last, naming `version = 2`, `origin = 0`, `iterations`, and `template_address` at `16..48`.
fn output_rules(
    plan: &TemplatePlan,
    scenario: &Scenario,
    template: &Pubkey,
    outcome: &RunOutcome,
    report: &mut Report,
) {
    let (lines, malformed) = run_data_lines(outcome);
    for problem in malformed {
        report.hard(problem);
    }

    let events: Vec<&Vec<u8>> = lines
        .iter()
        .filter_map(|slices| {
            if slices.len() == 1 && slices[0].starts_with(b"BEV") {
                Some(&slices[0])
            } else {
                None
            }
        })
        .collect();
    if plan.emits_event {
        if events.len() != 1 {
            report.hard(format!(
                "a successful run of an event template logged {} run events",
                events.len()
            ));
        } else {
            let event = events[0];
            if lines.last().and_then(|s| s.first()) != Some(event)
                || lines.last().map(|s| s.len()) != Some(1)
            {
                report.hard("the run event is not the run's last Program data line".to_string());
            }
            // Skip `[IX_RUN, run_flags]` (2 bytes) before group lengths.
            let groups: usize = scenario
                .run_data
                .get(2..2 + plan.groups)
                .map_or(0, |lengths| lengths.iter().map(|&n| n as usize).sum());
            let rows = scenario
                .slots
                .len()
                .saturating_sub(plan.fixed.len())
                .saturating_sub(groups);
            let actual = if plan.row.is_empty() {
                0
            } else {
                rows / plan.row.len()
            };
            let iterations = u8::try_from(actual).unwrap_or(u8::MAX);
            if event.len() != 48
                || &event[..4] != b"BEV2"
                || event[4] != ballista_common::template::TEMPLATE_PROGRAM_VERSION
                || event[5] != 0
                || event[6] != iterations
                || event[16..] != template.to_bytes()
            {
                report.hard(format!(
                    "malformed BEV2 event {:02x?} (expected rows {iterations}, template {:02x?}, len {})",
                    event,
                    &template.to_bytes()[..4],
                    event.len(),
                ));
            }
        }
    } else if !events.is_empty() {
        report.hard(format!(
            "a template without the event flag logged {} BEV lines",
            events.len()
        ));
    }

    for slices in &lines {
        if slices.len() == 1 && slices[0].starts_with(b"BEV") {
            continue;
        }
        if slices.len() != 2 {
            report.hard(format!(
                "non-event Program data line has {} slices, expected 2 (origin + payload)",
                slices.len()
            ));
            continue;
        }
        if slices[0] != template.as_ref() {
            report.hard(format!(
                "OP_EMIT origin slice {:02x?} != template {:02x?}",
                &slices[0][..slices[0].len().min(8)],
                &template.to_bytes()[..8]
            ));
        }
        let bytes = &slices[1];
        if bytes.len() > ballista_common::template::MAX_RETURN_DATA_LEN {
            report.hard(format!("an emit of {} bytes exceeds 1,024", bytes.len()));
        }
        if !plan.emit_tags.iter().any(|tag| bytes.starts_with(tag)) {
            report.hard(format!(
                "an emit {:02x?} starts with none of the template's tags",
                &bytes[..bytes.len().min(8)]
            ));
        }
    }
    if outcome.result.return_data.len() > ballista_common::template::MAX_RETURN_DATA_LEN {
        report.hard(format!(
            "return data of {} bytes exceeds 1,024",
            outcome.result.return_data.len()
        ));
    }
}

/// The run's own `Program data:` lines, decoded as vectors of slices (1 slice for `BEV2`, 2 slices
/// for `OP_EMIT`), in order.
fn run_data_lines(outcome: &RunOutcome) -> (Vec<Vec<Vec<u8>>>, Vec<String>) {
    use base64::Engine as _;
    let run_height = outcome.ballista_cpi_height - 1;
    let ballista = super::harness::BALLISTA_ID.to_string();
    let mut stack: Vec<(String, u32)> = Vec::new();
    let mut lines: Vec<Vec<Vec<u8>>> = Vec::new();
    let mut malformed = Vec::new();
    for line in &outcome.logs {
        if let Some(fields) = line.strip_prefix("Program data: ") {
            let innermost_is_run = stack
                .last()
                .is_some_and(|(id, height)| *id == ballista && *height == run_height);
            if innermost_is_run {
                let mut decoded_slices = Vec::new();
                for part in fields.split(' ') {
                    match base64::engine::general_purpose::STANDARD.decode(part) {
                        Ok(bytes) => decoded_slices.push(bytes),
                        Err(_) => {
                            malformed.push("a run's Program data slice is not base64".to_string())
                        }
                    }
                }
                lines.push(decoded_slices);
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("Program ") else {
            continue;
        };
        let Some((id, tail)) = rest.split_once(' ') else {
            continue;
        };
        if let Some(height) = tail
            .strip_prefix("invoke [")
            .and_then(|t| t.strip_suffix(']'))
        {
            stack.push((id.to_string(), height.parse().unwrap_or(0)));
        } else if tail == "success" || tail.starts_with("failed") {
            stack.pop();
        }
    }
    (lines, malformed)
}

/// Decodes a scenario's run inputs into the model's `InputVal` slice.
pub fn decode_inputs(plan: &TemplatePlan, scenario: &Scenario) -> Vec<InputVal> {
    let mut cursor = plan.groups;
    // Skip `[IX_RUN, run_flags]` (2 bytes).
    let Some(data) = scenario.run_data.get(2..) else {
        return Vec::new();
    };
    let mut values = Vec::new();
    let mut read = |descriptors: &[ballista_fuzz_gen::template::Input], cursor: &mut usize| {
        for input in descriptors {
            if let Some(value) = decode_one(input.input_type, data, cursor) {
                values.push(value);
            }
        }
    };
    read(&plan.inputs, &mut cursor);
    for _ in 0..scenario.iterations {
        read(&plan.row_inputs, &mut cursor);
    }
    values
}

fn decode_one(input_type: u8, data: &[u8], cursor: &mut usize) -> Option<InputVal> {
    use ballista_common::template::*;
    let take = |cursor: &mut usize, n: usize| -> Option<&[u8]> {
        let slice = data.get(*cursor..*cursor + n)?;
        *cursor += n;
        Some(slice)
    };
    Some(match input_type {
        INPUT_BOOL => InputVal::Bool(take(cursor, 1)?[0] != 0),
        INPUT_U8 => InputVal::U64(take(cursor, 1)?[0] as u64),
        INPUT_U16 => InputVal::U64(u16::from_le_bytes(take(cursor, 2)?.try_into().ok()?) as u64),
        INPUT_U32 => InputVal::U64(u32::from_le_bytes(take(cursor, 4)?.try_into().ok()?) as u64),
        INPUT_I32 => InputVal::I64(i32::from_le_bytes(take(cursor, 4)?.try_into().ok()?) as i64),
        INPUT_U64 => InputVal::U64(u64::from_le_bytes(take(cursor, 8)?.try_into().ok()?)),
        INPUT_I64 => InputVal::I64(i64::from_le_bytes(take(cursor, 8)?.try_into().ok()?)),
        INPUT_U128 => InputVal::U128(u128::from_le_bytes(take(cursor, 16)?.try_into().ok()?)),
        INPUT_PUBKEY => InputVal::Pubkey(take(cursor, 32)?.try_into().ok()?),
        INPUT_BYTES => {
            let len = u16::from_le_bytes(take(cursor, 2)?.try_into().ok()?) as usize;
            InputVal::Bytes(take(cursor, len)?.to_vec())
        }
        _ => return None,
    })
}

fn program_of(world: &World, address: &Pubkey) -> Option<Program> {
    ALL_PROGRAMS
        .into_iter()
        .find(|&program| program_pubkey(world, program) == *address)
}
