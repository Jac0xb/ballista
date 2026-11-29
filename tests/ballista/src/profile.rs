//! Marginal compute cost of each thing a template can do.
//!
//! Every figure is a difference between two templates that differ only in how many times they do
//! one thing, so the fixed cost of a run cancels and what remains is the price of that feature.
//! `fixtures/cu-profile.json` feeds the table in `docs/cu-profile.md`; the point of the table is to
//! show where compute actually goes before anyone tries to golf it.
#![cfg(test)]

use std::collections::HashMap;

use ballista_common::instruction::{
    encode_close_grant, encode_create_grant, encode_create_template, encode_post_conditions,
    encode_run, encode_run_as_grant, encode_run_inline, encode_vault_owner_invoke, PostCondition,
    RunFlags,
};
use ballista_common::template::{
    ProgramBuilder, Segment, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_STRICT_READONLY,
    ACCOUNT_VAULT_SIGNER, ACCOUNT_WRITABLE, ALU128_CAST_U64_TO_U128, ALU64_ADD_U64, ALU64_BOOL_AND,
    BANK_W64, CLOCK_SLOT, CLOCK_UNIX_TIMESTAMP, CMP_LT, DATA_REG_PUBKEY, DATA_REG_U64,
    EMPTY_BOUND_PARAMS_HASH, GRANT_SEED, INPUT_BYTES, INPUT_PUBKEY, INPUT_U64, READ_U64,
    TEMPLATE_FLAG_IMMUTABLE, VAULT_SEED,
};
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk, MolluskContext};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::{pubkey, Pubkey};
use solana_sdk_ids::system_program;

const BALLISTA_ELF: &[u8] = include_bytes!("../../../target/deploy/ballista.so");
const ID: Pubkey = pubkey!("BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR");
const TOKEN_ID: Pubkey = pubkey!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const TEMPLATE_SEED: &[u8] = b"template";

/// One template, its runtime accounts, and its run data.
struct Case {
    payload: Vec<u8>,
    accounts: Vec<AccountMeta>,
    inputs: Vec<u8>,
}

struct Harness {
    context: MolluskContext<HashMap<Pubkey, Account>>,
    signer: Pubkey,
    /// Plain funded accounts, for templates that just need runtime slots.
    plain: Vec<Pubkey>,
    /// Accounts holding 128 bytes of System-owned data, for reads and length constraints.
    data: Vec<Pubkey>,
    /// Token-owned 165-byte accounts for `GUARD_SIGNER_GROUP` profiling.
    token_vaults: Vec<Pubkey>,
    next_id: u16,
}

impl Harness {
    fn new() -> Self {
        let signer = Pubkey::new_unique();
        let plain: Vec<Pubkey> = (0..64).map(|_| Pubkey::new_unique()).collect();
        let data: Vec<Pubkey> = (0..32).map(|_| Pubkey::new_unique()).collect();
        let token_vaults: Vec<Pubkey> = (0..32).map(|_| Pubkey::new_unique()).collect();
        let mut store: HashMap<Pubkey, Account> = HashMap::new();
        store.insert(
            signer,
            Account::new(1_000_000_000_000, 0, &system_program::id()),
        );
        for key in &plain {
            store.insert(*key, Account::new(1_000_000_000, 0, &system_program::id()));
        }
        for key in &data {
            let mut account = Account::new(1_000_000_000, 128, &system_program::id());
            account.data[64..72].copy_from_slice(&7u64.to_le_bytes());
            store.insert(*key, account);
        }
        for key in &token_vaults {
            let mut account = Account::new(2_039_280, 165, &TOKEN_ID);
            let other_owner = Pubkey::new_unique();
            account.data[32..64].copy_from_slice(other_owner.as_ref());
            store.insert(*key, account);
        }
        let mut mollusk = Mollusk::default();
        mollusk.sysvars.clock.slot = 1_050;
        mollusk.sysvars.clock.unix_timestamp = 1_800_000_000;
        mollusk.add_program_with_loader_and_elf(&ID, &LOADER_V3, BALLISTA_ELF);
        Self {
            context: mollusk.with_context(store),
            signer,
            plain,
            data,
            token_vaults,
            next_id: 1,
        }
    }

    /// Uploads and runs one case, returning the compute units the run consumed.
    fn measure(&mut self, case: Case) -> u64 {
        self.measure_with_flags(case, RunFlags::NONE)
    }

