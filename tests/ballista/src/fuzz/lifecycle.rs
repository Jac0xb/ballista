//! Stateful lifecycle fuzzing for BVM2: random sequences of `CreateTemplate` (closable vs
//! `IMMUTABLE`), `BeginTemplate`, `WriteTemplateChunk`, `FinalizeTemplate`, `CancelTemplate`,
//! `CloseTemplate`, `Run`, `RunChecked`, and `RunInline`, from random signers, against a golden
//! state machine.

use std::collections::HashMap;

use ballista_common::instruction::{
    encode_begin_template, encode_cancel_template, encode_close_template, encode_create_template,
    encode_finalize_template, encode_run, encode_run_checked, encode_run_inline,
    encode_write_template_chunk, RunFlags,
};
use ballista_common::template::{
    ProgramBuilder, CAP_ZERO_CPI, TEMPLATE_FLAG_IMMUTABLE,
};
use ballista_fuzz_gen::source::{Gen, SplitMix64};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;

use super::harness::{Harness, BALLISTA_ID};

const INVALID_TEMPLATE_ACCOUNT: u32 = 6001;
const TEMPLATE_NOT_UPLOADING: u32 = 6003;
const TEMPLATE_NOT_FINALIZED: u32 = 6004;
const TEMPLATE_IMMUTABLE: u32 = 6005;
const INVALID_CREATOR: u32 = 6006;
const INVALID_CHUNK_OFFSET: u32 = 6007;
const HASH_MISMATCH: u32 = 6008;
const CAPABILITY_MISMATCH: u32 = 6009;

/// The model's view of one template account.
#[derive(Clone, Debug, PartialEq)]
enum State {
    Absent,
    Uploading {
        len: usize,
        written: usize,
        immutable: bool,
        hash: [u8; 32],
        payload: Vec<u8>,
        bytes: Vec<u8>,
        verifies: bool,
    },
    Finalized {
        immutable: bool,
        hash: [u8; 32],
    },
}

fn good_payload() -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    let flag = builder.const_bool(true);
    builder.require(flag);
    builder.build().unwrap()
}

/// Bytes that parse as far as the header but fail verification (zero instructions).
fn bad_payload() -> Vec<u8> {
    let builder = ProgramBuilder::new();
    builder.build().unwrap()
}

fn hash_of(payload: &[u8]) -> [u8; 32] {
    solana_sha256_hasher::hash(payload).to_bytes()
}

fn template_pda(creator: &Pubkey, id: u16) -> Pubkey {
    Pubkey::find_program_address(
        &[b"template", creator.as_ref(), &id.to_le_bytes()],
        &BALLISTA_ID,
    )
    .0
}

fn fee_config_pda() -> Pubkey {
    Pubkey::find_program_address(&[ballista_common::template::FEE_CONFIG_SEED], &BALLISTA_ID).0
}

struct Lifecycle<'a> {
    harness: &'a Harness,
    creators: Vec<Pubkey>,
    ids: Vec<u16>,
    state: HashMap<(Pubkey, u16), State>,
    failures: Vec<String>,
    seen: Seen,
    last_key: Option<(Pubkey, u16)>,
}

#[derive(Default, Clone, Copy)]
struct Seen {
    successes: usize,
    rejections: usize,
    hash_mismatch: usize,
    cap_mismatch: usize,
    verifier_reject: usize,
    wrong_address: usize,
    non_creator: usize,
    finalized_write_or_cancel: usize,
    immutable_close_refused: usize,
    cancels: usize,
    closes: usize,
    run_checked: usize,
    run_inline: usize,
}

