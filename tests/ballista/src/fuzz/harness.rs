//! The Mollusk harness: programs, template upload, scenario execution and CPI capture.

use std::collections::HashMap;

use ballista_common::instruction::encode_create_template;
use ballista_fuzz_gen::scenario::{Kind, Scenario};
use ballista_fuzz_gen::template::{self, Program, World};
use mollusk_svm::program::loader_keys::LOADER_V3;
use mollusk_svm::result::types::TransactionResult;
use mollusk_svm::MolluskContext;
use mollusk_svm_programs_memo::memo;
use mollusk_svm_programs_token::token;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::{pubkey, Pubkey};
use solana_sdk_ids::system_program;

pub const BALLISTA_ID: Pubkey = pubkey!("BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR");
/// The probe program's id in Mollusk. Fixed, so the generator's `World` can name it.
pub const PROBE_ID: Pubkey = pubkey!("6QYQq7JmVu6vjCGkfovra3pBH5zv8o9HiC5uMrEW7PsF");
/// The probe ELF loaded a second time, at the address `World::new` derives (the probe's with its
/// last byte flipped), so a batch's rows can name different programs that accept the same call.
pub const PROBE_COPY_ID: Pubkey = {
    let mut bytes = PROBE_ID.to_bytes();
    bytes[31] ^= 0xff;
    Pubkey::new_from_array(bytes)
};

/// How many accounts the probe forwards when it wraps a run (`MAX_FORWARD` in
/// fuzz-executor/probe/src/lib.rs).
pub const PROBE_MAX_FORWARD: usize = 24;

pub const CLOCK_TIMESTAMP: i64 = 1_800_000_000;
pub const CLOCK_SLOT: u64 = 310_000_000;
pub const CLOCK_EPOCH: u64 = 720;

/// The world the generators share with the harness.
pub fn world() -> World {
    World::new(
        BALLISTA_ID.to_bytes(),
        PROBE_ID.to_bytes(),
        token::ID.to_bytes(),
    )
}

pub struct Harness {
    pub context: MolluskContext<HashMap<Pubkey, Account>>,
    pub has_probe: bool,
    /// Every log line of the current run, unlimited so no `Program data:` line is truncated.
    logger: std::rc::Rc<std::cell::RefCell<solana_svm_log_collector::LogCollector>>,
}

/// One run's result and where to find the run's own cross-program invocations in it.
pub struct RunOutcome {
    pub result: TransactionResult,
    /// Index of the top-level instruction that is, or wraps, the run.
    pub top_index: usize,
    /// Stack height of the invocations the run makes directly: 2 for a top-level run, 3 when the
    /// run is itself nested inside a probe instruction.
    pub ballista_cpi_height: u32,
    /// Every stored account just before the run, so conservation and read-only immutability can
    /// be checked against true pre-run state.
    pub before_accounts: HashMap<Pubkey, Account>,
    /// The run transaction's log lines.
    pub logs: Vec<String>,
    /// Whether the run actually ran wrapped in a probe CPI.
    pub wrapped: bool,
}

/// One cross-program invocation the run made, decoded from the transaction's inner instructions.
#[derive(Clone, Debug)]
pub struct CapturedCpi {
    pub program: Pubkey,
    pub accounts: Vec<Pubkey>,
    pub data: Vec<u8>,
}

impl Harness {
    pub fn new() -> Self {
        let mut mollusk = crate::cases::base_mollusk();
        mollusk.sysvars.clock.unix_timestamp = CLOCK_TIMESTAMP;
        mollusk.sysvars.clock.slot = CLOCK_SLOT;
        mollusk.sysvars.clock.epoch = CLOCK_EPOCH;
        mollusk.add_program_with_loader_and_elf(&BALLISTA_ID, &LOADER_V3, crate::cases::BALLISTA_ELF);
        token::add_program(&mut mollusk);
        memo::add_program(&mut mollusk);
        let has_probe = match probe_elf() {
            Some(elf) => {
                mollusk.add_program_with_loader_and_elf(&PROBE_ID, &LOADER_V3, &elf);
                mollusk.add_program_with_loader_and_elf(&PROBE_COPY_ID, &LOADER_V3, &elf);
                true
            }
            None => false,
        };
        let logger = solana_svm_log_collector::LogCollector::new_ref_with_limit(None);
        mollusk.logger = Some(logger.clone());
        let context = mollusk.with_context(HashMap::new());
        Self {
            context,
            has_probe,
            logger,
        }
    }

    /// Empties the account store, so each seed runs against fresh state.
    pub fn reset(&self) {
        self.context.account_store.borrow_mut().clear();
        self.clear_logs();
    }

    fn clear_logs(&self) {
        let mut logger = self.logger.borrow_mut();
        logger.messages.clear();
        logger.bytes_written = 0;
        logger.limit_warning = false;
    }