    fn measure_with_flags(&mut self, case: Case, run_flags: RunFlags) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let (template, _) = Pubkey::find_program_address(
            &[TEMPLATE_SEED, self.signer.as_ref(), &id.to_le_bytes()],
            &ID,
        );
        let (fee_config, _) =
            Pubkey::find_program_address(&[ballista_common::template::FEE_CONFIG_SEED], &ID);
        let hash = solana_sha256_hasher::hash(&case.payload).to_bytes();
        let create = encode_create_template(id, 0, &hash, &case.payload);
        let created = self.context.process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(self.signer, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new_readonly(fee_config, false),
            ],
            data: create,
        });
        assert!(created.program_result.is_ok(), "create failed: {created:#?}");

        let mut metas = vec![AccountMeta::new_readonly(template, false)];
        metas.extend(case.accounts);
        let result = self.context.process_instruction(&Instruction {
            program_id: ID,
            accounts: metas,
            data: encode_run(run_flags, &case.inputs),
        });
        assert!(result.program_result.is_ok(), "run failed: {result:#?}");
        result.compute_units_consumed
    }

    fn measure_inline(&mut self, case: Case) -> u64 {
        let result = self.context.process_instruction(&Instruction {
            program_id: ID,
            accounts: case.accounts,
            data: encode_run_inline(RunFlags::NONE, &case.payload, &case.inputs),
        });
        assert!(
            result.program_result.is_ok(),
            "inline run failed: {result:#?}"
        );
        result.compute_units_consumed
    }

    /// Uploads an immutable template, creates a grant, funds the vault PDA, and measures `RunAsGrant`.
    fn measure_grant(
        &mut self,
        payload: Vec<u8>,
        state_len: u8,
        bound_params: &[u8],
        ready_slot: u64,
        build_runtime: impl FnOnce(Pubkey, &[Pubkey]) -> Vec<AccountMeta>,
        inputs: Vec<u8>,
    ) -> (u64, u64, u64) {
        let id = self.next_id;
        self.next_id += 1;
        let (template, _) = Pubkey::find_program_address(
            &[TEMPLATE_SEED, self.signer.as_ref(), &id.to_le_bytes()],
            &ID,
        );
        let (fee_config, _) =
            Pubkey::find_program_address(&[ballista_common::template::FEE_CONFIG_SEED], &ID);
        let hash = solana_sha256_hasher::hash(&payload).to_bytes();
        let created = self.context.process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(self.signer, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new_readonly(fee_config, false),
            ],
            data: encode_create_template(id, TEMPLATE_FLAG_IMMUTABLE, &hash, &payload),
        });
        assert!(
            created.program_result.is_ok(),
            "immutable create failed: {created:#?}"
        );

        let (vault_pda, _) = Pubkey::find_program_address(
            &[VAULT_SEED, self.signer.as_ref(), template.as_ref(), &0u16.to_le_bytes()],
            &ID,
        );
        let (grant_pda, _) = Pubkey::find_program_address(
            &[GRANT_SEED, vault_pda.as_ref(), &0u16.to_le_bytes()],
            &ID,
        );
        self.context.account_store.borrow_mut().insert(
            vault_pda,
            Account::new(1_000_000_000, 0, &system_program::id()),
        );
        let bp_hash = if bound_params.is_empty() {
            EMPTY_BOUND_PARAMS_HASH
        } else {
            solana_sha256_hasher::hash(bound_params).to_bytes()
        };
        let cg = self.context.process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(self.signer, true),
                AccountMeta::new(self.signer, true),
                AccountMeta::new_readonly(template, false),
                AccountMeta::new(grant_pda, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new_readonly(fee_config, false),
            ],
            data: encode_create_grant(
                0,
                0,
                0,
                state_len,
                0,
                0,
                ready_slot,
                &self.signer.to_bytes(),
                &bp_hash,
                &[],
            ),
        });
        assert!(cg.program_result.is_ok(), "create grant failed: {cg:#?}");
        let create_grant_cu = cg.compute_units_consumed;

        let mut metas = vec![
            AccountMeta::new_readonly(template, false),
            AccountMeta::new(grant_pda, false),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new_readonly(self.signer, true),
        ];
        metas.extend(build_runtime(vault_pda, &self.plain));
        let run = self.context.process_instruction(&Instruction {
            program_id: ID,
            accounts: metas,
            data: encode_run_as_grant(RunFlags::NONE, bound_params, &inputs),
        });
        assert!(run.program_result.is_ok(), "run as grant failed: {run:#?}");
        let run_grant_cu = run.compute_units_consumed;

        let close = self.context.process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(self.signer, true),
                AccountMeta::new(grant_pda, false),
                AccountMeta::new(self.signer, false),
            ],
            data: encode_close_grant(),
        });
        assert!(close.program_result.is_ok(), "close grant failed: {close:#?}");
        (create_grant_cu, run_grant_cu, close.compute_units_consumed)
    }

    fn marginal_grant(
        &mut self,
        low: usize,
        high: usize,
        state_len: u8,
        bound_params: &[u8],
        ready_slot: u64,
        mut build_payload: impl FnMut(usize) -> Vec<u8>,
        mut build_runtime: impl FnMut(Pubkey, &[Pubkey]) -> Vec<AccountMeta>,
    ) -> f64 {
        let small_payload = build_payload(low);
        let (_, small_units, _) = self.measure_grant(
            small_payload,
            state_len,
            bound_params,
            ready_slot,
            &mut build_runtime,
            Vec::new(),
        );
        let large_payload = build_payload(high);
        let (_, large_units, _) = self.measure_grant(
            large_payload,
            state_len,
            bound_params,
            ready_slot,
            &mut build_runtime,
            Vec::new(),
        );
        (large_units as f64 - small_units as f64) / (high - low) as f64
    }

    /// The per-unit cost of whatever `build` repeats, with the fixed cost of a run cancelled out.
    fn marginal(
        &mut self,
        low: usize,
        high: usize,
        mut build: impl FnMut(&Self, usize) -> Case,
    ) -> f64 {
        let small = build(self, low);
        let small_units = self.measure(small);
        let large = build(self, high);
        let large_units = self.measure(large);
        (large_units as f64 - small_units as f64) / (high - low) as f64
    }
}