impl Lifecycle<'_> {
    fn key(&mut self, g: &mut Gen) -> (Pubkey, u16) {
        if let Some(key) = self.last_key {
            if g.chance(3, 4) {
                return key;
            }
        }
        let creator = self.creators[g.below(self.creators.len())];
        let id = self.ids[g.below(self.ids.len())];
        self.last_key = Some((creator, id));
        (creator, id)
    }

    fn fund(&self, address: &Pubkey, lamports: u64) {
        self.harness
            .context
            .account_store
            .borrow_mut()
            .insert(*address, Account::new(lamports, 0, &system_program::id()));
    }

    fn template_account(&self, template: &Pubkey) -> Option<Account> {
        self.harness
            .context
            .account_store
            .borrow()
            .get(template)
            .cloned()
    }

    fn code(result: &mollusk_svm::result::types::InstructionResult) -> Option<u32> {
        match &result.program_result {
            mollusk_svm::result::types::ProgramResult::Failure(
                solana_program_error::ProgramError::Custom(code),
            ) => Some(*code & 0xffff),
            _ => None,
        }
    }

    fn step(&mut self, g: &mut Gen) {
        match g.below(9) {
            0 => self.create(g),
            1 => self.begin(g),
            2 => self.write(g),
            3 => self.finalize(g),
            4 => self.cancel(g),
            5 => self.close(g),
            6 => self.run(g),
            7 => self.run_checked(g),
            _ => self.run_inline(g),
        }
    }

    fn instruction(
        &self,
        data: Vec<u8>,
        signer: Pubkey,
        template: Pubkey,
        system: bool,
        fee_config: bool,
    ) -> Instruction {
        let mut accounts = vec![
            AccountMeta::new(signer, true),
            AccountMeta::new(template, false),
        ];
        if system {
            accounts.push(AccountMeta::new_readonly(system_program::id(), false));
        }
        if fee_config {
            accounts.push(AccountMeta::new_readonly(fee_config_pda(), false));
        }
        Instruction {
            program_id: BALLISTA_ID,
            accounts,
            data,
        }
    }

    fn expect(
        &mut self,
        label: &str,
        key: (Pubkey, u16),
        ok: bool,
        result_ok: bool,
        code: Option<u32>,
        want_code: Option<u32>,
    ) {
        if result_ok {
            self.seen.successes += 1
        } else {
            self.seen.rejections += 1
        }
        match code {
            Some(HASH_MISMATCH) => self.seen.hash_mismatch += 1,
            Some(CAPABILITY_MISMATCH) => self.seen.cap_mismatch += 1,
            Some(kind) if (6100..=6137).contains(&kind) && label == "finalize" => {
                self.seen.verifier_reject += 1
            }
            Some(TEMPLATE_NOT_UPLOADING) if label == "write" || label == "cancel" => {
                self.seen.finalized_write_or_cancel += 1
            }
            Some(TEMPLATE_IMMUTABLE) if label == "close" => {
                self.seen.immutable_close_refused += 1
            }
            Some(INVALID_TEMPLATE_ACCOUNT) if label == "begin" => self.seen.wrong_address += 1,
            _ => {}
        }
        if ok != result_ok {
            self.failures.push(format!(
                "{label} on {:?}: model expected {}, program {} (code {:?})",
                key,
                if ok { "success" } else { "failure" },
                if result_ok { "succeeded" } else { "failed" },
                code
            ));
        } else if !ok {
            if let Some(want) = want_code {
                if code != Some(want) {
                    self.failures.push(format!(
                        "{label} on {:?}: expected code {want}, got {:?}",
                        key, code
                    ));
                }
            }
        }
    }

    fn create(&mut self, g: &mut Gen) {
        let (creator, id) = self.key(g);
        let template = template_pda(&creator, id);
        let good = g.chance(4, 5);
        let immutable = g.chance(1, 2);
        let flags = if immutable { TEMPLATE_FLAG_IMMUTABLE } else { 0 };
        let payload = if good { good_payload() } else { bad_payload() };
        let hash = hash_of(&payload);
        let data = encode_create_template(id, flags, &hash, &payload);
        self.fund(&creator, 10_000_000_000);
        let state = self
            .state
            .entry((creator, id))
            .or_insert(State::Absent)
            .clone();
        let ok = state == State::Absent && good;
        let result = self
            .harness
            .context
            .process_instruction(&self.instruction(data, creator, template, true, true));
        self.expect(
            "create",
            (creator, id),
            ok,
            result.program_result.is_ok(),
            Self::code(&result),
            None,
        );
        if result.program_result.is_ok() {
            self.state
                .insert((creator, id), State::Finalized { immutable, hash });
            if let Some(account) = self.template_account(&template) {
                if account.owner != BALLISTA_ID {
                    self.failures
                        .push(format!("create: template {template} not owned by Ballista"));
                }
            }
        }
    }

    fn begin(&mut self, g: &mut Gen) {
        let (creator, id) = self.key(g);
        let wrong_address = g.chance(1, 8);
        let template = if wrong_address {
            template_pda(&creator, id.wrapping_add(100))
        } else {
            template_pda(&creator, id)
        };
        let verifies = !g.chance(1, 5);
        let immutable = g.chance(1, 2);
        let flags = if immutable { TEMPLATE_FLAG_IMMUTABLE } else { 0 };
        let payload = if verifies {
            good_payload()
        } else {
            bad_payload()
        };
        let len = payload.len();
        let hash = hash_of(&payload);
        let data = encode_begin_template(id, flags, len as u32, &hash);
        self.fund(&creator, 10_000_000_000);
        let state = self
            .state
            .entry((creator, id))
            .or_insert(State::Absent)
            .clone();
        let ok = state == State::Absent && !wrong_address;
        let want = wrong_address.then_some(INVALID_TEMPLATE_ACCOUNT);
        let result = self
            .harness
            .context
            .process_instruction(&self.instruction(data, creator, template, true, false));
        self.expect(
            "begin",
            (creator, id),
            ok,
            result.program_result.is_ok(),
            Self::code(&result),
            want,
        );
        if result.program_result.is_ok() {
            let bytes = vec![0u8; len];
            self.state.insert(
                (creator, id),
                State::Uploading {
                    len,
                    written: 0,
                    immutable,
                    hash,
                    payload,
                    bytes,
                    verifies,
                },
            );
        }
    }

    fn write(&mut self, g: &mut Gen) {
        let (creator, id) = self.key(g);
        let template = template_pda(&creator, id);
        let signer = if g.chance(1, 4) {
            self.creators[g.below(self.creators.len())]
        } else {
            creator
        };
        self.fund(&signer, 10_000_000_000);
        let state = self
            .state
            .entry((creator, id))
            .or_insert(State::Absent)
            .clone();
        let (chunk, offset, want_code, ok) = match &state {
            State::Uploading {
                len,
                written,
                payload,
                ..
            } => {
                let wrong_offset = g.chance(1, 5);
                let offset = if wrong_offset {
                    (*written + 1).min(*len)
                } else {
                    *written
                };
                let remaining = len.saturating_sub(offset);
                let take = if g.chance(1, 2) {
                    remaining
                } else {
                    remaining.min(1 + g.below(remaining.max(1)))
                };
                let mut chunk = payload.get(offset..offset + take).unwrap_or(&[]).to_vec();
                if !chunk.is_empty() && g.chance(1, 6) {
                    let at = g.below(chunk.len());
                    chunk[at] ^= 0x5a;
                }
                let creator_ok = signer == creator;
                let offset_ok = offset == *written && !chunk.is_empty();
                let want = if !creator_ok {
                    Some(INVALID_CREATOR)
                } else if !offset_ok {
                    Some(INVALID_CHUNK_OFFSET)
                } else {
                    None
                };
                (chunk, offset, want, creator_ok && offset_ok)
            }
            State::Absent => (vec![0u8], 0usize, Some(INVALID_TEMPLATE_ACCOUNT), false),
            State::Finalized { .. } => (vec![0u8], 0usize, Some(TEMPLATE_NOT_UPLOADING), false),
        };
        if chunk.is_empty() {
            return;
        }
        let data = encode_write_template_chunk(offset as u32, &chunk);
        let result = self
            .harness
            .context
            .process_instruction(&self.instruction(data, signer, template, false, false));
        let want = if signer == creator { want_code } else { None };
        if signer != creator && !result.program_result.is_ok() {
            self.seen.non_creator += 1
        }
        self.expect(
            "write",
            (creator, id),
            ok,
            result.program_result.is_ok(),
            Self::code(&result),
            want,
        );
        if result.program_result.is_ok() {
            if let State::Uploading { written, bytes, .. } =
                self.state.get_mut(&(creator, id)).unwrap()
            {
                bytes[offset..offset + chunk.len()].copy_from_slice(&chunk);
                *written = offset + chunk.len();
            }
        }
    }

    fn finalize(&mut self, g: &mut Gen) {
        let (creator, id) = self.key(g);
        let template = template_pda(&creator, id);
        let signer = if g.chance(1, 4) {
            self.creators[g.below(self.creators.len())]
        } else {
            creator
        };
        self.fund(&signer, 10_000_000_000);
        let state = self
            .state
            .entry((creator, id))
            .or_insert(State::Absent)
            .clone();
        let (ok, want) = match &state {
            State::Uploading {
                len,
                written,
                payload,
                bytes,
                verifies,
                ..
            } => {
                let complete = written == len;
                let creator_ok = signer == creator;
                let intact = bytes == payload;
                let code = if !creator_ok {
                    Some(INVALID_CREATOR)
                } else if !complete {
                    Some(INVALID_CHUNK_OFFSET)
                } else if !intact {
                    Some(HASH_MISMATCH)
                } else {
                    None
                };
                (creator_ok && complete && intact && *verifies, code)
            }
            State::Absent => (false, Some(INVALID_TEMPLATE_ACCOUNT)),
            State::Finalized { .. } => (false, Some(TEMPLATE_NOT_UPLOADING)),
        };
        let result = self.harness.context.process_instruction(&self.instruction(
            encode_finalize_template(),
            signer,
            template,
            true,
            true,
        ));
        let want = if signer == creator { want } else { None };
        self.expect(
            "finalize",
            (creator, id),
            ok,
            result.program_result.is_ok(),
            Self::code(&result),
            want,
        );
        if let State::Uploading {
            len,
            written,
            payload,
            bytes,
            verifies: false,
            ..
        } = &state
        {
            if signer == creator && written == len && bytes == payload {
                let code = Self::code(&result);
                if !code.is_some_and(|kind| (6100..=6137).contains(&kind)) {
                    self.failures.push(format!(
                        "finalize of non-verifying payload on {:?} returned {:?}, not a verifier code",
                        (creator, id),
                        code
                    ));
                }
            }
        }
        if result.program_result.is_ok() {
            if let State::Uploading {
                immutable, hash, ..
            } = state
            {
                self.state
                    .insert((creator, id), State::Finalized { immutable, hash });
            }
        }
    }

    fn cancel(&mut self, g: &mut Gen) {
        let (creator, id) = self.key(g);
        let template = template_pda(&creator, id);
        let signer = if g.chance(1, 4) {
            self.creators[g.below(self.creators.len())]
        } else {
            creator
        };
        self.fund(&signer, 10_000_000_000);
        let state = self
            .state
            .entry((creator, id))
            .or_insert(State::Absent)
            .clone();
        let (ok, want) = match &state {
            State::Uploading { .. } => (signer == creator, None),
            State::Absent => (false, Some(INVALID_TEMPLATE_ACCOUNT)),
            State::Finalized { .. } => (false, Some(TEMPLATE_NOT_UPLOADING)),
        };
        let creator_before = self.template_account(&creator).map(|a| a.lamports).unwrap_or(0);
        let template_before = self
            .template_account(&template)
            .map(|a| a.lamports)
            .unwrap_or(0);
        let result = self.harness.context.process_instruction(&self.instruction(
            encode_cancel_template(),
            signer,
            template,
            false,
            false,
        ));
        let want = if signer == creator { want } else { None };
        self.expect(
            "cancel",
            (creator, id),
            ok,
            result.program_result.is_ok(),
            Self::code(&result),
            want,
        );
        if result.program_result.is_ok() {
            self.seen.cancels += 1;
            self.state.insert((creator, id), State::Absent);
            let creator_after = self.template_account(&creator).map(|a| a.lamports).unwrap_or(0);
            let template_after = self
                .template_account(&template)
                .map(|a| a.lamports)
                .unwrap_or(0);
            if creator_after != creator_before + template_before {
                self.failures.push(format!(
                    "cancel: rent not returned ({creator_before}+{template_before} != {creator_after})"
                ));
            }
            if template_after != 0 {
                self.failures
                    .push(format!("cancel: template still holds {template_after} lamports"));
            }
        }
    }

    fn close(&mut self, g: &mut Gen) {
        let (creator, id) = self.key(g);
        let template = template_pda(&creator, id);
        let signer = if g.chance(1, 4) {
            self.creators[g.below(self.creators.len())]
        } else {
            creator
        };
        self.fund(&signer, 10_000_000_000);
        let state = self
            .state
            .entry((creator, id))
            .or_insert(State::Absent)
            .clone();
        let (ok, want) = match &state {
            State::Absent => (false, Some(INVALID_TEMPLATE_ACCOUNT)),
            State::Uploading { .. } => (false, Some(TEMPLATE_NOT_FINALIZED)),
            State::Finalized { immutable, .. } => {
                if *immutable {
                    (false, Some(TEMPLATE_IMMUTABLE))
                } else if signer != creator {
                    (false, Some(INVALID_CREATOR))
                } else {
                    (true, None)
                }
            }
        };
        let creator_before = self.template_account(&creator).map(|a| a.lamports).unwrap_or(0);
        let template_before = self
            .template_account(&template)
            .map(|a| a.lamports)
            .unwrap_or(0);
        let result = self.harness.context.process_instruction(&self.instruction(
            encode_close_template(),
            signer,
            template,
            false,
            false,
        ));
        let want = if signer == creator { want } else { None };
        self.expect(
            "close",
            (creator, id),
            ok,
            result.program_result.is_ok(),
            Self::code(&result),
            want,
        );
        if result.program_result.is_ok() {
            self.seen.closes += 1;
            self.state.insert((creator, id), State::Absent);
            let creator_after = self.template_account(&creator).map(|a| a.lamports).unwrap_or(0);
            let template_after = self
                .template_account(&template)
                .map(|a| a.lamports)
                .unwrap_or(0);
            if creator_after != creator_before + template_before {
                self.failures.push(format!(
                    "close: rent not returned ({creator_before}+{template_before} != {creator_after})"
                ));
            }
            if template_after != 0 {
                self.failures
                    .push(format!("close: template still holds {template_after} lamports"));
            }
        }
    }

    fn run(&mut self, g: &mut Gen) {
        let (creator, id) = self.key(g);
        let template = template_pda(&creator, id);
        let state = self
            .state
            .entry((creator, id))
            .or_insert(State::Absent)
            .clone();
        let instruction = Instruction {
            program_id: BALLISTA_ID,
            accounts: vec![AccountMeta::new_readonly(template, false)],
            data: encode_run(RunFlags::NONE, &[]),
        };
        let result = self.harness.context.process_instruction(&instruction);
        let ok = matches!(state, State::Finalized { .. });
        let want = match state {
            State::Finalized { .. } => None,
            State::Uploading { .. } => Some(TEMPLATE_NOT_FINALIZED),
            State::Absent => Some(INVALID_TEMPLATE_ACCOUNT),
        };
        self.expect(
            "run",
            (creator, id),
            ok,
            result.program_result.is_ok(),
            Self::code(&result),
            want,
        );
    }

    fn run_checked(&mut self, g: &mut Gen) {
        let (creator, id) = self.key(g);
        let template = template_pda(&creator, id);
        let state = self
            .state
            .entry((creator, id))
            .or_insert(State::Absent)
            .clone();
        let wrong_hash = g.chance(1, 3);
        let req_immutable = g.chance(1, 2);
        let mut expected_hash = match &state {
            State::Finalized { hash, .. } => *hash,
            _ => hash_of(&good_payload()),
        };
        if wrong_hash {
            expected_hash[0] ^= 1;
        }
        let req_caps = if req_immutable {
            CAP_ZERO_CPI | ballista_common::template::CAP_IMMUTABLE
        } else {
            CAP_ZERO_CPI
        };
        let instruction = Instruction {
            program_id: BALLISTA_ID,
            accounts: vec![AccountMeta::new_readonly(template, false)],
            data: encode_run_checked(RunFlags::NONE, &expected_hash, req_caps, &[]),
        };
        let result = self.harness.context.process_instruction(&instruction);
        let (ok, want) = match state {
            State::Absent => (false, Some(INVALID_TEMPLATE_ACCOUNT)),
            State::Uploading { .. } => (false, Some(TEMPLATE_NOT_FINALIZED)),
            State::Finalized { immutable, .. } => {
                if wrong_hash {
                    (false, Some(HASH_MISMATCH))
                } else if req_immutable && !immutable {
                    (false, Some(CAPABILITY_MISMATCH))
                } else {
                    (true, None)
                }
            }
        };
        if result.program_result.is_ok() {
            self.seen.run_checked += 1;
        }
        self.expect(
            "run_checked",
            (creator, id),
            ok,
            result.program_result.is_ok(),
            Self::code(&result),
            want,
        );
    }

    fn run_inline(&mut self, g: &mut Gen) {
        let good = g.chance(3, 4);
        let payload = if good { good_payload() } else { bad_payload() };
        let instruction = Instruction {
            program_id: BALLISTA_ID,
            accounts: vec![],
            data: encode_run_inline(RunFlags::NONE, &payload, &[]),
        };
        let result = self.harness.context.process_instruction(&instruction);
        if result.program_result.is_ok() {
            self.seen.run_inline += 1;
        }
        self.expect(
            "run_inline",
            (self.creators[0], 0),
            good,
            result.program_result.is_ok(),
            Self::code(&result),
            None,
        );
    }
}