    /// Uploads and finalizes `payload` in one `CreateTemplate` (closable by default).
    pub fn upload(
        &self,
        creator: &Pubkey,
        template_id: u16,
        payload: &[u8],
    ) -> Result<(Pubkey, Account), String> {
        self.upload_with_flags(creator, template_id, 0, payload)
    }

    /// Uploads and finalizes `payload` with explicit template flags (`0` or `TEMPLATE_FLAG_IMMUTABLE`).
    pub fn upload_with_flags(
        &self,
        creator: &Pubkey,
        template_id: u16,
        flags: u8,
        payload: &[u8],
    ) -> Result<(Pubkey, Account), String> {
        let (template, _) = Pubkey::find_program_address(
            &[b"template", creator.as_ref(), &template_id.to_le_bytes()],
            &BALLISTA_ID,
        );
        let (fee_config, _) =
            Pubkey::find_program_address(&[ballista_common::template::FEE_CONFIG_SEED], &BALLISTA_ID);
        let hash = solana_sha256_hasher::hash(payload).to_bytes();
        let data = encode_create_template(template_id, flags, &hash, payload);
        let instruction = Instruction {
            program_id: BALLISTA_ID,
            accounts: vec![
                AccountMeta::new(*creator, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new_readonly(fee_config, false),
            ],
            data,
        };
        {
            let mut store = self.context.account_store.borrow_mut();
            store.insert(
                *creator,
                Account::new(10_000_000_000, 0, &system_program::id()),
            );
            store.insert(template, Account::new(0, 0, &system_program::id()));
            store
                .entry(fee_config)
                .or_insert_with(|| Account::new(0, 0, &system_program::id()));
        }
        let result = self.context.process_instruction(&instruction);
        if !result.program_result.is_ok() {
            return Err(format!("{:?}", result.program_result));
        }
        let account = self
            .context
            .account_store
            .borrow()
            .get(&template)
            .cloned()
            .ok_or_else(|| "template account missing from store after create".to_string())?;
        Ok((template, account))
    }

    /// Runs `scenario` against the finalized template as one transaction.
    pub fn run(&self, scenario: &Scenario, template: &Pubkey, finalized: &Account) -> RunOutcome {
        self.seed_store(scenario, template, finalized);
        let mut instructions = Vec::new();
        for extra in &scenario.before {
            instructions.push(self.probe_instruction(scenario, extra));
        }
        let top_index = instructions.len();
        let ballista_cpi_height;
        let wrap = scenario
            .wrap
            .filter(|_| 1 + scenario.slots.len() <= PROBE_MAX_FORWARD);
        if let Some(policy) = wrap {
            instructions.push(self.wrapped_run(scenario, template, policy));
            ballista_cpi_height = 3;
        } else {
            instructions.push(self.run_instruction(scenario, template));
            ballista_cpi_height = 2;
        }
        for extra in &scenario.after {
            instructions.push(self.probe_instruction(scenario, extra));
        }
        let before_accounts: HashMap<Pubkey, Account> = self.context.account_store.borrow().clone();
        self.clear_logs();
        let result = self.context.process_transaction_instructions(&instructions);
        let logs = self.logger.borrow().messages.clone();
        RunOutcome {
            result,
            top_index,
            ballista_cpi_height,
            before_accounts,
            logs,
            wrapped: wrap.is_some(),
        }
    }

    fn seed_store(&self, scenario: &Scenario, template: &Pubkey, finalized: &Account) {
        let mut store = self.context.account_store.borrow_mut();
        store.insert(*template, finalized.clone());
        for spec in &scenario.pool {
            if matches!(spec.kind, Kind::Program(_) | Kind::Sysvar | Kind::Template) {
                continue;
            }
            store.insert(
                Pubkey::new_from_array(spec.address),
                Account {
                    lamports: spec.lamports,
                    data: spec.data.clone(),
                    owner: Pubkey::new_from_array(spec.owner),
                    executable: spec.executable,
                    rent_epoch: 0,
                },
            );
        }
    }

    fn meta(&self, scenario: &Scenario, index: usize) -> AccountMeta {
        let spec = &scenario.pool[index];
        AccountMeta {
            pubkey: Pubkey::new_from_array(spec.address),
            is_signer: spec.signer,
            is_writable: spec.writable,
        }
    }

    fn run_instruction(&self, scenario: &Scenario, template: &Pubkey) -> Instruction {
        let mut accounts = vec![AccountMeta {
            pubkey: *template,
            is_signer: false,
            is_writable: scenario.pool[scenario.template].writable,
        }];
        for &index in &scenario.slots {
            accounts.push(self.meta(scenario, index));
        }
        Instruction {
            program_id: BALLISTA_ID,
            accounts,
            data: scenario.run_data.clone(),
        }
    }

    fn wrapped_run(&self, scenario: &Scenario, template: &Pubkey, policy: u8) -> Instruction {
        let mut accounts = vec![
            AccountMeta::new_readonly(BALLISTA_ID, false),
            AccountMeta {
                pubkey: *template,
                is_signer: false,
                is_writable: scenario.pool[scenario.template].writable,
            },
        ];
        for &index in &scenario.slots {
            accounts.push(self.meta(scenario, index));
        }
        let mut data = vec![template::probe::INVOKE, policy];
        data.extend_from_slice(&scenario.run_data);
        Instruction {
            program_id: PROBE_ID,
            accounts,
            data,
        }
    }

    fn probe_instruction(
        &self,
        scenario: &Scenario,
        extra: &ballista_fuzz_gen::scenario::Extra,
    ) -> Instruction {
        let accounts = extra
            .accounts
            .iter()
            .map(|&index| self.meta(scenario, index))
            .collect();
        Instruction {
            program_id: PROBE_ID,
            accounts,
            data: extra.data.clone(),
        }
    }
}

/// The run's direct cross-program invocations, decoded from the transaction's inner instructions.
pub fn captured_cpis(outcome: &RunOutcome) -> Vec<CapturedCpi> {
    let result = &outcome.result;
    let Some(message) = &result.message else {
        return Vec::new();
    };
    let keys = message.account_keys();
    let Some(inner) = result.inner_instructions.get(outcome.top_index) else {
        return Vec::new();
    };
    inner
        .iter()
        .filter(|entry| entry.stack_height == Some(outcome.ballista_cpi_height))
        .map(|entry| {
            let compiled = &entry.instruction;
            CapturedCpi {
                program: *keys
                    .get(compiled.program_id_index as usize)
                    .expect("program key"),
                accounts: compiled
                    .accounts
                    .iter()
                    .map(|&index| *keys.get(index as usize).expect("account key"))
                    .collect(),
                data: compiled.data.clone(),
            }
        })
        .collect()
}

/// What the run's top-level instruction logged about its calls and its failure.
#[derive(Debug, Default)]
pub struct LogTrace {
    pub probe_flags: Vec<Vec<u8>>,
    pub made_cpi: bool,
    pub first_failure: Option<(Pubkey, u32, String)>,
}

/// Walks the transaction's log lines for the run's top-level instruction.
pub fn log_trace(outcome: &RunOutcome) -> LogTrace {
    let probes = [PROBE_ID.to_string(), PROBE_COPY_ID.to_string()];
    let mut trace = LogTrace::default();
    let mut top_level = 0usize;
    let mut stack: Vec<(String, u32)> = Vec::new();
    for line in &outcome.logs {
        let Some(rest) = line.strip_prefix("Program ") else {
            continue;
        };
        if let Some(message) = rest.strip_prefix("log: ") {
            let innermost = stack.last();
            if let (Some(flags), Some((id, height))) = (message.strip_prefix("probe:"), innermost) {
                if probes.contains(id)
                    && *height == outcome.ballista_cpi_height
                    && top_level == outcome.top_index + 1
                {
                    trace
                        .probe_flags
                        .push(flags.bytes().map(|digit| digit.wrapping_sub(b'0')).collect());
                }
            }
            continue;
        }
        let Some((id, tail)) = rest.split_once(' ') else {
            continue;
        };
        if let Some(height) = tail
            .strip_prefix("invoke [")
            .and_then(|t| t.strip_suffix(']'))
        {
            let height: u32 = height.parse().unwrap_or(0);
            if height == 1 {
                top_level += 1;
            }
            if top_level == outcome.top_index + 1 && height == outcome.ballista_cpi_height {
                trace.made_cpi = true;
            }
            stack.push((id.to_string(), height));
        } else if tail == "success" {
            stack.pop();
        } else if let Some(message) = tail.strip_prefix("failed: ") {
            let height = stack.pop().map_or(0, |(_, height)| height);
            if trace.first_failure.is_none() && top_level == outcome.top_index + 1 {
                if let Ok(program) = id.parse::<Pubkey>() {
                    trace.first_failure = Some((program, height, message.to_string()));
                }
            }
        }
    }
    trace
}

/// The program a `Program` maps to, as a `Pubkey`.
pub fn program_pubkey(world: &World, program: Program) -> Pubkey {
    Pubkey::new_from_array(world.program(program))
}

fn probe_elf() -> Option<Vec<u8>> {
    if let Ok(path) = std::env::var("BALLISTA_PROBE_SO") {
        return std::fs::read(path).ok();
    }
    let default = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fuzz-executor/target/deploy/ballista_probe.so"
    );
    std::fs::read(default).ok()
}