/// A template that does nothing but assert a constant, which is the floor for any run.
fn empty_template() -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    let flag = builder.const_bool(true);
    builder.require(flag);
    builder.build().expect("builds")
}

#[test]
fn profile_compute_units() {
    let mut harness = Harness::new();
    let mut rows: Vec<(String, String, f64, String)> = Vec::new();
    let mut record = |group: &str, name: &str, value: f64, note: &str| {
        rows.push((
            group.to_string(),
            name.to_string(),
            value,
            note.to_string(),
        ));
    };

    // The floor: parse the stored template, validate zero accounts, allocate, run one assertion.
    let floor = harness.measure(Case {
        payload: empty_template(),
        accounts: Vec::new(),
        inputs: Vec::new(),
    });
    record(
        "Run",
        "Fixed cost of any run",
        floor as f64,
        "parse, validate, allocate, one assertion",
    );

    let inline_floor = harness.measure_inline(Case {
        payload: empty_template(),
        accounts: Vec::new(),
        inputs: Vec::new(),
    });
    record(
        "Run",
        "RunInline, empty template",
        inline_floor as f64,
        "zero-rent ephemeral parse, verify, and execute",
    );

    // Caller-attached Lighthouse v2 post-condition trailer marginal cost (1 SOL check vs none).
    let no_trailer = harness.measure(Case {
        payload: {
            let mut b = ProgramBuilder::new();
            b.account(0, None, None, 0);
            let ok = b.const_bool(true);
            b.require(ok);
            b.build().expect("builds")
        },
        accounts: vec![AccountMeta::new_readonly(harness.plain[0], false)],
        inputs: Vec::new(),
    });
    let with_trailer = harness.measure_with_flags(
        Case {
            payload: {
                let mut b = ProgramBuilder::new();
                b.account(0, None, None, 0);
                let ok = b.const_bool(true);
                b.require(ok);
                b.build().expect("builds")
            },
            accounts: vec![AccountMeta::new_readonly(harness.plain[0], false)],
            inputs: encode_post_conditions(&[PostCondition::SolMaxDebit {
                account_index: 0,
                max_debit: 0,
            }])
            .expect("trailer"),
        },
        RunFlags::HAS_TRAILER,
    );
    record(
        "Run",
        "Post-condition trailer (1 SOL check)",
        with_trailer.saturating_sub(no_trailer) as f64,
        "pre-snapshot + post-check over 1 runtime account",
    );

    // ---- runtime accounts -------------------------------------------------
    let per_account = harness.marginal(1, 21, |harness, n| {
        let mut builder = ProgramBuilder::new();
        for _ in 0..n {
            builder.account(0, None, None, 0);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: harness.plain[..n]
                .iter()
                .map(|key| AccountMeta::new_readonly(*key, false))
                .collect(),
            inputs: Vec::new(),
        }
    });
    record(
        "Accounts",
        "Unconstrained account",
        per_account,
        "declared and supplied, nothing checked",
    );

    let per_pinned_address = harness.marginal(1, 21, |harness, n| {
        let mut builder = ProgramBuilder::new();
        for index in 0..n {
            builder.account(0, Some(harness.plain[index].to_bytes()), None, 0);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: harness.plain[..n]
                .iter()
                .map(|key| AccountMeta::new_readonly(*key, false))
                .collect(),
            inputs: Vec::new(),
        }
    });
    record(
        "Accounts",
        "Account pinned to an address",
        per_pinned_address,
        "32-byte comparison",
    );

    let per_pinned_owner = harness.marginal(1, 21, |harness, n| {
        let mut builder = ProgramBuilder::new();
        for _ in 0..n {
            builder.account(0, None, Some(system_program::id().to_bytes()), 0);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: harness.plain[..n]
                .iter()
                .map(|key| AccountMeta::new_readonly(*key, false))
                .collect(),
            inputs: Vec::new(),
        }
    });
    record(
        "Accounts",
        "Account pinned to an owner",
        per_pinned_owner,
        "32-byte comparison",
    );

    let per_min_len = harness.marginal(1, 21, |harness, n| {
        let mut builder = ProgramBuilder::new();
        for _ in 0..n {
            builder.account(0, None, None, 64);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: (0..n)
                .map(|index| {
                    AccountMeta::new_readonly(harness.data[index % harness.data.len()], false)
                })
                .collect(),
            inputs: Vec::new(),
        }
    });
    record(
        "Accounts",
        "Account with a minimum length",
        per_min_len,
        "length comparison",
    );

    // ---- inputs -----------------------------------------------------------
    for (label, input_type, max_len, width) in [
        ("u64 input", INPUT_U64, 0u16, 8usize),
        ("pubkey input", INPUT_PUBKEY, 0, 32),
        ("32-byte bytes input", INPUT_BYTES, 32, 34),
    ] {
        let per_input = harness.marginal(1, 11, |_, n| {
            let mut builder = ProgramBuilder::new();
            for _ in 0..n {
                builder.input(input_type, max_len);
            }
            let flag = builder.const_bool(true);
            builder.require(flag);
            let mut inputs = Vec::new();
            for _ in 0..n {
                if input_type == INPUT_BYTES {
                    inputs.extend_from_slice(&32u16.to_le_bytes());
                    inputs.extend_from_slice(&[9u8; 32]);
                } else {
                    inputs.extend_from_slice(&vec![0u8; width]);
                }
            }
            Case {
                payload: builder.build().expect("builds"),
                accounts: Vec::new(),
                inputs,
            }
        });
        record("Inputs", label, per_input, "decoded before execution");
    }

    // ---- instructions -----------------------------------------------------
    // Each probe repeats one opcode over registers that already hold values.
    macro_rules! per_instruction {
        ($group:literal, $label:literal, $note:literal, $emit:expr) => {{
            let value = harness.marginal(2, 22, |harness, n| {
                let mut builder = ProgramBuilder::new();
                let account = builder.account(ACCOUNT_STRICT_READONLY, None, None, 64);
                let seed = builder.const_u64(3);
                let other = builder.const_u64(5);
                #[allow(clippy::redundant_closure_call)]
                for _ in 0..n {
                    ($emit)(&mut builder, seed, other, account);
                }
                let flag = builder.const_bool(true);
                builder.require(flag);
                Case {
                    payload: builder.build().expect("builds"),
                    accounts: vec![AccountMeta::new_readonly(harness.data[0], false)],
                    inputs: Vec::new(),
                }
            });
            record($group, $label, value, $note);
        }};
    }

    per_instruction!(
        "Instructions",
        "Constant",
        "const u64",
        |b: &mut ProgramBuilder, _s, _o, _a| {
            b.const_u64(9);
        }
    );
    let per_move_cu = harness.marginal(2, 22, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let _account = builder.account(ACCOUNT_STRICT_READONLY, None, None, 64);
        let seed = builder.const_u64(3);
        let other = builder.const_u64(5);
        for _ in 0..n {
            builder.mov(BANK_W64, other, seed);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: vec![AccountMeta::new_readonly(harness.data[0], false)],
            inputs: Vec::new(),
        }
    });
    record("Instructions", "Move", per_move_cu, "copy a w64 register");
    per_instruction!(
        "Instructions",
        "Checked add",
        "u64 + u64 (untagged bank)",
        |b: &mut ProgramBuilder, s, o, _a| {
            b.alu64(ALU64_ADD_U64, s, o);
        }
    );
    per_instruction!(
        "Instructions",
        "Comparison",
        "u64 < u64",
        |b: &mut ProgramBuilder, s, o, _a| {
            b.cmp64(CMP_LT, s, o);
        }
    );
    per_instruction!(
        "Instructions",
        "Cast",
        "u64 to u128",
        |b: &mut ProgramBuilder, s, _o, _a| {
            b.alu128_unary(ALU128_CAST_U64_TO_U128, s);
        }
    );
    per_instruction!(
        "Instructions",
        "Account key read",
        "32 bytes into a pk register",
        |b: &mut ProgramBuilder, _s, _o, a| {
            b.account_key(a);
        }
    );
    per_instruction!(
        "Instructions",
        "Account lamports read",
        "u64 header field",
        |b: &mut ProgramBuilder, _s, _o, a| {
            b.account_lamports(a);
        }
    );
    per_instruction!(
        "Instructions",
        "Account length read",
        "u64 header field",
        |b: &mut ProgramBuilder, _s, _o, a| {
            b.account_data_len(a);
        }
    );
    per_instruction!(
        "Instructions",
        "Account emptiness read",
        "bool header field",
        |b: &mut ProgramBuilder, _s, _o, a| {
            b.account_is_empty(a);
        }
    );
    per_instruction!(
        "Instructions",
        "Account data read",
        "u64 at a fixed offset",
        |b: &mut ProgramBuilder, _s, _o, a| {
            b.read_account_scalar(READ_U64, a, 0);
        }
    );
    per_instruction!(
        "Instructions",
        "Clock slot",
        "sysvar read",
        |b: &mut ProgramBuilder, _s, _o, _a| {
            b.clock(CLOCK_SLOT);
        }
    );
    per_instruction!(
        "Instructions",
        "Clock timestamp",
        "sysvar read",
        |b: &mut ProgramBuilder, _s, _o, _a| {
            b.clock(CLOCK_UNIX_TIMESTAMP);
        }
    );

    // A boolean AND needs two booleans, so it gets its own probe.
    let per_and = harness.marginal(2, 22, |_, n| {
        let mut builder = ProgramBuilder::new();
        let left = builder.const_bool(true);
        let right = builder.const_bool(true);
        for _ in 0..n {
            builder.alu64(ALU64_BOOL_AND, left, right);
        }
        builder.require(left);
        Case {
            payload: builder.build().expect("builds"),
            accounts: Vec::new(),
            inputs: Vec::new(),
        }
    });
    record("Instructions", "Boolean and", per_and, "bool && bool");

    // Structured IF/ELSE branch taken (non-empty 1-op body; subtracts body `mov` cost).
    let per_branch_with_mov = harness.marginal(2, 22, |_, n| {
        let mut builder = ProgramBuilder::new();
        let cond = builder.const_bool(true);
        let a = builder.const_u64(3);
        let b_reg = builder.const_u64(5);
        for _ in 0..n {
            builder.if_else(
                cond,
                |t| {
                    t.mov(BANK_W64, b_reg, a);
                },
                |e| {
                    e.mov(BANK_W64, b_reg, a);
                },
            );
        }
        builder.require(cond);
        Case {
            payload: builder.build().expect("builds"),
            accounts: Vec::new(),
            inputs: Vec::new(),
        }
    });
    record(
        "Instructions",
        "Structured if/else branch",
        (per_branch_with_mov - per_move_cu).max(0.0),
        "IF + ELSE skip + ENDIF overhead",
    );

    // A dynamic-offset read takes its offset from a register.
    let per_dynamic_read = harness.marginal(2, 22, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let account = builder.account(ACCOUNT_STRICT_READONLY, None, None, 0);
        let offset = builder.const_u64(64);
        for _ in 0..n {
            builder.read_account_scalar_dyn(READ_U64, account, offset);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: vec![AccountMeta::new_readonly(harness.data[0], false)],
            inputs: Vec::new(),
        }
    });
    record(
        "Instructions",
        "Account data read, dynamic offset",
        per_dynamic_read,
        "offset from a register",
    );

    // SHA-256 of a 32-byte pubkey register.
    let per_sha256 = harness.marginal(1, 11, |_, n| {
        let mut builder = ProgramBuilder::new();
        let pk = builder.const_pubkey([0x42; 32]);
        for _ in 0..n {
            builder.sha256(&[Segment::Register(DATA_REG_PUBKEY, pk)]);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: Vec::new(),
            inputs: Vec::new(),
        }
    });
    record(
        "Instructions",
        "SHA-256 (32-byte input)",
        per_sha256,
        "sol_sha256 syscall into pk bank",
    );

    // Merkle proof verification (depth 4 sorted).
    let per_merkle = harness.marginal(1, 6, |_, n| {
        let leaf_bytes = [0x10; 32];
        let sib = [0x20; 32];
        let mut cur = leaf_bytes;
        let mut proof = Vec::with_capacity(128);
        for _ in 0..4 {
            proof.extend_from_slice(&sib);
            let (a, b) = if cur <= sib { (&cur, &sib) } else { (&sib, &cur) };
            cur = solana_sha256_hasher::hashv(&[a, b]).to_bytes();
        }
        let mut builder = ProgramBuilder::new();
        let leaf = builder.const_pubkey(leaf_bytes);
        let root = builder.const_pubkey(cur);
        let proof_reg = builder.const_bytes(&proof);
        for _ in 0..n {
            let ok = builder.verify_merkle(false, leaf, root, proof_reg);
            builder.require(ok);
        }
        Case {
            payload: builder.build().expect("builds"),
            accounts: Vec::new(),
            inputs: Vec::new(),
        }
    });
    record(
        "Instructions",
        "Merkle proof (depth 4, sorted)",
        per_merkle,
        "4 sorted SHA-256 levels + require",
    );

    // GUARD_SIGNER_GROUP per writable SPL token member.
    let per_guard_member = harness.marginal(2, 22, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let user = builder.account(ACCOUNT_SIGNER, None, None, 0);
        builder.account_groups(1);
        builder.guard_signer_group(0, 0, user, 0);
        let mut accounts = vec![AccountMeta::new_readonly(harness.signer, true)];
        accounts.extend(
            harness.token_vaults[..n]
                .iter()
                .map(|k| AccountMeta::new(*k, false)),
        );
        Case {
            payload: builder.build().expect("builds"),
            accounts,
            inputs: vec![n as u8],
        }
    });
    record(
        "Instructions",
        "Guard signer group, per token member",
        per_guard_member,
        "checks owner, delegate, close_authority + account overhead",
    );

    // PDA derivation runs the address search, which dominates any template that uses it.
    let per_pda = harness.marginal(1, 6, |_harness, n| {
        let mut builder = ProgramBuilder::new();
        let program = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let seed = builder.blob(b"seed");
        for _ in 0..n {
            builder.derive_pda(program, &[Segment::Literal(seed)]);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: vec![AccountMeta::new_readonly(system_program::id(), false)],
            inputs: Vec::new(),
        }
    });
    record(
        "Instructions",
        "PDA derivation",
        per_pda,
        "one literal seed, bump search",
    );

    // With the bump supplied, the same derivation runs once instead of searching down from 255.
    let per_create_pda = harness.marginal(1, 6, |_harness, n| {
        let mut builder = ProgramBuilder::new();
        let program = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let seed = builder.blob(b"seed");
        let canonical = Pubkey::find_program_address(&[b"seed"], &system_program::id()).1;
        let bump = builder.const_u64(canonical as u64);
        for _ in 0..n {
            builder.create_pda(program, bump, &[Segment::Literal(seed)]);
        }
        let flag = builder.const_bool(true);
        builder.require(flag);
        Case {
            payload: builder.build().expect("builds"),
            accounts: vec![AccountMeta::new_readonly(system_program::id(), false)],
            inputs: Vec::new(),
        }
    });
    record(
        "Instructions",
        "PDA derivation, supplied bump",
        per_create_pda,
        "one literal seed, no search",
    );

    // An assertion is its own dispatch, on top of the comparison that feeds it.
    let per_require = harness.marginal(1, 21, |_harness, n| {
        let mut builder = ProgramBuilder::new();
        let flag = builder.const_bool(true);
        for _ in 0..n {
            builder.require(flag);
        }
        Case {
            payload: builder.build().expect("builds"),
            accounts: Vec::new(),
            inputs: Vec::new(),
        }
    });
    record(
        "Instructions",
        "Assertion",
        per_require,
        "reads a bool register and continues",
    );

    // ---- cross-program invocations ----------------------------------------
    let per_cpi = harness.marginal(1, 11, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let to = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let amount = builder.const_u64(1);
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        for _ in 0..n {
            let cpi = builder.cpi(
                system,
                &[
                    (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                    (to, ACCOUNT_WRITABLE),
                ],
                &[
                    Segment::Literal(discriminator),
                    Segment::Register(DATA_REG_U64, amount),
                ],
            );
            builder.invoke(cpi, None);
        }
        Case {
            payload: builder.build().expect("builds"),
            accounts: vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(harness.signer, true),
                AccountMeta::new(harness.plain[0], false),
            ],
            inputs: Vec::new(),
        }
    });
    record(
        "Invocations",
        "Cross-program invocation",
        per_cpi,
        "System transfer, 2 accounts, 12 bytes",
    );

    let per_cpi_account = harness.marginal(2, 22, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let mut declared = vec![(from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE)];
        for _ in 0..n {
            let extra = builder.account(ACCOUNT_WRITABLE, None, None, 0);
            declared.push((extra, ACCOUNT_WRITABLE));
        }
        let amount = builder.const_u64(1);
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        let cpi = builder.cpi(
            system,
            &declared,
            &[
                Segment::Literal(discriminator),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        builder.invoke(cpi, None);
        let mut accounts = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(harness.signer, true),
        ];
        accounts.extend(harness.plain[..n].iter().map(|key| AccountMeta::new(*key, false)));
        Case {
            payload: builder.build().expect("builds"),
            accounts,
            inputs: Vec::new(),
        }
    });
    record(
        "Invocations",
        "Account passed to an invocation",
        per_cpi_account,
        "resolved and given a meta",
    );

    let per_cpi_byte = harness.marginal(12, 1_012, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let to = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        // A padded transfer: bincode ignores the trailing bytes, so only the size varies.
        let mut payload = vec![2u8, 0, 0, 0];
        payload.extend_from_slice(&1u64.to_le_bytes());
        payload.resize(n, 0);
        let blob = builder.blob(&payload);
        let cpi = builder.cpi(
            system,
            &[
                (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (to, ACCOUNT_WRITABLE),
            ],
            &[Segment::Literal(blob)],
        );
        builder.invoke(cpi, None);
        Case {
            payload: builder.build().expect("builds"),
            accounts: vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(harness.signer, true),
                AccountMeta::new(harness.plain[0], false),
            ],
            inputs: Vec::new(),
        }
    });
    record(
        "Invocations",
        "Byte of invocation data",
        per_cpi_byte,
        "measured across 1,000 extra bytes",
    );

    // ---- batch ------------------------------------------------------------
    let per_row_empty = harness.marginal(1, 21, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let row = builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
        builder.batch(30, 0);
        builder.for_each(|body| {
            let key = body.account_key(row);
            let same = body.eq_fixed(false, false, key, key);
            body.require(same);
        });
        Case {
            payload: builder.build().expect("builds"),
            accounts: harness.plain[..n]
                .iter()
                .map(|key| AccountMeta::new_readonly(*key, false))
                .collect(),
            inputs: Vec::new(),
        }
    });
    record(
        "Batches",
        "Iteration, three instructions",
        per_row_empty,
        "one account read, compare, assert",
    );

    let per_row_cpi = harness.marginal(1, 11, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let row = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
        builder.batch(30, 0);
        let amount = builder.const_u64(1);
        builder.mark_carry_limits();
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        let cpi = builder.cpi(
            system,
            &[
                (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (row, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(discriminator),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        builder.for_each(|body| {
            body.invoke(cpi, None);
        });
        let mut accounts = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(harness.signer, true),
        ];
        accounts.extend(harness.plain[..n].iter().map(|key| AccountMeta::new(*key, false)));
        Case {
            payload: builder.build().expect("builds"),
            accounts,
            inputs: Vec::new(),
        }
    });
    record(
        "Batches",
        "Iteration with one invocation",
        per_row_cpi,
        "the shape a payroll run repeats",
    );

    const HOIST_ROWS: usize = 20;
    let per_fixed_account_per_row = harness.marginal(2, 8, |harness, n| {
        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let row = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
        let spare: Vec<u8> = (0..n - 2)
            .map(|_| builder.account(ACCOUNT_STRICT_READONLY, None, None, 0))
            .collect();
        builder.batch(HOIST_ROWS as u8, 0);
        let amount = builder.const_u64(1);
        builder.mark_carry_limits();
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        let mut cpi_accounts = vec![
            (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (row, ACCOUNT_WRITABLE),
        ];
        cpi_accounts.extend(spare.iter().map(|account| (*account, 0)));
        let cpi = builder.cpi(
            system,
            &cpi_accounts,
            &[
                Segment::Literal(discriminator),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        builder.for_each(|body| {
            body.invoke(cpi, None);
        });
        let mut accounts = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(harness.signer, true),
        ];
        accounts.extend(
            harness.plain[32..32 + n - 2]
                .iter()
                .map(|key| AccountMeta::new_readonly(*key, false)),
        );
        accounts.extend(
            harness.plain[..HOIST_ROWS]
                .iter()
                .map(|key| AccountMeta::new(*key, false)),
        );
        Case {
            payload: builder.build().expect("builds"),
            accounts,
            inputs: Vec::new(),
        }
    });
    record(
        "Batches",
        "Fixed invocation account, per iteration",
        per_fixed_account_per_row / HOIST_ROWS as f64,
        "resolved again every row",
    );

    // BVM2 eliminates per-iteration register snapshotting via `carry_limit_*` static partitioning:
    // extra pre-loop registers cost 0.00 CU per loop iteration.
    let per_row_at = |harness: &mut Harness, registers: usize| {
        harness.marginal(2, 20, |harness, rows| {
            let mut builder = ProgramBuilder::new();
            let row = builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
            for value in 0..registers {
                builder.const_u64(value as u64);
            }
            builder.mark_carry_limits();
            builder.batch(rows as u8, 0);
            builder.for_each(|body| {
                let key = body.account_key(row);
                let same = body.eq_fixed(false, false, key, key);
                body.require(same);
            });
            Case {
                payload: builder.build().expect("builds"),
                accounts: harness.plain[..rows]
                    .iter()
                    .map(|key| AccountMeta::new_readonly(*key, false))
                    .collect(),
                inputs: Vec::new(),
            }
        })
    };
    let few = per_row_at(&mut harness, 4);
    let many = per_row_at(&mut harness, 40);
    record(
        "Batches",
        "Declared register, per iteration",
        (many - few) / 36.0,
        "zero-snapshot carry_limit_* partitioning (0 CU/iter)",
    );

    // ---- Phase 2: PolicyVault, Grant & Dutch bounty -----------------------
    let (create_grant_cu, run_grant_empty_cu, close_grant_cu) = harness.measure_grant(
        empty_template(),
        16,
        &[],
        0,
        |_, _| Vec::new(),
        Vec::new(),
    );
    record(
        "Run",
        "CreateGrant (16B state)",
        create_grant_cu as f64,
        "derives vault & grant PDAs, creates 216B grant account",
    );
    record(
        "Run",
        "RunAsGrant, empty vault template",
        run_grant_empty_cu as f64,
        "validates grant + vault PDAs, runs one assertion",
    );
    record(
        "Run",
        "CloseGrant (owner)",
        close_grant_cu as f64,
        "zeroes 216B grant account and refunds rent",
    );

    let voi_tpl = Pubkey::new_unique();
    let (voi_vault, voi_bump) = Pubkey::find_program_address(
        &[
            VAULT_SEED,
            harness.signer.as_ref(),
            voi_tpl.as_ref(),
            &0u16.to_le_bytes(),
        ],
        &ID,
    );
    harness.context.account_store.borrow_mut().insert(
        voi_vault,
        Account::new(1_000_000_000, 0, &system_program::id()),
    );
    let mut voi_data = vec![2u8, 0, 0, 0];
    voi_data.extend_from_slice(&1_000u64.to_le_bytes());
    let voi_res = harness.context.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(harness.signer, true),
            AccountMeta::new(voi_vault, false),
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(voi_vault, false),
            AccountMeta::new(harness.plain[0], false),
        ],
        data: encode_vault_owner_invoke(&voi_tpl.to_bytes(), 0, voi_bump, None, &voi_data),
    });
    assert!(
        voi_res.program_result.is_ok(),
        "vault owner invoke failed: {voi_res:#?}"
    );
    record(
        "Run",
        "VaultOwnerInvoke (System transfer)",
        voi_res.compute_units_consumed as f64,
        "owner escape hatch signing CPI with PolicyVault PDA",
    );

    let per_read_bp = harness.marginal_grant(
        2,
        22,
        0,
        &42u64.to_le_bytes(),
        0,
        |n| {
            let mut b = ProgramBuilder::new();
            for _ in 0..n {
                b.read_bound_param_scalar(READ_U64, 0);
            }
            let ok = b.const_bool(true);
            b.require(ok);
            b.build().expect("builds")
        },
        |_, _| Vec::new(),
    );
    record(
        "Instructions",
        "Read bound param (u64)",
        per_read_bp,
        "u64 at a fixed offset in bound_params",
    );

    let per_read_gs = harness.marginal_grant(
        2,
        22,
        16,
        &[],
        0,
        |n| {
            let mut b = ProgramBuilder::new();
            for _ in 0..n {
                b.read_grant_state(READ_U64, 0);
            }
            let ok = b.const_bool(true);
            b.require(ok);
            b.build().expect("builds")
        },
        |_, _| Vec::new(),
    );
    record(
        "Instructions",
        "Read grant state (u64)",
        per_read_gs,
        "u64 from inline grant.state buffer",
    );

    let per_write_gs = harness.marginal_grant(
        2,
        22,
        16,
        &[],
        0,
        |n| {
            let mut b = ProgramBuilder::new();
            let v = b.const_u64(7);
            for _ in 0..n {
                b.write_grant_state(READ_U64, 0, v);
            }
            let ok = b.const_bool(true);
            b.require(ok);
            b.build().expect("builds")
        },
        |_, _| Vec::new(),
    );
    record(
        "Instructions",
        "Write grant state (u64)",
        per_write_gs,
        "u64 into inline grant.state buffer",
    );

    let per_dutch = harness.marginal_grant(
        1,
        11,
        0,
        &[],
        1_000,
        |n| {
            let mut b = ProgramBuilder::new();
            let min = b.const_u64(10_000);
            let max = b.const_u64(50_000);
            let dur = b.const_u64(100);
            for _ in 0..n {
                b.dutch_bounty(min, max, dur, None);
            }
            let ok = b.const_bool(true);
            b.require(ok);
            b.build().expect("builds")
        },
        |_, _| Vec::new(),
    );
    record(
        "Instructions",
        "Dutch bounty (linear ramp)",
        per_dutch,
        "OP_DUTCH_BOUNTY midpoint mul64+divlu + clock read",
    );

    let per_vault_cpi = harness.marginal_grant(
        1,
        11,
        0,
        &[],
        0,
        |n| {
            let mut b = ProgramBuilder::new();
            let system = b.account(
                ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
                Some(system_program::id().to_bytes()),
                None,
                0,
            );
            let from = b.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
            let to = b.account(ACCOUNT_WRITABLE, None, None, 0);
            let amount = b.const_u64(1);
            let disc = b.blob(&[2, 0, 0, 0]);
            for _ in 0..n {
                let cpi = b.cpi(
                    system,
                    &[
                        (from, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE),
                        (to, ACCOUNT_WRITABLE),
                    ],
                    &[
                        Segment::Literal(disc),
                        Segment::Register(DATA_REG_U64, amount),
                    ],
                );
                b.invoke_vault_signed(cpi, None);
            }
            b.build().expect("builds")
        },
        |vault, plain| {
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(vault, false),
                AccountMeta::new(plain[0], false),
            ]
        },
    );
    record(
        "Invocations",
        "Vault-signed invocation",
        per_vault_cpi,
        "System transfer signed by PolicyVault PDA",
    );

    let mut out = serde_json::Map::new();
    for (group, name, value, note) in &rows {
        let mut entry = serde_json::Map::new();
        entry.insert("group".into(), group.clone().into());
        let rounded = if *value < 10.0 {
            serde_json::Value::from((value * 100.0).round() / 100.0)
        } else {
            serde_json::Value::from(value.round() as i64)
        };
        entry.insert("computeUnits".into(), rounded);
        entry.insert("note".into(), note.clone().into());
        out.insert(name.clone(), entry.into());
        eprintln!("{group:12} {name:38} {:>8.2} CU  ({note})", value);
    }
    if std::env::var("UPDATE_BENCHMARKS").as_deref() == Ok("1") {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/cu-profile.json");
        std::fs::write(
            path,
            format!("{}\n", serde_json::to_string_pretty(&out).unwrap()),
        )
        .expect("write cu profile");
    }
}