#[test]
fn fuzz_lifecycle_sequences() {
    let harness = Harness::new();
    let cases: u64 = std::env::var("FV_LIFECYCLE_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(400);
    let steps: usize = std::env::var("FV_LIFECYCLE_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(18);
    let creators: Vec<Pubkey> = (0..3).map(|n| Pubkey::new_from_array([0x30 + n; 32])).collect();
    let ids = vec![1u16, 2];

    let mut all_failures = Vec::new();
    let mut total = Seen::default();
    for seed in 0..cases {
        harness.reset();
        let mut source = SplitMix64::new(seed ^ 0xA5A5_0000);
        let mut g = Gen::new(&mut source);
        let mut lifecycle = Lifecycle {
            harness: &harness,
            creators: creators.clone(),
            ids: ids.clone(),
            state: HashMap::new(),
            failures: Vec::new(),
            seen: Seen::default(),
            last_key: None,
        };
        for _ in 0..steps {
            lifecycle.step(&mut g);
        }
        let seen = lifecycle.seen;
        total.successes += seen.successes;
        total.rejections += seen.rejections;
        total.hash_mismatch += seen.hash_mismatch;
        total.cap_mismatch += seen.cap_mismatch;
        total.verifier_reject += seen.verifier_reject;
        total.wrong_address += seen.wrong_address;
        total.non_creator += seen.non_creator;
        total.finalized_write_or_cancel += seen.finalized_write_or_cancel;
        total.immutable_close_refused += seen.immutable_close_refused;
        total.cancels += seen.cancels;
        total.closes += seen.closes;
        total.run_checked += seen.run_checked;
        total.run_inline += seen.run_inline;
        for failure in lifecycle.failures {
            all_failures.push(format!("seed {seed}: {failure}"));
        }
        if all_failures.len() > 30 {
            break;
        }
    }
    eprintln!(
        "lifecycle: {cases} sequences x {steps} steps; {} succeeded, {} refused; hash mismatches {}, \
         cap mismatches {}, verifier rejections {}, wrong-address begins {}, non-creator refusals {}, \
         finalized write/cancel {}, immutable close refused {}, cancels {}, closes {}, run_checked {}, run_inline {}",
        total.successes,
        total.rejections,
        total.hash_mismatch,
        total.cap_mismatch,
        total.verifier_reject,
        total.wrong_address,
        total.non_creator,
        total.finalized_write_or_cancel,
        total.immutable_close_refused,
        total.cancels,
        total.closes,
        total.run_checked,
        total.run_inline,
    );
    assert!(
        all_failures.is_empty(),
        "lifecycle model mismatches:\n{}",
        all_failures.join("\n")
    );
}
