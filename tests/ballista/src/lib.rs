pub mod cases;

#[cfg(test)]
mod benchmarks;
#[cfg(test)]
mod ceilings;
#[cfg(test)]
mod fuzz;
#[cfg(test)]
mod pda_equivalence;
#[cfg(test)]
mod phases;
#[cfg(test)]
mod profile;

#[cfg(test)]
mod tests {
    mod account_groups;
    mod bvm2_sbf;
    mod compiler_fuzz;
    mod critic_loops;
    mod phase2_vaults;
    mod phase3_fees;
    mod property_findings;
    mod register_reuse;

    use std::{cell::RefCell, collections::HashMap, rc::Rc};

    use ballista_common::{
        instruction::{
            encode_begin_template, encode_cancel_template, encode_close_template,
            encode_create_template, encode_finalize_template, encode_run, encode_run_checked,
            encode_run_inline, encode_write_template_chunk, RunFlags,
        },
        template::{
            ProgramBuilder, ProgramView, Segment, TemplateAccount, ACCOUNT_EXECUTABLE,
            ACCOUNT_SIGNER, ACCOUNT_STRICT_READONLY, ACCOUNT_WRITABLE, ALU64_ADD_U64,
            ALU64_SUB_U64, BANK_W64, CLOCK_SLOT, CLOCK_UNIX_TIMESTAMP, CMP_EQ, CMP_GTE, CMP_LTE,
            CMP_NE, DATA_REG_PUBKEY, DATA_REG_U64, FEE_CONFIG_SEED, INPUT_BOOL, INPUT_U64,
            MAX_CPI_DATA_LEN, MAX_LOOPS, MAX_PDA_SEEDS, MAX_ROW_INPUTS, OP_REPEAT,
            PROGRAM_FLAG_EMIT_EVENT, READ_I32, READ_U64, SYSTEM_PROGRAM_ADDRESS,
            TEMPLATE_ACCOUNT_HEADER_LEN,
        },
    };
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use mollusk_svm::{
        program::loader_keys::LOADER_V3,
        result::types::{TransactionProgramResult, TransactionResult},
        Mollusk, MolluskContext,
    };
    use mollusk_svm_programs_memo::memo;
    use mollusk_svm_programs_token::{associated_token, token};
    use solana_account::{Account, ReadableAccount};
    use solana_instruction::{AccountMeta, Instruction};
    use solana_program_option::COption;
    use solana_pubkey::{pubkey, Pubkey};
    use solana_sdk_ids::{system_program, sysvar};
    use solana_svm_log_collector::LogCollector;
    use spl_token_interface::state::{Account as TokenAccount, AccountState, Mint};

    const BALLISTA_ELF: &[u8] = include_bytes!("../../../target/deploy/ballista.so");
    const ID: Pubkey = pubkey!("BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR");
    const TEMPLATE_SEED: &[u8] = b"template";

    #[test]
    fn single_transfer_create_run_and_rejections() {
        let creator = Pubkey::new_unique();
        let runner = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator, runner], 10_000_000_000);
        accounts.insert(recipient, Account::new(1_000_000, 0, &system_program::id()));
        let context = context(accounts);

        let payload = system_transfer_template(None, true);
        let create = create_template_instruction(creator, 1, &payload);
        let create_result = context.process_instruction(&create);
        assert!(create_result.program_result.is_ok(), "{create_result:#?}");

        let (template, _) = find_template_pda(&creator, 1);
        let amount = 250_000u64;
        let mut input = vec![1u8];
        input.extend_from_slice(&amount.to_le_bytes());

        let before_runner = lamports(&context, runner);
        let before_recipient = lamports(&context, recipient);
        let run = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(runner, true),
                AccountMeta::new(recipient, false),
            ],
            &input,
        );
        let run_result = context.process_instruction(&run);
        assert!(run_result.program_result.is_ok(), "{run_result:#?}");
        assert_eq!(lamports(&context, runner), before_runner - amount);
        assert_eq!(lamports(&context, recipient), before_recipient + amount);
        eprintln!(
            "single transfer compute units: {}",
            run_result.compute_units_consumed
        );

        let mut false_guard = vec![0u8];
        false_guard.extend_from_slice(&amount.to_le_bytes());
        let guard_fail = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(runner, true),
                AccountMeta::new(recipient, false),
            ],
            &false_guard,
        );
        let guard_result = context.process_instruction(&guard_fail);
        assert!(guard_result.program_result.is_err());
        assert_eq!(lamports(&context, recipient), before_recipient + amount);

        let missing_signer = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(runner, false),
                AccountMeta::new(recipient, false),
            ],
            &input,
        );
        assert!(context
            .process_instruction(&missing_signer)
            .program_result
            .is_err());

        let readonly_destination = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(runner, true),
                AccountMeta::new_readonly(recipient, false),
            ],
            &input,
        );
        assert!(context
            .process_instruction(&readonly_destination)
            .program_result
            .is_err());

        let wrong_program_address = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new(runner, true),
                AccountMeta::new(recipient, false),
            ],
            &input,
        );
        assert!(context
            .process_instruction(&wrong_program_address)
            .program_result
            .is_err());

        let finalized_write = write_template_chunk_instruction(creator, template, 0, &[9]);
        assert!(context
            .process_instruction(&finalized_write)
            .program_result
            .is_err());
    }

    #[test]
    fn chunked_upload_resume_wrong_offsets_hash_and_cancel() {
        let creator = Pubkey::new_unique();
        let wrong_creator = Pubkey::new_unique();
        let context = context(funded_accounts([creator, wrong_creator], 10_000_000_000));
        let payload = system_transfer_template(None, false);
        let hash = template_hash(&payload);
        let (template, _) = find_template_pda(&creator, 10);

        let begin = begin_template_instruction(creator, 10, payload.len() as u32, hash);
        assert!(context.process_instruction(&begin).program_result.is_ok());
        let incomplete_finalize = finalize_template_instruction(creator, template);
        assert!(context
            .process_instruction(&incomplete_finalize)
            .program_result
            .is_err());
        let wrong_offset = write_template_chunk_instruction(creator, template, 1, &payload[..17]);
        assert!(context
            .process_instruction(&wrong_offset)
            .program_result
            .is_err());
        let wrong_author =
            write_template_chunk_instruction(wrong_creator, template, 0, &payload[..17]);
        assert!(context
            .process_instruction(&wrong_author)
            .program_result
            .is_err());

        let first = write_template_chunk_instruction(creator, template, 0, &payload[..17]);
        let second = write_template_chunk_instruction(creator, template, 17, &payload[17..]);
        assert!(context.process_instruction(&first).program_result.is_ok());
        assert!(context.process_instruction(&second).program_result.is_ok());
        assert!(context
            .process_instruction(&finalize_template_instruction(creator, template))
            .program_result
            .is_ok());

        let bad_payload = system_transfer_template(Some(1), false);
        let (bad_template, _) = find_template_pda(&creator, 11);
        assert!(context
            .process_instruction(&begin_template_instruction(
                creator,
                11,
                bad_payload.len() as u32,
                [7; 32],
            ))
            .program_result
            .is_ok());
        assert!(context
            .process_instruction(&write_template_chunk_instruction(
                creator,
                bad_template,
                0,
                &bad_payload,
            ))
            .program_result
            .is_ok());
        assert!(context
            .process_instruction(&finalize_template_instruction(creator, bad_template))
            .program_result
            .is_err());

        let before_cancel = lamports(&context, creator);
        assert!(context
            .process_instruction(&cancel_template_instruction(creator, bad_template))
            .program_result
            .is_ok());
        assert!(lamports(&context, creator) > before_cancel);
    }

    #[test]
    fn thirty_recipient_batch_bounds_and_atomic_rollback() {
        let creator = Pubkey::new_unique();
        let runner = Pubkey::new_unique();
        let recipients: Vec<_> = (0..31).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, runner], 10_000_000_000);
        for recipient in &recipients {
            accounts.insert(*recipient, Account::new(0, 0, &system_program::id()));
        }
        let context = context(accounts);
        let payload = system_transfer_template(Some(30), false);
        assert!(context
            .process_instruction(&create_template_instruction(creator, 20, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 20);

        let eight_amount = 5_000u64;
        let mut eight_metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(runner, true),
        ];
        eight_metas.extend(
            recipients[..8]
                .iter()
                .map(|recipient| AccountMeta::new(*recipient, false)),
        );
        let eight_result = context.process_instruction(&run_instruction(
            template,
            eight_metas,
            &eight_amount.to_le_bytes(),
        ));
        assert!(eight_result.program_result.is_ok(), "{eight_result:#?}");
        eprintln!(
            "8 transfer compute units: {}",
            eight_result.compute_units_consumed
        );

        let amount = 10_000u64;
        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(runner, true),
        ];
        metas.extend(
            recipients[..30]
                .iter()
                .map(|recipient| AccountMeta::new(*recipient, false)),
        );
        let result =
            context.process_instruction(&run_instruction(template, metas, &amount.to_le_bytes()));
        assert!(result.program_result.is_ok(), "{result:#?}");
        for (index, recipient) in recipients[..30].iter().enumerate() {
            let expected = amount + if index < 8 { eight_amount } else { 0 };
            assert_eq!(lamports(&context, *recipient), expected);
        }
        eprintln!(
            "30 transfer compute units: {}",
            result.compute_units_consumed
        );

        let mut excessive = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(runner, true),
        ];
        excessive.extend(
            recipients
                .iter()
                .map(|recipient| AccountMeta::new(*recipient, false)),
        );
        assert!(context
            .process_instruction(&run_instruction(template, excessive, &amount.to_le_bytes()))
            .program_result
            .is_err());

        let rollback_runner = Pubkey::new_unique();
        let rollback_a = Pubkey::new_unique();
        let rollback_b = Pubkey::new_unique();
        context
            .account_store
            .borrow_mut()
            .insert(rollback_runner, Account::new(100, 0, &system_program::id()));
        context
            .account_store
            .borrow_mut()
            .insert(rollback_a, Account::new(0, 0, &system_program::id()));
        context
            .account_store
            .borrow_mut()
            .insert(rollback_b, Account::new(0, 0, &system_program::id()));
        let rollback = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(rollback_runner, true),
                AccountMeta::new(rollback_a, false),
                AccountMeta::new(rollback_b, false),
            ],
            &75u64.to_le_bytes(),
        );
        assert!(context
            .process_instruction(&rollback)
            .program_result
            .is_err());
        assert_eq!(lamports(&context, rollback_runner), 100);
        assert_eq!(lamports(&context, rollback_a), 0);
        assert_eq!(lamports(&context, rollback_b), 0);
    }

    #[test]
    fn existing_account_token_batch() {
        let creator = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let source = Pubkey::new_unique();
        let destinations: Vec<_> = (0..8).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, authority], 10_000_000_000);
        accounts.insert(
            source,
            token::create_account_for_token_account(token_account_state(mint, authority, 1_000_000)),
        );
        for destination in &destinations {
            accounts.insert(
                *destination,
                token::create_account_for_token_account(token_account_state(mint, *destination, 0)),
            );
        }
        let context = context(accounts);
        let payload = token_transfer_template(8);
        assert!(context
            .process_instruction(&create_template_instruction(creator, 30, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 30);
        let mut metas = vec![
            AccountMeta::new_readonly(token::ID, false),
            AccountMeta::new(source, false),
            AccountMeta::new_readonly(authority, true),
        ];
        metas.extend(
            destinations
                .iter()
                .map(|destination| AccountMeta::new(*destination, false)),
        );
        let amount = 12_500u64;
        let result =
            context.process_instruction(&run_instruction(template, metas, &amount.to_le_bytes()));
        assert!(result.program_result.is_ok(), "{result:#?}");
        assert_eq!(token_amount(&context, source), 1_000_000 - amount * 8);
        for destination in destinations {
            assert_eq!(token_amount(&context, destination), amount);
        }

        let wrong_owner = Pubkey::new_unique();
        context.account_store.borrow_mut().insert(
            wrong_owner,
            Account::new(1_000_000, 165, &system_program::id()),
        );
        let wrong_owner_run = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new(source, false),
                AccountMeta::new_readonly(authority, true),
                AccountMeta::new(wrong_owner, false),
            ],
            &amount.to_le_bytes(),
        );
        let wrong_owner_result = context.process_instruction(&wrong_owner_run);
        // Runtime account 3 fails its owner constraint: AccountConstraintFailed (6023) with index 3.
        assert_eq!(
            custom_code(&wrong_owner_result),
            Some((3 << 16) | 6023),
            "{wrong_owner_result:#?}"
        );
    }

    #[test]
    fn stride_two_conditional_non_idempotent_ata_create_then_transfer() {
        let creator = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let source = Pubkey::new_unique();
        let owner_missing = Pubkey::new_unique();
        let owner_existing = Pubkey::new_unique();
        let (missing_ata, _) = associated_token::create_account_for_associated_token_account(
            token_account_state(mint, owner_missing, 0),
        );
        let (existing_ata, existing_account) =
            associated_token::create_account_for_associated_token_account(token_account_state(
                mint,
                owner_existing,
                0,
            ));
        let mut accounts = funded_accounts(
            [creator, authority, owner_missing, owner_existing],
            10_000_000_000,
        );
        accounts.insert(
            mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::Some(authority),
                supply: 1_000_000,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
        accounts.insert(
            source,
            token::create_account_for_token_account(token_account_state(mint, authority, 1_000_000)),
        );
        accounts.insert(existing_ata, existing_account);
        let context = context(accounts);

        let payload = ata_then_transfer_template(4);
        assert!(context
            .process_instruction(&create_template_instruction(creator, 31, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 31);
        let amount = 8_000u64;
        let result = context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(associated_token::ID, false),
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(creator, true),
                AccountMeta::new(source, false),
                AccountMeta::new_readonly(authority, true),
                AccountMeta::new_readonly(mint, false),
                AccountMeta::new_readonly(owner_missing, false),
                AccountMeta::new(missing_ata, false),
                AccountMeta::new_readonly(owner_existing, false),
                AccountMeta::new(existing_ata, false),
            ],
            &amount.to_le_bytes(),
        ));
        assert!(result.program_result.is_ok(), "{result:#?}");
        assert_eq!(token_amount(&context, missing_ata), amount);
        assert_eq!(token_amount(&context, existing_ata), amount);
        assert_eq!(token_amount(&context, source), 1_000_000 - amount * 2);

        let source_before_mismatch = token_amount(&context, source);
        let mismatched_owner_and_ata = context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(associated_token::ID, false),
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(creator, true),
                AccountMeta::new(source, false),
                AccountMeta::new_readonly(authority, true),
                AccountMeta::new_readonly(mint, false),
                AccountMeta::new_readonly(owner_existing, false),
                AccountMeta::new(missing_ata, false),
            ],
            &amount.to_le_bytes(),
        ));
        assert!(mismatched_owner_and_ata.program_result.is_err());
        assert_eq!(token_amount(&context, source), source_before_mismatch);
    }

    #[test]
    fn carried_sum_enforces_a_budget_across_rows() {
        let creator = Pubkey::new_unique();
        let rows: Vec<Pubkey> = (0..3).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        for (index, row) in rows.iter().enumerate() {
            accounts.insert(
                *row,
                Account::new((index as u64 + 1) * 100, 0, &system_program::id()),
            );
        }
        let context = context(accounts);

        let build = |min_iterations: u8| {
            let mut builder = ProgramBuilder::new();
            let row = builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
            builder.batch(3, min_iterations);
            let budget_input = builder.input(INPUT_U64, 0);
            let budget = builder.load_input(budget_input);
            let total = builder.const_u64(0);
            builder.mark_carry_limits();
            builder.for_each(|body| {
                let lamports = body.account_lamports(row);
                let sum = body.alu64(ALU64_ADD_U64, total, lamports);
                body.mov(BANK_W64, total, sum);
            });
            let within = builder.cmp64(CMP_LTE, total, budget);
            let req_pc = builder.pc() as u32;
            builder.require(within);
            let payload = builder.build().expect("builds");
            ProgramView::parse(&payload)
                .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
                .expect("verifies");
            (payload, req_pc)
        };

        let (payload, req_pc) = build(0);
        assert!(context
            .process_instruction(&create_template_instruction(creator, 50, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 50);
        let metas: Vec<AccountMeta> = rows
            .iter()
            .map(|row| AccountMeta::new_readonly(*row, false))
            .collect();

        let exact = context.process_instruction(&run_instruction(
            template,
            metas.clone(),
            &600u64.to_le_bytes(),
        ));
        assert!(exact.program_result.is_ok(), "{exact:#?}");

        let short = context.process_instruction(&run_instruction(
            template,
            metas.clone(),
            &599u64.to_le_bytes(),
        ));
        assert_eq!(
            custom_code(&short),
            Some((req_pc << 16) | 6018),
            "{short:#?}"
        );

        let empty = context.process_instruction(&run_instruction(
            template,
            Vec::new(),
            &0u64.to_le_bytes(),
        ));
        assert!(
            empty.program_result.is_ok(),
            "zero rows leave the total at zero"
        );

        let (payload, _) = build(1);
        assert!(context
            .process_instruction(&create_template_instruction(creator, 51, &payload))
            .program_result
            .is_ok());
        let (strict, _) = find_template_pda(&creator, 51);
        let rejected = context.process_instruction(&run_instruction(
            strict,
            Vec::new(),
            &0u64.to_le_bytes(),
        ));
        assert_eq!(custom_code(&rejected), Some(6012), "{rejected:#?}");
        let one_row = context.process_instruction(&run_instruction(
            strict,
            metas[..1].to_vec(),
            &100u64.to_le_bytes(),
        ));
        assert!(one_row.program_result.is_ok(), "{one_row:#?}");
    }

    #[test]
    fn dynamic_offset_reads_use_the_register_value() {
        let creator = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let token_account = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        accounts.insert(
            token_account,
            token::create_account_for_token_account(token_account_state(mint, authority, 4_242)),
        );
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let holder = builder.account(
            ACCOUNT_STRICT_READONLY,
            None,
            Some(token::ID.to_bytes()),
            0,
        );
        let offset_input = builder.input(INPUT_U64, 0);
        let expected_input = builder.input(INPUT_U64, 0);
        let offset = builder.load_input(offset_input);
        let expected = builder.load_input(expected_input);
        let read_pc = builder.pc() as u32;
        let value = builder.read_account_scalar_dyn(READ_U64, holder, offset);
        let matches = builder.cmp64(CMP_EQ, value, expected);
        let req_pc = builder.pc() as u32;
        builder.require(matches);
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 52, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 52);
        let metas = vec![AccountMeta::new_readonly(token_account, false)];
        let inputs = |offset: u64, expected: u64| {
            let mut bytes = offset.to_le_bytes().to_vec();
            bytes.extend_from_slice(&expected.to_le_bytes());
            bytes
        };

        let amount_at_64 = context.process_instruction(&run_instruction(
            template,
            metas.clone(),
            &inputs(64, 4_242),
        ));
        assert!(amount_at_64.program_result.is_ok(), "{amount_at_64:#?}");

        let misaligned = context.process_instruction(&run_instruction(
            template,
            metas.clone(),
            &inputs(65, 4_242),
        ));
        assert_eq!(
            custom_code(&misaligned),
            Some((req_pc << 16) | 6018),
            "{misaligned:#?}"
        );

        let past_the_end =
            context.process_instruction(&run_instruction(template, metas, &inputs(200, 0)));
        assert_eq!(
            custom_code(&past_the_end),
            Some((read_pc << 16) | 6011),
            "{past_the_end:#?}"
        );
    }

    #[test]
    fn return_data_is_readable_right_after_the_invoke_that_set_it() {
        let creator = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator, payer, recipient], 10_000_000_000);
        accounts.insert(
            mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::Some(authority),
                supply: 0,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let token_program = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(token::ID.to_bytes()),
            None,
            0,
        );
        let mint_account = builder.account(
            ACCOUNT_STRICT_READONLY,
            None,
            Some(token::ID.to_bytes()),
            82,
        );
        let literal = builder.blob(&[21]);
        let cpi = builder.cpi(
            token_program,
            &[(mint_account, 0)],
            &[Segment::Literal(literal)],
        );
        builder.invoke(cpi, None);
        let raw = builder.capture_return_data(Some(token_program));
        let size = builder.read_bytes(READ_U64, raw, 0);
        let expected = builder.const_u64(165);
        let same = builder.cmp64(CMP_EQ, size, expected);
        builder.require(same);
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 60, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 60);
        let result = context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new_readonly(mint, false),
            ],
            &[],
        ));
        assert!(result.program_result.is_ok(), "{result:#?}");

        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let source = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let destination = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let mut data = vec![2, 0, 0, 0];
        data.extend_from_slice(&1u64.to_le_bytes());
        let literal = builder.blob(&data);
        let cpi = builder.cpi(
            system,
            &[
                (source, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (destination, ACCOUNT_WRITABLE),
            ],
            &[Segment::Literal(literal)],
        );
        builder.invoke(cpi, None);
        let cap_pc = builder.pc() as u32;
        let raw = builder.capture_return_data(None);
        let value = builder.read_bytes(READ_U64, raw, 0);
        let same = builder.cmp64(CMP_EQ, value, value);
        builder.require(same);
        let payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 61, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 61);
        let result = context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(payer, true),
                AccountMeta::new(recipient, false),
            ],
            &[],
        ));
        // MissingReturnData = 6021 at cap_pc.
        assert_eq!(
            custom_code(&result),
            Some((cap_pc << 16) | 6021),
            "{result:#?}"
        );
    }

    #[test]
    fn event_flag_does_not_change_run_semantics() {
        let creator = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        let mut context = context(funded_accounts([creator, payer, recipient], 10_000_000_000));
        let logger = LogCollector::new_ref();
        context.mollusk.logger = Some(logger.clone());

        let mut builder = ProgramBuilder::new();
        builder.flags(PROGRAM_FLAG_EMIT_EVENT);
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let source = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let destination = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let amount = builder.const_u64(1_000);
        let literal = builder.blob(&[2, 0, 0, 0]);
        let cpi = builder.cpi(
            system,
            &[
                (source, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (destination, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(literal),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        builder.invoke(cpi, None);
        let payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 62, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 62);
        let before = lamports(&context, recipient);
        let result = context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(payer, true),
                AccountMeta::new(recipient, false),
            ],
            &[],
        ));
        assert!(result.program_result.is_ok(), "{result:#?}");
        assert_eq!(lamports(&context, recipient), before + 1_000);
        // 48-byte BEV2: magic(4) | ver(2) | origin(0=stored) | iterations(0) | expanded(1) | executed_le(1u64) | template(32).
        let mut event = b"BEV2".to_vec();
        event.extend_from_slice(&[2, 0, 0, 1]);
        event.extend_from_slice(&1u64.to_le_bytes());
        event.extend_from_slice(template.as_ref());
        assert_eq!(event.len(), 48);
        assert_eq!(program_data_slices(&logger), vec![vec![event]]);
        eprintln!(
            "transfer with BEV2 event compute units: {}",
            result.compute_units_consumed
        );
    }

    #[test]
    fn create_template_succeeds_on_a_prefunded_pda() {
        let creator = Pubkey::new_unique();
        let (dusted, _) = find_template_pda(&creator, 77);
        let (overfunded, _) = find_template_pda(&creator, 78);
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        accounts.insert(dusted, Account::new(1, 0, &system_program::id()));
        accounts.insert(
            overfunded,
            Account::new(5_000_000_000, 0, &system_program::id()),
        );
        let context = context(accounts);
        let payload = system_transfer_template(None, false);

        let result =
            context.process_instruction(&create_template_instruction(creator, 77, &payload));
        assert!(result.program_result.is_ok(), "{result:#?}");
        {
            let store = context.account_store.borrow();
            let account = store.get(&dusted).expect("template account");
            assert_eq!(account.owner(), &ID);
            let decoded = TemplateAccount::parse(account.data()).expect("template parses");
            assert!(decoded.finalized_program().is_ok());
        }

        let before = lamports(&context, creator);
        let result =
            context.process_instruction(&create_template_instruction(creator, 78, &payload));
        assert!(result.program_result.is_ok(), "{result:#?}");
        assert_eq!(lamports(&context, creator), before);
        assert_eq!(lamports(&context, overfunded), 5_000_000_000);

        let (chunked, _) = find_template_pda(&creator, 79);
        context
            .account_store
            .borrow_mut()
            .insert(chunked, Account::new(1, 0, &system_program::id()));
        let hash = template_hash(&payload);
        assert!(context
            .process_instruction(&begin_template_instruction(
                creator,
                79,
                payload.len() as u32,
                hash
            ))
            .program_result
            .is_ok());
        assert!(context
            .process_instruction(&write_template_chunk_instruction(
                creator, chunked, 0, &payload
            ))
            .program_result
            .is_ok());
        assert!(context
            .process_instruction(&finalize_template_instruction(creator, chunked))
            .program_result
            .is_ok());
    }

    #[test]
    fn many_large_cpis_fit_in_the_default_heap() {
        let creator = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let rows: Vec<Pubkey> = (0..58).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, payer], 10_000_000_000);
        for row in &rows {
            accounts.insert(*row, Account::new(0, 0, &system_program::id()));
        }
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let source = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let recipient = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
        builder.batch(58, 0);
        let mut data = vec![2, 0, 0, 0];
        data.extend_from_slice(&0u64.to_le_bytes());
        data.resize(1_000, 0);
        let literal = builder.blob(&data);
        let cpi = builder.cpi(
            system,
            &[
                (source, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (recipient, ACCOUNT_WRITABLE),
            ],
            &[Segment::Literal(literal)],
        );
        builder.for_each(|body| {
            body.invoke(cpi, None);
        });
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");

        assert!(context
            .process_instruction(&create_template_instruction(creator, 40, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 40);
        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(payer, true),
        ];
        metas.extend(rows.iter().map(|row| AccountMeta::new(*row, false)));
        let result = context.process_instruction(&run_instruction(template, metas, &[]));
        assert!(result.program_result.is_ok(), "{result:#?}");
        eprintln!(
            "58 transfers with 1000-byte data compute units: {}",
            result.compute_units_consumed
        );
    }

    #[test]
    fn pda_derivation_in_every_row_fits_in_the_default_heap() {
        let creator = Pubkey::new_unique();
        // 35 rows * 2 PDA derivations * 5,000 WC-CU = ~361,000 <= 400,000 static WC-CU cap.
        let rows: Vec<Pubkey> = (0..35).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        for row in &rows {
            accounts.insert(*row, Account::new(0, 0, &system_program::id()));
        }
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let row = builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
        builder.batch(35, 0);
        builder.for_each(|body| {
            let key = body.account_key(row);
            let seeds = vec![Segment::Register(DATA_REG_PUBKEY, key); MAX_PDA_SEEDS];
            let first = body.derive_pda(system, &seeds);
            let second = body.derive_pda(system, &seeds[..1]);
            let first_differs = body.eq_fixed(false, true, first, key);
            let second_differs = body.eq_fixed(false, true, second, key);
            body.require(first_differs);
            body.require(second_differs);
        });
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");

        assert!(context
            .process_instruction(&create_template_instruction(creator, 41, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 41);
        let mut metas = vec![AccountMeta::new_readonly(system_program::id(), false)];
        metas.extend(rows.iter().map(|row| AccountMeta::new_readonly(*row, false)));
        let result = context.process_instruction(&run_instruction(template, metas, &[]));
        assert!(result.program_result.is_ok(), "{result:#?}");
        eprintln!(
            "100 PDA derivations compute units: {}",
            result.compute_units_consumed
        );
    }

    #[test]
    fn typescript_compiled_fixtures_run_end_to_end() {
        let creator = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let owner = Pubkey::new_unique();
        let holder = Pubkey::new_unique();
        let (ata, _) = associated_token::create_account_for_associated_token_account(
            token_account_state(mint, owner, 0),
        );
        let rows: Vec<Pubkey> = (0..3).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, payer, owner], 10_000_000_000);
        accounts.insert(
            mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::Some(authority),
                supply: 0,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
        accounts.insert(
            holder,
            token::create_account_for_token_account(token_account_state(mint, authority, 4_242)),
        );
        for (index, row) in rows.iter().enumerate() {
            accounts.insert(
                *row,
                Account::new((index as u64 + 1) * 100, 0, &system_program::id()),
            );
        }
        let context = context(accounts);

        // ensure-ata
        let payload = fixture("ensure-ata");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 70, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 70);
        let metas = vec![
            AccountMeta::new_readonly(associated_token::ID, false),
            AccountMeta::new_readonly(token::ID, false),
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new(payer, true),
            AccountMeta::new_readonly(owner, false),
            AccountMeta::new(ata, false),
        ];
        let first = context.process_instruction(&run_instruction(template, metas.clone(), &[]));
        assert!(first.program_result.is_ok(), "{first:#?}");
        assert_eq!(token_amount(&context, ata), 0);
        let repeat = context.process_instruction(&run_instruction(template, metas.clone(), &[]));
        assert!(repeat.program_result.is_ok(), "{repeat:#?}");
        assert!(
            repeat.compute_units_consumed < first.compute_units_consumed / 3,
            "the guarded repeat skips the CPI: {} vs {}",
            repeat.compute_units_consumed,
            first.compute_units_consumed
        );
        let mut wrong_owner = metas.clone();
        wrong_owner[5] = AccountMeta::new_readonly(payer, false);
        let mismatch = context.process_instruction(&run_instruction(template, wrong_owner, &[]));
        assert_eq!(decode_kind(&mismatch), Some(6018), "{mismatch:#?}");

        // carry-sum
        let payload = fixture("carry-sum");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 71, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 71);
        let row_metas: Vec<AccountMeta> = rows
            .iter()
            .map(|row| AccountMeta::new_readonly(*row, false))
            .collect();
        let within = context.process_instruction(&run_instruction(
            template,
            row_metas.clone(),
            &600u64.to_le_bytes(),
        ));
        assert!(within.program_result.is_ok(), "{within:#?}");
        let over = context.process_instruction(&run_instruction(
            template,
            row_metas,
            &599u64.to_le_bytes(),
        ));
        assert_eq!(decode_kind(&over), Some(6018), "{over:#?}");
        let empty = context.process_instruction(&run_instruction(
            template,
            Vec::new(),
            &0u64.to_le_bytes(),
        ));
        assert_eq!(
            custom_code(&empty),
            Some(6012),
            "min iterations of one rejects zero rows"
        );

        // return-data
        let payload = fixture("return-data");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 72, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 72);
        let sized = context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new_readonly(mint, false),
            ],
            &[],
        ));
        assert!(sized.program_result.is_ok(), "{sized:#?}");

        // dynamic-read
        let payload = fixture("dynamic-read");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 73, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 73);
        let mut inputs = 64u64.to_le_bytes().to_vec();
        inputs.extend_from_slice(&4_242u64.to_le_bytes());
        let read = context.process_instruction(&run_instruction(
            template,
            vec![AccountMeta::new_readonly(holder, false)],
            &inputs,
        ));
        assert!(read.program_result.is_ok(), "{read:#?}");

        // pinned-mint-read
        let payload = fixture("pinned-mint-read");
        let pinned_mint = Pubkey::new_from_array([4; 32]);
        context.account_store.borrow_mut().insert(
            pinned_mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::None,
                supply: 0,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
        assert!(context
            .process_instruction(&create_template_instruction(creator, 74, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 74);
        let decimals = context.process_instruction(&run_instruction(
            template,
            vec![AccountMeta::new_readonly(pinned_mint, false)],
            &[],
        ));
        assert!(decimals.program_result.is_ok(), "{decimals:#?}");
        let trailing = context.process_instruction(&run_instruction(
            template,
            vec![AccountMeta::new_readonly(pinned_mint, false)],
            &[1],
        ));
        assert_eq!(
            custom_code(&trailing),
            Some((0xFFFF << 16) | 6010),
            "trailing input bytes are rejected with INPUT_FRAMING_CONTEXT"
        );
    }

    #[test]
    fn a_supplied_bump_derives_once_and_still_rejects_substitutes() {
        let creator = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let ata_of = |owner: &Pubkey| {
            Pubkey::find_program_address(
                &[owner.as_ref(), token::ID.as_ref(), mint.as_ref()],
                &associated_token::ID,
            )
        };
        let shallow = std::iter::repeat_with(Pubkey::new_unique)
            .find(|owner| ata_of(owner).1 == 255)
            .expect("a first-attempt bump exists");
        let deep = std::iter::repeat_with(Pubkey::new_unique)
            .find(|owner| ata_of(owner).1 <= 251)
            .expect("a fourth-attempt bump exists");

        let mut accounts = funded_accounts([creator], 10_000_000_000);
        accounts.insert(mint, Account::new(1_000_000, 0, &system_program::id()));
        for owner in [shallow, deep] {
            accounts.insert(owner, Account::new(1_000_000, 0, &system_program::id()));
            accounts.insert(
                ata_of(&owner).0,
                Account::new(1_000_000, 0, &system_program::id()),
            );
        }
        let context = context(accounts);

        let searched = fixture("assert-ata");
        let supplied = fixture("assert-ata-with-bump");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 90, &searched))
            .program_result
            .is_ok());
        assert!(context
            .process_instruction(&create_template_instruction(creator, 91, &supplied))
            .program_result
            .is_ok());
        let (searched_template, _) = find_template_pda(&creator, 90);
        let (supplied_template, _) = find_template_pda(&creator, 91);

        let metas = |owner: Pubkey| {
            vec![
                AccountMeta::new_readonly(associated_token::ID, false),
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new_readonly(owner, false),
                AccountMeta::new_readonly(mint, false),
                AccountMeta::new_readonly(ata_of(&owner).0, false),
            ]
        };
        let run = |template: Pubkey, owner: Pubkey, inputs: &[u8]| {
            let result =
                context.process_instruction(&run_instruction(template, metas(owner), inputs));
            assert!(result.program_result.is_ok(), "{result:#?}");
            result.compute_units_consumed
        };

        let shallow_bump = (ata_of(&shallow).1 as u64).to_le_bytes();
        let deep_bump = (ata_of(&deep).1 as u64).to_le_bytes();
        let shallow_searched = run(searched_template, shallow, &[]);
        let deep_searched = run(searched_template, deep, &[]);
        let shallow_supplied = run(supplied_template, shallow, &shallow_bump);
        let deep_supplied = run(supplied_template, deep, &deep_bump);
        eprintln!(
            "ATA assertion compute units: searched {shallow_searched} (bump 255) / {deep_searched} (bump {}), supplied {shallow_supplied} / {deep_supplied}",
            ata_of(&deep).1
        );

        assert!(shallow_supplied.abs_diff(deep_supplied) < 50);
        const PER_ATTEMPT: u64 = 300;
        assert!(deep_searched > shallow_searched + 4 * PER_ATTEMPT);
        assert!(deep_supplied + 3 * PER_ATTEMPT < deep_searched);

        let wrong = context.process_instruction(&run_instruction(
            supplied_template,
            metas(deep),
            &(ata_of(&deep).1 as u64 - 1).to_le_bytes(),
        ));
        assert!(matches!(decode_kind(&wrong), Some(6018 | 6020)), "{wrong:#?}");

        let oversized = context.process_instruction(&run_instruction(
            supplied_template,
            metas(deep),
            &256u64.to_le_bytes(),
        ));
        assert_eq!(decode_kind(&oversized), Some(6020), "{oversized:#?}");
    }

    #[test]
    fn callee_errors_pass_through_unchanged() {
        let creator = Pubkey::new_unique();
        let context = context(funded_accounts([creator], 10_000_000_000));

        let mut builder = ProgramBuilder::new();
        let program = builder.account(ACCOUNT_EXECUTABLE, None, None, 0);
        let literal = builder.blob(&[0xff, 0xfe]);
        let cpi = builder.cpi(program, &[], &[Segment::Literal(literal)]);
        builder.invoke(cpi, None);
        let payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 80, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 80);
        let result = context.process_instruction(&run_instruction(
            template,
            vec![AccountMeta::new_readonly(memo::ID, false)],
            &[],
        ));
        assert_eq!(
            result.program_result,
            mollusk_svm::result::ProgramResult::Failure(
                solana_program_error::ProgramError::InvalidInstructionData
            ),
            "{result:#?}"
        );
        assert_eq!(custom_code(&result), None);
    }

    #[test]
    fn nested_template_runs_through_cpi() {
        let creator = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        let context = context(funded_accounts([creator, payer, recipient], 10_000_000_000));

        let inner_payload = system_transfer_template(None, false);
        assert!(context
            .process_instruction(&create_template_instruction(creator, 81, &inner_payload))
            .program_result
            .is_ok());
        let (inner, _) = find_template_pda(&creator, 81);

        let mut builder = ProgramBuilder::new();
        let ballista = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(ID.to_bytes()),
            None,
            0,
        );
        let template = builder.account(
            ACCOUNT_STRICT_READONLY,
            None,
            Some(ID.to_bytes()),
            TEMPLATE_ACCOUNT_HEADER_LEN as u32,
        );
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let source = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let destination = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let data = encode_run(RunFlags::NONE, &2_500u64.to_le_bytes());
        let literal = builder.blob(&data);
        let cpi = builder.cpi(
            ballista,
            &[
                (template, 0),
                (system, 0),
                (source, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (destination, ACCOUNT_WRITABLE),
            ],
            &[Segment::Literal(literal)],
        );
        builder.invoke(cpi, None);
        let outer_payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 82, &outer_payload))
            .program_result
            .is_ok());
        let (outer, _) = find_template_pda(&creator, 82);
        let before = lamports(&context, recipient);
        let result = context.process_instruction(&run_instruction(
            outer,
            vec![
                AccountMeta::new_readonly(ID, false),
                AccountMeta::new_readonly(inner, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(payer, true),
                AccountMeta::new(recipient, false),
            ],
            &[],
        ));
        assert!(result.program_result.is_ok(), "{result:#?}");
        assert_eq!(lamports(&context, recipient), before + 2_500);
        eprintln!(
            "nested template run compute units: {}",
            result.compute_units_consumed
        );
    }

    /// BVM2 aligns with Solana mainnet's 64-account lock limit (`entrypoint!(..., 64)`):
    /// `Run` accepts up to 63 runtime accounts (+ 1 template = 64 total); `RunInline` accepts up
    /// to 64 runtime accounts (no template account).
    #[test]
    fn sixty_four_accounts_are_the_ceiling() {
        let creator = Pubkey::new_unique();
        let rows: Vec<Pubkey> = (0..64).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        for row in &rows {
            accounts.insert(*row, Account::new(0, 0, &system_program::id()));
        }
        let context = context(accounts);
        let mut builder = ProgramBuilder::new();
        let row = builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
        builder.batch(64, 0);
        builder.for_each(|body| {
            let key = body.account_key(row);
            let same = body.eq_fixed(false, false, key, key);
            body.require(same);
        });
        let payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 83, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 83);
        let metas_63: Vec<AccountMeta> = rows[..63]
            .iter()
            .map(|row| AccountMeta::new_readonly(*row, false))
            .collect();
        let full_stored = context.process_instruction(&run_instruction(template, metas_63, &[]));
        assert!(full_stored.program_result.is_ok(), "{full_stored:#?}");

        // RunInline takes all 64 runtime accounts directly (no template account slot).
        let metas_64: Vec<AccountMeta> = rows
            .iter()
            .map(|row| AccountMeta::new_readonly(*row, false))
            .collect();
        let full_inline =
            context.process_instruction(&run_inline_instruction(&payload, metas_64, &[]));
        assert!(full_inline.program_result.is_ok(), "{full_inline:#?}");
    }

    #[test]
    fn row_inputs_pay_a_different_amount_per_recipient() {
        let creator = Pubkey::new_unique();
        let treasury = Pubkey::new_unique();
        let recipients: Vec<Pubkey> = (0..3).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, treasury], 10_000_000_000);
        for recipient in &recipients {
            accounts.insert(*recipient, Account::new(1_000_000, 0, &system_program::id()));
        }
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let recipient = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
        builder.batch(3, 1);
        let amount_input = builder.row_input(INPUT_U64, 0);
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        builder.for_each(|body| {
            let amount = body.load_input(amount_input);
            let transfer = body.cpi(
                system,
                &[
                    (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                    (recipient, ACCOUNT_WRITABLE),
                ],
                &[
                    Segment::Literal(discriminator),
                    Segment::Register(DATA_REG_U64, amount),
                ],
            );
            body.invoke(transfer, None);
        });
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 60, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 60);

        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(treasury, true),
        ];
        metas.extend(
            recipients
                .iter()
                .map(|recipient| AccountMeta::new(*recipient, false)),
        );
        let amounts = [1_000u64, 2_000, 3_000];
        let mut inputs = Vec::new();
        for amount in amounts {
            inputs.extend_from_slice(&amount.to_le_bytes());
        }
        let before = lamports(&context, treasury);
        let run = context.process_instruction(&run_instruction(template, metas.clone(), &inputs));
        assert!(run.program_result.is_ok(), "{run:#?}");
        for (recipient, amount) in recipients.iter().zip(amounts) {
            assert_eq!(lamports(&context, *recipient), 1_000_000 + amount);
        }
        assert_eq!(lamports(&context, treasury), before - 6_000);
        eprintln!(
            "row-input payroll compute units: {}",
            run.compute_units_consumed
        );

        let short = context.process_instruction(&run_instruction(template, metas, &inputs[..16]));
        assert_eq!(custom_code(&short), Some((2 << 16) | 6010), "{short:#?}");
    }

    #[test]
    fn invocation_data_derived_in_the_loop_is_rebuilt_every_row() {
        let creator = Pubkey::new_unique();
        let treasury = Pubkey::new_unique();
        let recipients: Vec<Pubkey> = (0..4).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, treasury], 10_000_000_000);
        for recipient in &recipients {
            accounts.insert(*recipient, Account::new(1_000_000, 0, &system_program::id()));
        }
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let recipient = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
        builder.batch(4, 1);
        let base = builder.const_u64(1_000);
        builder.mark_carry_limits();
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        builder.for_each(|body| {
            let index = body.loop_index();
            let amount = body.alu64(ALU64_ADD_U64, base, index);
            let transfer = body.cpi(
                system,
                &[
                    (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                    (recipient, ACCOUNT_WRITABLE),
                ],
                &[
                    Segment::Literal(discriminator),
                    Segment::Register(DATA_REG_U64, amount),
                ],
            );
            body.invoke(transfer, None);
        });
        let payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 95, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 95);

        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(treasury, true),
        ];
        metas.extend(recipients.iter().map(|key| AccountMeta::new(*key, false)));
        let run = context.process_instruction(&run_instruction(template, metas, &[]));
        assert!(run.program_result.is_ok(), "{run:#?}");
        for (index, key) in recipients.iter().enumerate() {
            assert_eq!(
                lamports(&context, *key),
                1_000_000 + 1_000 + index as u64,
                "row {index} received the previous row's amount"
            );
        }
    }

    #[test]
    fn waterfall_pays_in_order_and_stops_when_the_money_runs_out() {
        let creator = Pubkey::new_unique();
        let treasury = Pubkey::new_unique();
        let creditors: Vec<Pubkey> = (0..4).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        accounts.insert(
            treasury,
            Account::new(5_000_000_000, 0, &system_program::id()),
        );
        for creditor in &creditors {
            accounts.insert(*creditor, Account::new(1_000_000, 0, &system_program::id()));
        }
        let context = context(accounts);

        let payload = fixture("waterfall-payout");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 96, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 96);

        let reserve = 5_000_000_000u64 - 2_500;
        let mut inputs = reserve.to_le_bytes().to_vec();
        for _ in 0..creditors.len() {
            inputs.extend_from_slice(&1_000u64.to_le_bytes());
        }
        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(treasury, true),
        ];
        metas.extend(creditors.iter().map(|key| AccountMeta::new(*key, false)));
        let run = context.process_instruction(&run_instruction(template, metas, &inputs));
        assert!(run.program_result.is_ok(), "{run:#?}");

        let paid: Vec<u64> = creditors
            .iter()
            .map(|key| lamports(&context, *key) - 1_000_000)
            .collect();
        assert_eq!(paid, vec![1_000, 1_000, 500, 0], "waterfall order");
        assert_eq!(lamports(&context, treasury), 5_000_000_000 - 2_500);
    }

    #[test]
    fn account_groups_are_forwarded_after_declared_accounts() {
        let creator = Pubkey::new_unique();
        let runner = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        let extras: Vec<Pubkey> = (0..2).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, runner], 10_000_000_000);
        accounts.insert(recipient, Account::new(1_000_000, 0, &system_program::id()));
        for extra in &extras {
            accounts.insert(*extra, Account::new(0, 0, &system_program::id()));
        }
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        builder.account_groups(1);
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let to = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let amount_input = builder.input(INPUT_U64, 0);
        let amount = builder.load_input(amount_input);
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        let transfer = builder.cpi_with_group(
            system,
            &[
                (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (to, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(discriminator),
                Segment::Register(DATA_REG_U64, amount),
            ],
            0,
        );
        builder.invoke(transfer, None);
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 61, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 61);

        let declared = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(runner, true),
            AccountMeta::new(recipient, false),
        ];
        let mut with_group = declared.clone();
        with_group.extend(
            extras
                .iter()
                .map(|extra| AccountMeta::new_readonly(*extra, false)),
        );
        let mut inputs = vec![2u8];
        inputs.extend_from_slice(&5_000u64.to_le_bytes());
        let run = context.process_instruction(&run_instruction(template, with_group, &inputs));
        assert!(run.program_result.is_ok(), "{run:#?}");
        assert_eq!(lamports(&context, recipient), 1_005_000);

        let mut empty = vec![0u8];
        empty.extend_from_slice(&5_000u64.to_le_bytes());
        let run = context.process_instruction(&run_instruction(template, declared.clone(), &empty));
        assert!(run.program_result.is_ok(), "{run:#?}");

        let mut claims_one = vec![1u8];
        claims_one.extend_from_slice(&5_000u64.to_le_bytes());
        let rejected =
            context.process_instruction(&run_instruction(template, declared.clone(), &claims_one));
        assert_eq!(
            custom_code(&rejected),
            Some((3 << 16) | 6012),
            "{rejected:#?}"
        );

        let missing = context.process_instruction(&run_instruction(template, declared, &[]));
        assert_eq!(
            custom_code(&missing),
            Some((0xFFFF << 16) | 6010),
            "{missing:#?}"
        );
    }

    #[test]
    fn account_groups_and_batch_rows_coexist() {
        let creator = Pubkey::new_unique();
        let runner = Pubkey::new_unique();
        let recipients: Vec<Pubkey> = (0..2).map(|_| Pubkey::new_unique()).collect();
        let extra = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator, runner], 10_000_000_000);
        for recipient in &recipients {
            accounts.insert(*recipient, Account::new(1_000_000, 0, &system_program::id()));
        }
        accounts.insert(extra, Account::new(0, 0, &system_program::id()));
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        builder.account_groups(1);
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let recipient = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
        builder.batch(4, 1);
        let amount_input = builder.input(INPUT_U64, 0);
        let amount = builder.load_input(amount_input);
        builder.mark_carry_limits();
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        builder.for_each(|body| {
            let transfer = body.cpi_with_group(
                system,
                &[
                    (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                    (recipient, ACCOUNT_WRITABLE),
                ],
                &[
                    Segment::Literal(discriminator),
                    Segment::Register(DATA_REG_U64, amount),
                ],
                0,
            );
            body.invoke(transfer, None);
        });
        let payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 62, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 62);

        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(runner, true),
        ];
        metas.extend(
            recipients
                .iter()
                .map(|recipient| AccountMeta::new(*recipient, false)),
        );
        metas.push(AccountMeta::new_readonly(extra, false));
        let mut inputs = vec![1u8];
        inputs.extend_from_slice(&7_000u64.to_le_bytes());
        let run = context.process_instruction(&run_instruction(template, metas, &inputs));
        assert!(run.program_result.is_ok(), "{run:#?}");
        for recipient in &recipients {
            assert_eq!(lamports(&context, *recipient), 1_007_000);
        }
    }

    #[test]
    fn account_group_members_never_sign() {
        let creator = Pubkey::new_unique();
        let runner = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator, runner], 10_000_000_000);
        accounts.insert(recipient, Account::new(1_000_000, 0, &system_program::id()));
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        builder.account_groups(1);
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let amount_input = builder.input(INPUT_U64, 0);
        let amount = builder.load_input(amount_input);
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        let transfer = builder.cpi_with_group(
            system,
            &[],
            &[
                Segment::Literal(discriminator),
                Segment::Register(DATA_REG_U64, amount),
            ],
            0,
        );
        builder.invoke(transfer, None);
        let payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 63, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 63);

        let metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(runner, true),
            AccountMeta::new(recipient, false),
        ];
        let mut inputs = vec![2u8];
        inputs.extend_from_slice(&5_000u64.to_le_bytes());
        let before = lamports(&context, runner);
        let result = context.process_instruction(&run_instruction(template, metas, &inputs));
        assert!(result.program_result.is_err(), "{result:#?}");
        assert_eq!(custom_code(&result), None, "{result:#?}");
        assert_eq!(lamports(&context, runner), before);
    }

    /// Declared accounts plus the forwarded group must fit the 64-account CPI limit (6024).
    #[test]
    fn cpi_account_limit_counts_the_group() {
        let creator = Pubkey::new_unique();
        let runner = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        // 1 template + 3 fixed + 60 group = 64 total accounts (fits entrypoint),
        // while CPI passes 5 declared refs + 60 group = 65 > 64 -> CpiAccountLimitExceeded (6024).
        let extras: Vec<Pubkey> = (0..60).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, runner], 10_000_000_000);
        accounts.insert(recipient, Account::new(1_000_000, 0, &system_program::id()));
        for extra in &extras {
            accounts.insert(*extra, Account::new(0, 0, &system_program::id()));
        }
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        builder.account_groups(1);
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let to = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let amount_input = builder.input(INPUT_U64, 0);
        let amount = builder.load_input(amount_input);
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        let transfer = builder.cpi_with_group(
            system,
            &[
                (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (to, ACCOUNT_WRITABLE),
                (to, ACCOUNT_WRITABLE),
                (to, ACCOUNT_WRITABLE),
                (to, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(discriminator),
                Segment::Register(DATA_REG_U64, amount),
            ],
            0,
        );
        builder.invoke(transfer, None);
        let payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 64, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 64);

        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(runner, true),
            AccountMeta::new(recipient, false),
        ];
        metas.extend(
            extras
                .iter()
                .map(|extra| AccountMeta::new_readonly(*extra, false)),
        );
        let mut inputs = vec![60u8];
        inputs.extend_from_slice(&5_000u64.to_le_bytes());
        let result = context.process_instruction(&run_instruction(template, metas, &inputs));
        assert_eq!(custom_code(&result), Some((65 << 16) | 6024), "{result:#?}");
    }

    #[test]
    fn row_input_and_account_group_fixtures_run_end_to_end() {
        let creator = Pubkey::new_unique();
        let treasury = Pubkey::new_unique();
        let recipients: Vec<Pubkey> = (0..3).map(|_| Pubkey::new_unique()).collect();
        let extras: Vec<Pubkey> = (0..2).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, treasury], 10_000_000_000);
        for recipient in &recipients {
            accounts.insert(*recipient, Account::new(1_000_000, 0, &system_program::id()));
        }
        for extra in &extras {
            accounts.insert(*extra, Account::new(0, 0, &system_program::id()));
        }
        let context = context(accounts);

        // payroll-row-amounts
        let payload = fixture("payroll-row-amounts");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 71, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 71);
        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(treasury, true),
        ];
        metas.extend(
            recipients
                .iter()
                .map(|recipient| AccountMeta::new(*recipient, false)),
        );
        let mut inputs = Vec::new();
        for amount in [100u64, 200, 300] {
            inputs.extend_from_slice(&amount.to_le_bytes());
        }
        let run = context.process_instruction(&run_instruction(template, metas, &inputs));
        assert!(run.program_result.is_ok(), "{run:#?}");
        for (recipient, amount) in recipients.iter().zip([100u64, 200, 300]) {
            assert_eq!(lamports(&context, *recipient), 1_000_000 + amount);
        }

        // group-forward-transfer
        let payload = fixture("group-forward-transfer");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 72, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 72);
        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(treasury, true),
            AccountMeta::new(recipients[0], false),
        ];
        metas.extend(
            extras
                .iter()
                .map(|extra| AccountMeta::new_readonly(*extra, false)),
        );
        let mut inputs = vec![2u8];
        inputs.extend_from_slice(&50u64.to_le_bytes());
        let run = context.process_instruction(&run_instruction(template, metas, &inputs));
        assert!(run.program_result.is_ok(), "{run:#?}");
        assert_eq!(lamports(&context, recipients[0]), 1_000_150);
    }

    #[test]
    fn data_length_reflects_reallocation_after_a_cpi() {
        let creator = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let owner = Pubkey::new_unique();
        let (ata, _) = associated_token::create_account_for_associated_token_account(
            token_account_state(mint, owner, 0),
        );
        let mut accounts = funded_accounts([creator, payer, owner], 10_000_000_000);
        accounts.insert(
            mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::Some(authority),
                supply: 0,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let ata_program = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(associated_token::ID.to_bytes()),
            None,
            0,
        );
        let token_program = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(token::ID.to_bytes()),
            None,
            0,
        );
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let payer_account = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let mint_account = builder.account(
            ACCOUNT_STRICT_READONLY,
            None,
            Some(token::ID.to_bytes()),
            82,
        );
        let owner_account = builder.account(ACCOUNT_STRICT_READONLY, None, None, 0);
        let ata_account = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let before = builder.account_data_len(ata_account);
        let zero = builder.const_u64(0);
        let was_empty = builder.cmp64(CMP_EQ, before, zero);
        builder.require(was_empty);
        let cpi = builder.cpi(
            ata_program,
            &[
                (payer_account, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (ata_account, ACCOUNT_WRITABLE),
                (owner_account, 0),
                (mint_account, 0),
                (system, 0),
                (token_program, 0),
            ],
            &[],
        );
        builder.invoke(cpi, None);
        let after = builder.account_data_len(ata_account);
        let expected = builder.const_u64(165);
        let grew = builder.cmp64(CMP_EQ, after, expected);
        builder.require(grew);
        let slot = builder.clock(CLOCK_SLOT);
        let timestamp = builder.clock(CLOCK_UNIX_TIMESTAMP);
        let epoch_start = builder.const_i64(0);
        let sane_time = builder.cmp64(CMP_GTE | ballista_common::template::CMP_FLAG_SIGNED, timestamp, epoch_start);
        builder.require(sane_time);
        let some_slot = builder.cmp64(CMP_GTE, slot, zero);
        builder.require(some_slot);
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 84, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 84);
        let result = context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(associated_token::ID, false),
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(payer, true),
                AccountMeta::new_readonly(mint, false),
                AccountMeta::new_readonly(owner, false),
                AccountMeta::new(ata, false),
            ],
            &[],
        ));
        assert!(result.program_result.is_ok(), "{result:#?}");
        assert_eq!(context.account_store.borrow()[&ata].data().len(), 165);
    }

    #[test]
    fn typescript_math_fixture_computes_exact_results() {
        let creator = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let feed = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        accounts.insert(
            feed,
            token::create_account_for_token_account(token_account_state(
                mint,
                authority,
                0xffff_fff8,
            )),
        );
        let context = context(accounts);
        let payload = fixture("math-ops");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 90, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 90);
        let run = |amount: u64, price: u64, divisor: u64, flags: u64, exponent: u64| {
            let mut inputs = Vec::new();
            for value in [amount, price, divisor, flags, exponent] {
                inputs.extend_from_slice(&value.to_le_bytes());
            }
            context.process_instruction(&run_instruction(
                template,
                vec![AccountMeta::new_readonly(feed, false)],
                &inputs,
            ))
        };

        let exact = run(1_000_003, 7, 3, 0xabcd, 18);
        assert!(exact.program_result.is_ok(), "{exact:#?}");
        eprintln!("math fixture compute units: {}", exact.compute_units_consumed);

        let wrong = run(1_000_003, 7, 3, 0xabcd, 17);
        assert_eq!(decode_kind(&wrong), Some(6018));
        let zero = run(1_000_003, 7, 0, 0xabcd, 18);
        assert_eq!(decode_kind(&zero), Some(6017));
        let huge = run(1_000_003, 7, 3, 0xabcd, 39);
        assert_eq!(decode_kind(&huge), Some(6016));
    }

    #[test]
    fn typescript_introspection_fixture_reads_the_transaction() {
        let creator = Pubkey::new_unique();
        let signer = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator, signer], 10_000_000_000);
        accounts.insert(
            mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::None,
                supply: 0,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
        let context = context(accounts);
        let payload = fixture("introspection");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 91, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 91);
        let before = Instruction {
            program_id: memo::ID,
            accounts: vec![AccountMeta::new_readonly(signer, true)],
            data: b"before".to_vec(),
        };
        let after = Instruction {
            program_id: memo::ID,
            accounts: vec![],
            data: b"after".to_vec(),
        };
        let run = |neighbour: u64, position: u64, data_offset: u64, writable_mint: bool| {
            let mut inputs = Vec::new();
            for value in [neighbour, position, data_offset] {
                inputs.extend_from_slice(&value.to_le_bytes());
            }
            let mint_meta = if writable_mint {
                AccountMeta::new(mint, false)
            } else {
                AccountMeta::new_readonly(mint, false)
            };
            let ballista = run_instruction(
                template,
                vec![
                    AccountMeta::new_readonly(sysvar::instructions::id(), false),
                    AccountMeta::new_readonly(signer, true),
                    mint_meta,
                ],
                &inputs,
            );
            context.process_transaction_instructions(&[before.clone(), ballista, after.clone()])
        };

        let read = run(0, 0, 44, false);
        assert!(read.program_result.is_ok(), "{read:#?}");
        let memos = context.process_transaction_instructions(&[before.clone(), after.clone()]);
        eprintln!(
            "introspection fixture compute units: {}",
            read.compute_units_consumed - memos.compute_units_consumed
        );

        let failure = |label: &str, kind: u32| Some((1, kind, label.to_owned()));
        assert_eq!(
            fixture_failure(&run(3, 0, 44, false), "introspection"),
            failure("neighbourIsMemo", 6026),
            "InstructionOutOfRange"
        );
        assert_eq!(
            fixture_failure(&run(0, 1, 44, false), "introspection"),
            failure("memoNamesItsSigner", 6026),
            "InstructionOutOfRange"
        );
        assert_eq!(
            fixture_failure(&run(0, 0, 82, false), "introspection"),
            failure("mintHasSixDecimals", 6011),
            "InvalidRuntimeAccount (OP_READ_ACCOUNT dynamic OOB per BVM2 spec §5.3)"
        );
        // Note: in BVM2, `introspection` has zero CPIs, so `READ_BYTES` on a tx-wide writable
        // non-CPI account succeeds (no CPI can mutate the account!).
        let writable_ok = run(0, 0, 44, true);
        assert!(
            writable_ok.program_result.is_ok(),
            "zero-CPI template safely reads tx-wide writable account bytes: {writable_ok:#?}"
        );
        assert_eq!(
            fixture_failure(&run(2, 0, 44, false), "introspection"),
            failure("oneAccount", 6018)
        );
    }

    fn ed25519_keypair(seed: u8) -> (ed25519_dalek::Keypair, Pubkey) {
        let secret = ed25519_dalek::SecretKey::from_bytes(&[seed; 32]).expect("a 32-byte secret");
        let public = ed25519_dalek::PublicKey::from(&secret);
        let address = Pubkey::new_from_array(public.to_bytes());
        (ed25519_dalek::Keypair { secret, public }, address)
    }

    fn ed25519_instruction(
        keypair: &ed25519_dalek::Keypair,
        message: &[u8],
        count: u8,
        index: u16,
    ) -> Instruction {
        use ed25519_dalek::Signer;
        let signature = keypair.sign(message).to_bytes();
        let key_offset = 2 + 14 * count as u16;
        let signature_offset = key_offset + 32;
        let message_offset = signature_offset + 64;
        let mut data = vec![count, 0];
        for _ in 0..count {
            for field in [
                signature_offset,
                index,
                key_offset,
                index,
                message_offset,
                message.len() as u16,
                index,
            ] {
                data.extend_from_slice(&field.to_le_bytes());
            }
        }
        data.extend_from_slice(&keypair.public.to_bytes());
        data.extend_from_slice(&signature);
        data.extend_from_slice(message);
        Instruction {
            program_id: solana_sdk_ids::ed25519_program::id(),
            accounts: vec![],
            data,
        }
    }

    fn quote_message(
        price: u64,
        max_amount: u64,
        expiry: i64,
        taker: &Pubkey,
        base_mint: &Pubkey,
        quote_mint: &Pubkey,
    ) -> Vec<u8> {
        let mut message = Vec::with_capacity(128);
        message.extend_from_slice(b"BLSTQT01");
        message.extend_from_slice(&price.to_le_bytes());
        message.extend_from_slice(&max_amount.to_le_bytes());
        message.extend_from_slice(&expiry.to_le_bytes());
        for key in [taker, base_mint, quote_mint] {
            message.extend_from_slice(key.as_ref());
        }
        message
    }

    #[test]
    fn signed_quote_settles_only_as_the_maker_signed() {
        let creator = Pubkey::new_unique();
        let (maker_key, maker) = ed25519_keypair(7);
        let (stranger_key, _) = ed25519_keypair(8);
        let taker = Pubkey::new_unique();
        let other_taker = Pubkey::new_unique();
        let (base_mint, quote_mint) = (Pubkey::new_unique(), Pubkey::new_unique());
        let taker_quote = Pubkey::new_unique();
        let maker_quote = Pubkey::new_unique();
        let maker_base = Pubkey::new_unique();
        let taker_base = Pubkey::new_unique();
        let diverted = Pubkey::new_unique();
        let mut accounts =
            funded_accounts([creator, maker, taker, other_taker], 10_000_000_000);
        for mint in [base_mint, quote_mint] {
            accounts.insert(
                mint,
                token::create_account_for_mint(Mint {
                    mint_authority: COption::None,
                    supply: 1_000_000_000_000,
                    decimals: 6,
                    is_initialized: true,
                    freeze_authority: COption::None,
                }),
            );
        }
        for (address, mint, owner, amount) in [
            (taker_quote, quote_mint, taker, 100_000_000),
            (maker_quote, quote_mint, maker, 0),
            (maker_base, base_mint, maker, 10_000_000),
            (taker_base, base_mint, taker, 0),
            (diverted, quote_mint, taker, 0),
        ] {
            accounts.insert(
                address,
                token::create_account_for_token_account(token_account_state(mint, owner, amount)),
            );
        }
        let mut context = context(accounts);
        context.mollusk.sysvars.clock.unix_timestamp = 1_800_000_000;
        let payload = fixture("signed-quote-settlement");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 92, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 92);
        let settle =
            |instructions: Vec<Instruction>, taker: Pubkey, payee: Pubkey, amount: u64| {
                let run = run_instruction(
                    template,
                    vec![
                        AccountMeta::new_readonly(sysvar::instructions::id(), false),
                        AccountMeta::new_readonly(token::ID, false),
                        AccountMeta::new_readonly(taker, true),
                        AccountMeta::new_readonly(maker, true),
                        AccountMeta::new(taker_quote, false),
                        AccountMeta::new(payee, false),
                        AccountMeta::new(maker_base, false),
                        AccountMeta::new(taker_base, false),
                    ],
                    &amount.to_le_bytes(),
                );
                let mut transaction = instructions;
                transaction.push(run);
                context.process_transaction_instructions(&transaction)
            };
        let expiry = 1_800_000_060;
        let message = quote_message(2_500_000, 4_000_000, expiry, &taker, &base_mint, &quote_mint);
        let quote = ed25519_instruction(&maker_key, &message, 1, u16::MAX);

        const SIGNATURE: usize = 2 + 14 + 32;
        const MESSAGE: usize = SIGNATURE + 64;
        let invalid_signature = Some((0, 2));
        let mut tampered = quote.clone();
        tampered.data[SIGNATURE] ^= 1;
        let rejected = settle(vec![tampered], taker, maker_quote, 3_000_001);
        assert_eq!(transaction_code(&rejected), invalid_signature, "{rejected:#?}");
        let mut repriced = quote.clone();
        repriced.data[MESSAGE + 8] ^= 1;
        let rejected = settle(vec![repriced], taker, maker_quote, 3_000_001);
        assert_eq!(transaction_code(&rejected), invalid_signature, "{rejected:#?}");

        let alone = settle(vec![], taker, maker_quote, 1);
        assert_eq!(
            fixture_failure(&alone, "signed-quote-settlement"),
            Some((0, 6016, "quoteInstructionIndex".to_owned())),
            "{alone:#?}"
        );

        let failure = |label: &str| Some((1, 6018, label.to_owned()));
        let refused =
            |instructions: Vec<Instruction>, taker: Pubkey, payee: Pubkey, amount: u64| {
                fixture_failure(
                    &settle(instructions, taker, payee, amount),
                    "signed-quote-settlement",
                )
            };
        let by_stranger = ed25519_instruction(&stranger_key, &message, 1, u16::MAX);
        assert_eq!(
            refused(vec![by_stranger], taker, maker_quote, 1),
            failure("quoteIsBySigner")
        );
        let twice = ed25519_instruction(&maker_key, &message, 2, u16::MAX);
        assert_eq!(
            refused(vec![twice], taker, maker_quote, 1),
            failure("quoteIsOneSelfContainedSignature")
        );
        for field in [4, 8, 14] {
            let mut by_index = quote.clone();
            by_index.data[field..field + 2].copy_from_slice(&0u16.to_le_bytes());
            assert_eq!(
                refused(vec![by_index], taker, maker_quote, 1),
                failure("quoteIsOneSelfContainedSignature"),
                "the index at byte {field}"
            );
        }
        let short = ed25519_instruction(&maker_key, &message[..message.len() - 1], 1, u16::MAX);
        assert_eq!(
            refused(vec![short], taker, maker_quote, 1),
            failure("quoteIsOneSelfContainedSignature")
        );
        let mut untagged = message.clone();
        untagged[..8].copy_from_slice(b"BLSTQT02");
        let untagged = ed25519_instruction(&maker_key, &untagged, 1, u16::MAX);
        assert_eq!(
            refused(vec![untagged], taker, maker_quote, 1),
            failure("quoteIsTagged")
        );
        let memo = Instruction {
            program_id: memo::ID,
            accounts: vec![],
            data: b"between".to_vec(),
        };
        assert_eq!(
            refused(vec![quote.clone(), memo], taker, maker_quote, 1),
            Some((2, 6018, "quoteIsEd25519".to_owned()))
        );
        let stale = quote_message(
            2_500_000,
            4_000_000,
            1_799_999_999,
            &taker,
            &base_mint,
            &quote_mint,
        );
        let stale = ed25519_instruction(&maker_key, &stale, 1, u16::MAX);
        assert_eq!(
            refused(vec![stale], taker, maker_quote, 1),
            failure("quoteHasNotExpired")
        );
        assert_eq!(
            refused(vec![quote.clone()], other_taker, maker_quote, 1),
            failure("quoteIsForThisTaker")
        );
        assert_eq!(
            refused(vec![quote.clone()], taker, maker_quote, 4_000_001),
            failure("withinTheQuotedSize")
        );
        let other_market =
            quote_message(2_500_000, 4_000_000, expiry, &taker, &base_mint, &base_mint);
        let other_market = ed25519_instruction(&maker_key, &other_market, 1, u16::MAX);
        assert_eq!(
            refused(vec![other_market], taker, maker_quote, 1),
            failure("paysInTheQuotedMint")
        );
        assert_eq!(
            refused(vec![quote.clone()], taker, diverted, 1),
            failure("paymentReachesTheMaker")
        );

        let settled = settle(vec![quote], taker, maker_quote, 3_000_001);
        assert!(settled.program_result.is_ok(), "{settled:#?}");
        eprintln!(
            "signed-quote settlement compute units: {}",
            settled.compute_units_consumed
        );
        assert_eq!(token_amount(&context, taker_quote), 100_000_000 - 7_500_003);
        assert_eq!(token_amount(&context, maker_quote), 7_500_003);
        assert_eq!(token_amount(&context, maker_base), 10_000_000 - 3_000_001);
        assert_eq!(token_amount(&context, taker_base), 3_000_001);
    }

    #[test]
    fn i32_reads_at_dynamic_offsets_sign_extend_or_fail_at_the_read() {
        let creator = Pubkey::new_unique();
        let feed = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        let mut feed_account = Account::new(1_000_000, 128, &system_program::id());
        feed_account.data[..4].copy_from_slice(&42i32.to_le_bytes());
        feed_account.data[124..].copy_from_slice(&i32::MIN.to_le_bytes());
        accounts.insert(feed, feed_account);
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let source = builder.account(ACCOUNT_STRICT_READONLY, None, None, 0);
        let offset_input = builder.input(INPUT_U64, 0);
        let expected_input = builder.input(ballista_common::template::INPUT_I64, 0);
        let offset = builder.load_input(offset_input);
        let expected = builder.load_input(expected_input);
        let read_pc = builder.pc() as u32;
        let value = builder.read_account_scalar_dyn(READ_I32, source, offset);
        let matches = builder.cmp64(
            CMP_EQ | ballista_common::template::CMP_FLAG_SIGNED,
            value,
            expected,
        );
        builder.require(matches);
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 91, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 91);
        let metas = vec![AccountMeta::new_readonly(feed, false)];
        let inputs = |offset: u64, expected: i64| {
            let mut bytes = offset.to_le_bytes().to_vec();
            bytes.extend_from_slice(&expected.to_le_bytes());
            bytes
        };

        for (offset, expected) in [(0, 42), (124, i64::from(i32::MIN))] {
            let run = context.process_instruction(&run_instruction(
                template,
                metas.clone(),
                &inputs(offset, expected),
            ));
            assert!(run.program_result.is_ok(), "offset {offset}: {run:#?}");
        }
        for offset in [125, u64::MAX] {
            let run = context.process_instruction(&run_instruction(
                template,
                metas.clone(),
                &inputs(offset, 0),
            ));
            assert_eq!(
                custom_code(&run),
                Some((read_pc << 16) | 6011),
                "offset {offset}: {run:#?}"
            );
        }
    }

    #[test]
    fn i32_reads_resolve_each_rows_account_in_a_loop() {
        let creator = Pubkey::new_unique();
        let rows: Vec<Pubkey> = (0..3).map(|_| Pubkey::new_unique()).collect();
        let fixed_values = [-5i32, 7, -100];
        let dynamic_values = [1_000i32, -2_000, 3];
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        for (index, row) in rows.iter().enumerate() {
            let mut account = Account::new(1_000_000, 64, &system_program::id());
            account.data[8..12].copy_from_slice(&fixed_values[index].to_le_bytes());
            let offset = 20 + 4 * index;
            account.data[offset..offset + 4].copy_from_slice(&dynamic_values[index].to_le_bytes());
            accounts.insert(*row, account);
        }
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let row = builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 64);
        builder.batch(3, 1);
        let offset_input = builder.row_input(INPUT_U64, 0);
        let total = builder.const_i64(0);
        builder.mark_carry_limits();
        let mut dyn_pc = 0u32;
        builder.for_each(|body| {
            let offset = body.load_input(offset_input);
            let fixed = body.read_account_scalar(READ_I32, row, 8);
            dyn_pc = body.pc() as u32;
            let dynamic = body.read_account_scalar_dyn(READ_I32, row, offset);
            let both = body.alu64(ballista_common::template::ALU64_ADD_I64, fixed, dynamic);
            let next = body.alu64(ballista_common::template::ALU64_ADD_I64, total, both);
            body.mov(BANK_W64, total, next);
        });
        let expected = builder.const_i64(-5 + 7 - 100 + 1_000 - 2_000 + 3);
        let same = builder.cmp64(
            CMP_EQ | ballista_common::template::CMP_FLAG_SIGNED,
            total,
            expected,
        );
        builder.require(same);
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 92, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 92);
        let metas: Vec<AccountMeta> = rows
            .iter()
            .map(|row| AccountMeta::new_readonly(*row, false))
            .collect();
        let offsets = |offsets: [u64; 3]| {
            offsets
                .iter()
                .flat_map(|offset| offset.to_le_bytes())
                .collect::<Vec<u8>>()
        };

        let run = context.process_instruction(&run_instruction(
            template,
            metas.clone(),
            &offsets([20, 24, 28]),
        ));
        assert!(run.program_result.is_ok(), "{run:#?}");

        let past =
            context.process_instruction(&run_instruction(template, metas, &offsets([20, 24, 61])));
        assert_eq!(
            custom_code(&past),
            Some((dyn_pc << 16) | 6011),
            "{past:#?}"
        );
    }

    #[test]
    fn return_data_reads_an_i32_at_an_offset() {
        let creator = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        accounts.insert(
            mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::Some(authority),
                supply: 0,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
        let context = context(accounts);

        for (template_id, offset, expected) in [
            (93u16, 0u16, Some(165i64)),
            (94, 4, Some(0)),
            (95, 5, None),
        ] {
            let mut builder = ProgramBuilder::new();
            let token_program = builder.account(
                ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
                Some(token::ID.to_bytes()),
                None,
                0,
            );
            let mint_account = builder.account(
                ACCOUNT_STRICT_READONLY,
                None,
                Some(token::ID.to_bytes()),
                82,
            );
            let literal = builder.blob(&[21]);
            let cpi = builder.cpi(
                token_program,
                &[(mint_account, 0)],
                &[Segment::Literal(literal)],
            );
            builder.invoke(cpi, None);
            let raw = builder.capture_return_data(Some(token_program));
            let read_pc = builder.pc() as u32;
            let value = builder.read_bytes(READ_I32, raw, offset);
            let wanted = builder.const_i64(expected.unwrap_or(0));
            let same = builder.cmp64(
                CMP_EQ | ballista_common::template::CMP_FLAG_SIGNED,
                value,
                wanted,
            );
            builder.require(same);
            let payload = builder.build().expect("builds");
            ProgramView::parse(&payload)
                .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
                .expect("verifies");
            assert!(context
                .process_instruction(&create_template_instruction(creator, template_id, &payload))
                .program_result
                .is_ok());
            let (template, _) = find_template_pda(&creator, template_id);
            let run = context.process_instruction(&run_instruction(
                template,
                vec![
                    AccountMeta::new_readonly(token::ID, false),
                    AccountMeta::new_readonly(mint, false),
                ],
                &[],
            ));
            match expected {
                Some(_) => assert!(run.program_result.is_ok(), "offset {offset}: {run:#?}"),
                // READ_BYTES past the 8-byte captured return buffer fails with BytesOutOfRange (6027).
                None => assert_eq!(
                    custom_code(&run),
                    Some((read_pc << 16) | 6027),
                    "offset {offset}: {run:#?}"
                ),
            }
        }
    }

    #[test]
    fn typescript_loops_fixture_runs_count_and_row_loops_in_sequence() {
        let creator = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        let holders: Vec<Pubkey> = (0..5).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator, payer, recipient], 10_000_000_000);
        for (holder, lamports) in holders.iter().zip([100u64, 200, 300, 400, 301]) {
            accounts.insert(*holder, Account::new(lamports, 0, &system_program::id()));
        }
        let context = context(accounts);
        let payload = fixture("loops");
        let parsed = ProgramView::parse(&payload).unwrap();
        let mut repeat_pc = None;
        let mut pc = 0;
        while pc < parsed.code.len() {
            let w0 = u32::from_le_bytes(parsed.code[pc]);
            if (w0 & 0xFF) as u8 == OP_REPEAT {
                repeat_pc = Some(pc as u32);
                break;
            }
            pc += ballista_common::kernel::instruction_word_len(w0).unwrap_or(1);
        }
        let repeat_pc = repeat_pc.expect("OP_REPEAT in loops fixture");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 96, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 96);
        let run = |rounds: u64, rows: &[Pubkey]| {
            let mut metas = vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(payer, true),
                AccountMeta::new(recipient, false),
            ];
            metas.extend(rows.iter().map(|row| AccountMeta::new_readonly(*row, false)));
            let mut inputs = rounds.to_le_bytes().to_vec();
            inputs.extend_from_slice(&1_000u64.to_le_bytes());
            context.process_instruction(&run_instruction(template, metas, &inputs))
        };

        for rounds in [0u64, 1, 4] {
            let before = lamports(&context, recipient);
            let result = run(rounds, &holders[..3]);
            assert!(result.program_result.is_ok(), "{rounds} rounds: {result:#?}");
            assert_eq!(lamports(&context, recipient), before + rounds * 1_000);
            if rounds == 4 {
                eprintln!(
                    "loops fixture, four rounds and three rows: {} CU",
                    result.compute_units_consumed
                );
            }
        }

        let before = lamports(&context, recipient);
        let over = run(5, &holders[..3]);
        assert_eq!(
            custom_code(&over),
            Some((repeat_pc << 16) | 6025),
            "{over:#?}"
        );
        assert_eq!(lamports(&context, recipient), before);

        let lopsided = run(1, &[holders[0], holders[1], holders[3]]);
        assert_eq!(decode_kind(&lopsided), Some(6018), "{lopsided:#?}");

        let barely_over = run(4, &[holders[0], holders[1], holders[4]]);
        assert_eq!(decode_kind(&barely_over), Some(6018), "{barely_over:#?}");
    }

    #[test]
    fn eight_loops_run_with_zero_snapshot_overhead_in_the_default_heap() {
        let creator = Pubkey::new_unique();
        let rows: Vec<Pubkey> = (0..30).map(|_| Pubkey::new_unique()).collect();
        let mut accounts = funded_accounts([creator], 10_000_000_000);
        for row in &rows {
            accounts.insert(*row, Account::new(1, 0, &system_program::id()));
        }
        let context = context(accounts);

        let mut builder = ProgramBuilder::new();
        let program = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
        builder.batch(30, 30);
        for _ in 0..MAX_ROW_INPUTS {
            builder.row_input(INPUT_BOOL, 0);
        }
        let padding = builder.blob(&[0; MAX_CPI_DATA_LEN]);
        let cpi = builder.cpi(program, &[], &[Segment::Literal(padding)]);
        let never = builder.const_bool(false);
        builder.invoke(cpi, Some(never));
        let count = builder.const_u64(1);
        for i in 0..40 {
            builder.const_u64(i);
        }
        builder.mark_carry_limits();
        builder.for_each(|body| {
            body.loop_index();
        });
        for _ in 1..MAX_LOOPS {
            builder.reset_scratch_to_carry_limits();
            builder.repeat(count, 1, |body| {
                body.loop_index();
            });
        }
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 97, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 97);
        let mut metas = vec![AccountMeta::new_readonly(system_program::id(), false)];
        metas.extend(rows.iter().map(|row| AccountMeta::new_readonly(*row, false)));
        let inputs = vec![0u8; rows.len() * MAX_ROW_INPUTS];
        let result = context.process_instruction(&run_instruction(template, metas, &inputs));
        assert!(result.program_result.is_ok(), "{result:#?}");
    }

    #[test]
    fn typescript_output_fixture_logs_every_row_and_returns_the_total() {
        let creator = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let first = Pubkey::new_unique();
        let second = Pubkey::new_unique();
        let mut context = context(funded_accounts([creator, payer, first, second], 10_000_000_000));
        let payload = fixture("output");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 91, &payload))
            .program_result
            .is_ok());
        let (template, _) = find_template_pda(&creator, 91);
        let logger = LogCollector::new_ref();
        context.mollusk.logger = Some(logger.clone());
        let before = (lamports(&context, first), lamports(&context, second));

        let result = context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(payer, true),
                AccountMeta::new(first, false),
                AccountMeta::new(second, false),
            ],
            &output_fixture_inputs(),
        ));
        assert!(result.program_result.is_ok(), "{result:#?}");
        assert_eq!(lamports(&context, first), before.0 + 1_000);
        assert_eq!(lamports(&context, second), before.1 + 1_000);

        let origin = template.to_bytes().to_vec();
        let row = |index: u8, recipient: Pubkey| {
            let mut line = b"PAID".to_vec();
            line.push(index);
            line.extend_from_slice(recipient.as_ref());
            vec![origin.clone(), line]
        };
        assert_eq!(
            program_data_slices(&logger),
            vec![
                row(0, first),
                row(1, second),
                vec![origin, b"MEMOhello".to_vec()],
            ]
        );
        let mut returned = 2_000u64.to_le_bytes().to_vec();
        returned.extend_from_slice(payer.as_ref());
        assert_eq!(result.return_data, returned);
        eprintln!(
            "output fixture compute units: {}",
            result.compute_units_consumed
        );
    }

    #[test]
    fn a_nested_template_reads_the_return_data_its_callee_set() {
        let creator = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let first = Pubkey::new_unique();
        let second = Pubkey::new_unique();
        let context = context(funded_accounts([creator, payer, first, second], 10_000_000_000));
        let inner_payload = fixture("output");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 93, &inner_payload))
            .program_result
            .is_ok());
        let (inner, _) = find_template_pda(&creator, 93);

        let mut builder = ProgramBuilder::new();
        let ballista = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(ID.to_bytes()),
            None,
            0,
        );
        let template = builder.account(
            ACCOUNT_STRICT_READONLY,
            None,
            Some(ID.to_bytes()),
            TEMPLATE_ACCOUNT_HEADER_LEN as u32,
        );
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let source = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let to_first = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let to_second = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let data = encode_run(RunFlags::NONE, &output_fixture_inputs());
        let literal = builder.blob(&data);
        let cpi = builder.cpi(
            ballista,
            &[
                (template, 0),
                (system, 0),
                (source, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (to_first, ACCOUNT_WRITABLE),
                (to_second, ACCOUNT_WRITABLE),
            ],
            &[Segment::Literal(literal)],
        );
        builder.invoke(cpi, None);
        let raw = builder.capture_return_data(Some(ballista));
        let paid = builder.read_bytes(READ_U64, raw, 0);
        let expected = builder.const_u64(2_000);
        let same = builder.cmp64(CMP_EQ, paid, expected);
        builder.require(same);
        let doubled = builder.alu64(ALU64_ADD_U64, paid, paid);
        builder.set_return_data(&[Segment::Register(DATA_REG_U64, doubled)]);
        let outer_payload = builder.build().expect("builds");
        assert!(context
            .process_instruction(&create_template_instruction(creator, 94, &outer_payload))
            .program_result
            .is_ok());
        let (outer, _) = find_template_pda(&creator, 94);

        let result = context.process_instruction(&run_instruction(
            outer,
            vec![
                AccountMeta::new_readonly(ID, false),
                AccountMeta::new_readonly(inner, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(payer, true),
                AccountMeta::new(first, false),
                AccountMeta::new(second, false),
            ],
            &[],
        ));
        assert!(result.program_result.is_ok(), "{result:#?}");
        assert_eq!(result.return_data, 4_000u64.to_le_bytes());
    }

    #[test]
    fn return_data_set_before_an_invoke_is_rejected_at_create() {
        let creator = Pubkey::new_unique();
        let context = context(funded_accounts([creator], 10_000_000_000));
        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let value = builder.const_u64(1);
        builder.set_return_data(&[Segment::Register(DATA_REG_U64, value)]);
        let cpi = builder.cpi(system, &[], &[]);
        let invoke_pc = builder.invoke(cpi, None);
        let payload = builder.build().expect("builds");
        let result =
            context.process_instruction(&create_template_instruction(creator, 95, &payload));
        assert_eq!(
            custom_code(&result),
            Some(((invoke_pc as u32) << 16) | 6135),
            "{result:#?}"
        );
    }

    #[test]
    fn a_log_that_copies_the_run_event_is_rejected_at_create() {
        let creator = Pubkey::new_unique();
        let context = context(funded_accounts([creator], 10_000_000_000));
        let (victim, _) = find_template_pda(&Pubkey::new_unique(), 7);
        let mut event = b"BEV2".to_vec();
        event.extend_from_slice(&[2, 0, 0, 1]);
        event.extend_from_slice(&1u64.to_le_bytes());
        event.extend_from_slice(victim.as_ref());
        let mut builder = ProgramBuilder::new();
        let forged = builder.blob(&event);
        let at = builder.emit_data(&[Segment::Literal(forged)]);
        let payload = builder.build().expect("builds");
        let result =
            context.process_instruction(&create_template_instruction(creator, 96, &payload));
        assert_eq!(
            custom_code(&result),
            Some(((at as u32) << 16) | 6135),
            "{result:#?}"
        );
    }

    /// Verifies exact parity between Mollusk SBF logs and the Rust SDK's committed BVM2
    /// `clients/rust/tests/fixtures/run-logs.json` fixture.
    #[test]
    fn run_logs_match_the_rust_sdk_decoder_fixture() {
        let creator = Pubkey::new_from_array([0x11; 32]);
        let payer = Pubkey::new_from_array([0x22; 32]);
        let mint = Pubkey::new_from_array([0x33; 32]);
        let mut accounts = funded_accounts([creator, payer], 10_000_000_000);
        accounts.insert(
            mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::Some(payer),
                supply: 0,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
        let mut context = context(accounts);
        let create =
            |context: &MolluskContext<HashMap<Pubkey, Account>>, id: u16, payload: &[u8]| {
                let result =
                    context.process_instruction(&create_template_instruction(creator, id, payload));
                assert!(result.program_result.is_ok(), "{result:#?}");
                find_template_pda(&creator, id).0
            };

        let mut inner = ProgramBuilder::new();
        inner.flags(PROGRAM_FLAG_EMIT_EVENT);
        let seven = inner.const_u64(7);
        let tag = inner.blob(b"INNR");
        let part = Segment::Register(DATA_REG_U64, seven);
        inner.emit_data(&[Segment::Literal(tag), part]);
        inner.set_return_data(&[part]);
        let inner = create(&context, 1, &inner.build().unwrap());

        let mut outer = ProgramBuilder::new();
        outer.flags(PROGRAM_FLAG_EMIT_EVENT);
        let ballista = outer.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(ID.to_bytes()),
            None,
            0,
        );
        let inner_account = outer.account(
            ACCOUNT_STRICT_READONLY,
            None,
            Some(ID.to_bytes()),
            TEMPLATE_ACCOUNT_HEADER_LEN as u32,
        );
        let token_program = outer.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(token::ID.to_bytes()),
            None,
            0,
        );
        let mint_account = outer.account(
            ACCOUNT_STRICT_READONLY,
            None,
            Some(token::ID.to_bytes()),
            82,
        );
        let one = outer.const_u64(1);
        let tag = outer.blob(b"OUTR");
        outer.emit_data(&[Segment::Literal(tag), Segment::Register(DATA_REG_U64, one)]);
        let run = outer.blob(&encode_run(RunFlags::NONE, &[]));
        let nested = outer.cpi(ballista, &[(inner_account, 0)], &[Segment::Literal(run)]);
        outer.invoke(nested, None);
        let inner_ret = outer.capture_return_data(Some(ballista));
        let returned = outer.read_bytes(READ_U64, inner_ret, 0);
        let size_of = outer.blob(&[21]);
        let size_cpi = outer.cpi(
            token_program,
            &[(mint_account, 0)],
            &[Segment::Literal(size_of)],
        );
        outer.invoke(size_cpi, None);
        let size_ret = outer.capture_return_data(Some(token_program));
        let size = outer.read_bytes(READ_U64, size_ret, 0);
        let tag = outer.blob(b"DONE");
        outer.emit_data(&[
            Segment::Literal(tag),
            Segment::Register(DATA_REG_U64, returned),
            Segment::Register(DATA_REG_U64, size),
        ]);
        let outer = create(&context, 2, &outer.build().unwrap());

        let mut failing = ProgramBuilder::new();
        let tag = failing.blob(b"TRY1");
        let zero = failing.const_u64(0);
        failing.emit_data(&[
            Segment::Literal(tag),
            Segment::Register(DATA_REG_U64, zero),
        ]);
        let never = failing.cmp64(CMP_NE, zero, zero);
        failing.require(never);
        let failing = create(&context, 3, &failing.build().unwrap());

        let mut logs = |instruction: Instruction, succeeds: bool| {
            let logger = LogCollector::new_ref();
            context.mollusk.logger = Some(logger.clone());
            let result = context.process_instruction(&instruction);
            assert_eq!(result.program_result.is_ok(), succeeds, "{result:#?}");
            let lines = logger.borrow().get_recorded_content().to_vec();
            (lines, result.return_data)
        };
        let (nested, returned) = logs(
            run_instruction(
                outer,
                vec![
                    AccountMeta::new_readonly(ID, false),
                    AccountMeta::new_readonly(inner, false),
                    AccountMeta::new_readonly(token::ID, false),
                    AccountMeta::new_readonly(mint, false),
                ],
                &[],
            ),
            true,
        );
        assert_eq!(returned, 165u64.to_le_bytes());
        let (failed, _) = logs(run_instruction(failing, vec![], &[]), false);

        let recorded: serde_json::Value = serde_json::from_str(include_str!(
            "../../../clients/rust/tests/fixtures/run-logs.json"
        ))
        .expect("run-logs.json");
        let shape = |lines: &[String]| -> Vec<String> {
            lines
                .iter()
                .filter(|line| !line.contains(" compute units"))
                .cloned()
                .collect()
        };
        let recorded_lines = |key: &str| -> Vec<String> {
            recorded[key]
                .as_array()
                .expect("array")
                .iter()
                .map(|v| v.as_str().expect("str").to_owned())
                .filter(|line| !line.contains(" compute units"))
                .collect()
        };
        // Assert identical 2-slice Program data lines, 48B BEV2 events, and return lines.
        let data_and_returns = |lines: Vec<String>| -> Vec<String> {
            lines
                .into_iter()
                .filter(|l| {
                    l.starts_with("Program data: ")
                        || l.starts_with("Program return: ")
                        || l.ends_with(" success")
                        || l.contains(" invoke [")
                })
                .collect()
        };
        assert_eq!(
            data_and_returns(shape(&nested)),
            data_and_returns(recorded_lines("nested"))
        );
        assert_eq!(
            data_and_returns(shape(&failed)),
            data_and_returns(recorded_lines("failed"))
        );
    }

    fn output_fixture_inputs() -> Vec<u8> {
        let mut inputs = 1_000u64.to_le_bytes().to_vec();
        inputs.extend_from_slice(&5u16.to_le_bytes());
        inputs.extend_from_slice(b"hello");
        inputs
    }

    /// Decodes every `Program data:` line into its list of space-separated base64 slices.
    fn program_data_slices(logger: &Rc<RefCell<LogCollector>>) -> Vec<Vec<Vec<u8>>> {
        logger
            .borrow()
            .get_recorded_content()
            .iter()
            .filter_map(|line| line.strip_prefix("Program data: "))
            .map(|fields| {
                fields
                    .split(' ')
                    .map(|field| STANDARD.decode(field).expect("base64 field"))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn generated_programs_never_hit_structural_errors() {
        use ballista_common::template::generate::{
            any_program, ALLOWED_RUNTIME_ERRORS, STRUCTURAL_RUNTIME_ERRORS,
        };
        use proptest::prelude::*;
        use proptest::test_runner::{Config, TestRunner};

        let cases = std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(48);
        let mut runner = TestRunner::new(Config {
            cases,
            ..Config::default()
        });
        runner
            .run(&any_program(), |program| {
                let creator = Pubkey::new_unique();
                let group_lengths = &[1u8, 2][..program.account_groups];
                let group_total: usize = group_lengths.iter().map(|len| *len as usize).sum();
                let total =
                    program.fixed_accounts + program.row_accounts * program.max_iterations + group_total;
                let runtime: Vec<Pubkey> = (0..total).map(|_| Pubkey::new_unique()).collect();
                let mut accounts = funded_accounts([creator], 10_000_000_000);
                for (index, address) in runtime.iter().enumerate() {
                    accounts.insert(
                        *address,
                        Account::new(index as u64 * 1_000, 0, &system_program::id()),
                    );
                }
                let context = context(accounts);
                let created = context
                    .process_instruction(&create_template_instruction(creator, 1, &program.bytes));
                prop_assert!(
                    created.program_result.is_ok(),
                    "finalize rejected a generated program: {created:#?}"
                );
                let (template, _) = find_template_pda(&creator, 1);

                for iterations in [program.min_iterations, program.max_iterations] {
                    let count = program.fixed_accounts + program.row_accounts * iterations;
                    let metas: Vec<AccountMeta> = runtime[..count]
                        .iter()
                        .chain(runtime[total - group_total..].iter())
                        .enumerate()
                        .map(|(idx, address)| AccountMeta::new_readonly(*address, idx == 0))
                        .collect();
                    let inputs = program.run_inputs(iterations, group_lengths);
                    let result =
                        context.process_instruction(&run_instruction(template, metas, &inputs));
                    if result.program_result.is_ok() {
                        continue;
                    }
                    let code = custom_code(&result);
                    let kind = code.map(|code| code & 0xffff);
                    prop_assert!(
                        kind.is_some_and(|kind| ALLOWED_RUNTIME_ERRORS.contains(&kind)),
                        "unexpected failure {code:?} (structural kinds are {STRUCTURAL_RUNTIME_ERRORS:?}): {result:#?}"
                    );
                }
                Ok(())
            })
            .unwrap_or_else(|failure| panic!("{failure}"));
    }

    /// Loads any BVM2 compiler fixture written by `pnpm fixtures`.
    fn fixture(name: &str) -> Vec<u8> {
        let hex = match name {
            "ensure-ata" => include_str!("../../../fixtures/ensure-ata.hex"),
            "assert-ata" => include_str!("../../../fixtures/assert-ata.hex"),
            "assert-ata-with-bump" => include_str!("../../../fixtures/assert-ata-with-bump.hex"),
            "carry-sum" => include_str!("../../../fixtures/carry-sum.hex"),
            "waterfall-payout" => include_str!("../../../fixtures/waterfall-payout.hex"),
            "checked-transfer-snapshot" => {
                include_str!("../../../fixtures/checked-transfer-snapshot.hex")
            }
            "return-data" => include_str!("../../../fixtures/return-data.hex"),
            "dynamic-read" => include_str!("../../../fixtures/dynamic-read.hex"),
            "pinned-mint-read" => include_str!("../../../fixtures/pinned-mint-read.hex"),
            "system-transfer" => include_str!("../../../fixtures/system-transfer.hex"),
            "batch-transfer-30" => include_str!("../../../fixtures/batch-transfer-30.hex"),
            "payroll-row-amounts" => include_str!("../../../fixtures/payroll-row-amounts.hex"),
            "group-forward-transfer" => include_str!("../../../fixtures/group-forward-transfer.hex"),
            "guard-signer-group" => include_str!("../../../fixtures/guard-signer-group.hex"),
            "if-else-branch" => include_str!("../../../fixtures/if-else-branch.hex"),
            "merkle-allowlist" => include_str!("../../../fixtures/merkle-allowlist.hex"),
            "capture-return-data" => include_str!("../../../fixtures/capture-return-data.hex"),
            "signed-delta" => include_str!("../../../fixtures/signed-delta.hex"),
            "revalidate-account" => include_str!("../../../fixtures/revalidate-account.hex"),
            "math-ops" => include_str!("../../../fixtures/math-ops.hex"),
            "output" => include_str!("../../../fixtures/output.hex"),
            "event-flag" => include_str!("../../../fixtures/event-flag.hex"),
            "loops" => include_str!("../../../fixtures/loops.hex"),
            "introspection" => include_str!("../../../fixtures/introspection.hex"),
            "signed-quote-settlement" => {
                include_str!("../../../fixtures/signed-quote-settlement.hex")
            }
            other => panic!("unknown fixture {other}"),
        };
        let bytes: Vec<u8> = hex
            .trim()
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        ProgramView::parse(&bytes)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .unwrap_or_else(|error| panic!("fixture {name} does not verify: {error}"));
        bytes
    }

    fn transaction_code(result: &TransactionResult) -> Option<(usize, u32)> {
        match &result.program_result {
            TransactionProgramResult::Failure(
                index,
                solana_program_error::ProgramError::Custom(code),
            ) => Some((*index, *code)),
            _ => None,
        }
    }

    fn fixture_failure(result: &TransactionResult, name: &str) -> Option<(usize, u32, String)> {
        let (index, code) = transaction_code(result)?;
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/manifest.json")).expect("manifest");
        let label = manifest[name]["sourceMap"]
            .as_array()?
            .iter()
            .find(|entry| entry["pc"] == code >> 16)?["label"]
            .as_str()?
            .to_owned();
        Some((index, code & 0xffff, label))
    }

    fn decode_kind(result: &mollusk_svm::result::InstructionResult) -> Option<u32> {
        custom_code(result).map(|code| code & 0xffff)
    }

    fn custom_code(result: &mollusk_svm::result::InstructionResult) -> Option<u32> {
        match &result.program_result {
            mollusk_svm::result::ProgramResult::Failure(
                solana_program_error::ProgramError::Custom(code),
            ) => Some(*code),
            _ => None,
        }
    }

    fn context(accounts: HashMap<Pubkey, Account>) -> MolluskContext<HashMap<Pubkey, Account>> {
        let mut mollusk = Mollusk::default();
        mollusk.add_program_with_loader_and_elf(&ID, &LOADER_V3, BALLISTA_ELF);
        token::add_program(&mut mollusk);
        associated_token::add_program(&mut mollusk);
        memo::add_program(&mut mollusk);
        mollusk.with_context(accounts)
    }

    fn funded_accounts<const N: usize>(
        addresses: [Pubkey; N],
        lamports: u64,
    ) -> HashMap<Pubkey, Account> {
        addresses
            .into_iter()
            .map(|address| (address, Account::new(lamports, 0, &system_program::id())))
            .collect()
    }

    fn lamports(context: &MolluskContext<HashMap<Pubkey, Account>>, address: Pubkey) -> u64 {
        context.account_store.borrow()[&address].lamports()
    }

    fn token_amount(context: &MolluskContext<HashMap<Pubkey, Account>>, address: Pubkey) -> u64 {
        let store = context.account_store.borrow();
        let data = store[&address].data();
        u64::from_le_bytes(data[64..72].try_into().expect("token amount"))
    }

    fn token_account_state(mint: Pubkey, owner: Pubkey, amount: u64) -> TokenAccount {
        TokenAccount {
            mint,
            owner,
            amount,
            delegate: COption::None,
            state: AccountState::Initialized,
            is_native: COption::None,
            delegated_amount: 0,
            close_authority: COption::None,
        }
    }

    fn system_transfer_template(batch_max: Option<u8>, require_guard: bool) -> Vec<u8> {
        let mut b = ProgramBuilder::new();
        let system = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let from = b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let to = if let Some(max) = batch_max {
            b.batch(max, 0);
            b.row_account(ACCOUNT_WRITABLE, None, None, 0)
        } else {
            b.account(ACCOUNT_WRITABLE, None, None, 0)
        };
        if require_guard {
            let guard_in = b.input(INPUT_BOOL, 0);
            let guard = b.load_input(guard_in);
            b.require(guard);
        }
        let amount_in = b.input(INPUT_U64, 0);
        let amount = b.load_input(amount_in);
        let assert_delta = batch_max.is_none() && require_guard;
        let before = assert_delta.then(|| b.account_lamports(from));
        b.mark_carry_limits();
        let disc = b.blob(&[2, 0, 0, 0]);
        let cpi = b.cpi(
            system,
            &[
                (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (to, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(disc),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        if batch_max.is_some() {
            b.for_each(|body| {
                body.invoke(cpi, None);
            });
        } else {
            b.invoke(cpi, None);
        }
        if let Some(before_reg) = before {
            let after = b.account_lamports(from);
            let expected = b.alu64(ALU64_SUB_U64, before_reg, amount);
            let ok = b.cmp64(CMP_EQ, after, expected);
            b.require(ok);
        }
        let bytes = b.build().expect("builds");
        ProgramView::parse(&bytes)
            .and_then(|p| p.verify(&ID.to_bytes(), 0, None))
            .expect("valid integration template");
        bytes
    }

    fn token_transfer_template(batch_max: u8) -> Vec<u8> {
        let mut b = ProgramBuilder::new();
        let token_prog = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(token::ID.to_bytes()),
            None,
            0,
        );
        let src = b.account(ACCOUNT_WRITABLE, None, Some(token::ID.to_bytes()), 0);
        let auth = b.account(ACCOUNT_SIGNER | ACCOUNT_STRICT_READONLY, None, None, 0);
        let dst = b.row_account(ACCOUNT_WRITABLE, None, Some(token::ID.to_bytes()), 0);
        b.batch(batch_max, 0);
        let amount_in = b.input(INPUT_U64, 0);
        let amount = b.load_input(amount_in);
        b.mark_carry_limits();
        let disc = b.blob(&[3]);
        let cpi = b.cpi(
            token_prog,
            &[
                (src, ACCOUNT_WRITABLE),
                (dst, ACCOUNT_WRITABLE),
                (auth, ACCOUNT_SIGNER),
            ],
            &[
                Segment::Literal(disc),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        b.for_each(|body| {
            body.invoke(cpi, None);
        });
        let bytes = b.build().expect("builds");
        ProgramView::parse(&bytes)
            .and_then(|p| p.verify(&ID.to_bytes(), 0, None))
            .expect("valid token batch template");
        bytes
    }

    fn ata_then_transfer_template(batch_max: u8) -> Vec<u8> {
        let mut b = ProgramBuilder::new();
        let ata_prog = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(associated_token::ID.to_bytes()),
            None,
            0,
        );
        let token_prog = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(token::ID.to_bytes()),
            None,
            0,
        );
        let sys_prog = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(system_program::id().to_bytes()),
            None,
            0,
        );
        let payer = b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let source = b.account(ACCOUNT_WRITABLE, None, None, 0);
        let auth = b.account(ACCOUNT_SIGNER | ACCOUNT_STRICT_READONLY, None, None, 0);
        let mint = b.account(ACCOUNT_STRICT_READONLY, None, None, 0);
        let row_owner = b.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
        let row_ata = b.row_account(ACCOUNT_WRITABLE, None, None, 0);
        b.batch(batch_max, 0);
        let amount_in = b.input(INPUT_U64, 0);
        let amount = b.load_input(amount_in);
        b.mark_carry_limits();
        let disc = b.blob(&[3]);
        let create_cpi = b.cpi(
            ata_prog,
            &[
                (payer, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (row_ata, ACCOUNT_WRITABLE),
                (row_owner, 0),
                (mint, 0),
                (sys_prog, 0),
                (token_prog, 0),
            ],
            &[],
        );
        let xfer_cpi = b.cpi(
            token_prog,
            &[
                (source, ACCOUNT_WRITABLE),
                (row_ata, ACCOUNT_WRITABLE),
                (auth, ACCOUNT_SIGNER),
            ],
            &[
                Segment::Literal(disc),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        b.for_each(|body| {
            let owner_k = body.account_key(row_owner);
            let tok_k = body.account_key(token_prog);
            let mint_k = body.account_key(mint);
            let derived = body.derive_pda(
                ata_prog,
                &[
                    Segment::Register(DATA_REG_PUBKEY, owner_k),
                    Segment::Register(DATA_REG_PUBKEY, tok_k),
                    Segment::Register(DATA_REG_PUBKEY, mint_k),
                ],
            );
            let ata_k = body.account_key(row_ata);
            let same = body.eq_fixed(false, false, derived, ata_k);
            body.require(same);
            let empty = body.account_is_empty(row_ata);
            body.invoke(create_cpi, Some(empty));
            body.invoke(xfer_cpi, None);
        });
        let bytes = b.build().expect("builds");
        ProgramView::parse(&bytes)
            .and_then(|p| p.verify(&ID.to_bytes(), 0, None))
            .expect("valid ATA + transfer template");
        bytes
    }

    fn find_template_pda(creator: &Pubkey, template_id: u16) -> (Pubkey, u8) {
        Pubkey::find_program_address(
            &[TEMPLATE_SEED, creator.as_ref(), &template_id.to_le_bytes()],
            &ID,
        )
    }

    fn find_fee_config_pda() -> (Pubkey, u8) {
        Pubkey::find_program_address(&[FEE_CONFIG_SEED], &ID)
    }

    fn template_hash(payload: &[u8]) -> [u8; 32] {
        solana_sha256_hasher::hash(payload).to_bytes()
    }

    fn create_template_instruction(
        creator: Pubkey,
        template_id: u16,
        payload: &[u8],
    ) -> Instruction {
        create_template_instruction_with_flags(creator, template_id, 0, payload)
    }

    fn create_template_instruction_with_flags(
        creator: Pubkey,
        template_id: u16,
        flags: u8,
        payload: &[u8],
    ) -> Instruction {
        let (template, _) = find_template_pda(&creator, template_id);
        let (fee_config, _) = find_fee_config_pda();
        let hash = template_hash(payload);
        Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new_readonly(fee_config, false),
            ],
            data: encode_create_template(template_id, flags, &hash, payload),
        }
    }

    fn begin_template_instruction(
        creator: Pubkey,
        template_id: u16,
        payload_len: u32,
        payload_hash: [u8; 32],
    ) -> Instruction {
        begin_template_instruction_with_flags(creator, template_id, 0, payload_len, payload_hash)
    }

    fn begin_template_instruction_with_flags(
        creator: Pubkey,
        template_id: u16,
        flags: u8,
        payload_len: u32,
        payload_hash: [u8; 32],
    ) -> Instruction {
        let (template, _) = find_template_pda(&creator, template_id);
        Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(system_program::id(), false),
            ],
            data: encode_begin_template(template_id, flags, payload_len, &payload_hash),
        }
    }

    fn write_template_chunk_instruction(
        creator: Pubkey,
        template: Pubkey,
        offset: u32,
        bytes: &[u8],
    ) -> Instruction {
        Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
            ],
            data: encode_write_template_chunk(offset, bytes),
        }
    }

    fn finalize_template_instruction(creator: Pubkey, template: Pubkey) -> Instruction {
        let (fee_config, _) = find_fee_config_pda();
        Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new_readonly(fee_config, false),
            ],
            data: encode_finalize_template(),
        }
    }

    fn cancel_template_instruction(creator: Pubkey, template: Pubkey) -> Instruction {
        Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
            ],
            data: encode_cancel_template(),
        }
    }

    fn close_template_instruction(creator: Pubkey, template: Pubkey) -> Instruction {
        Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
            ],
            data: encode_close_template(),
        }
    }

    fn run_instruction(
        template: Pubkey,
        mut runtime_accounts: Vec<AccountMeta>,
        run_inputs: &[u8],
    ) -> Instruction {
        let mut accounts = Vec::with_capacity(1 + runtime_accounts.len());
        accounts.push(AccountMeta::new_readonly(template, false));
        accounts.append(&mut runtime_accounts);
        Instruction {
            program_id: ID,
            accounts,
            data: encode_run(RunFlags::NONE, run_inputs),
        }
    }

    fn run_checked_instruction(
        template: Pubkey,
        expected_hash: [u8; 32],
        required_cap_flags: u32,
        mut runtime_accounts: Vec<AccountMeta>,
        run_inputs: &[u8],
    ) -> Instruction {
        let mut accounts = Vec::with_capacity(1 + runtime_accounts.len());
        accounts.push(AccountMeta::new_readonly(template, false));
        accounts.append(&mut runtime_accounts);
        Instruction {
            program_id: ID,
            accounts,
            data: encode_run_checked(
                RunFlags::NONE,
                &expected_hash,
                required_cap_flags,
                run_inputs,
            ),
        }
    }

    fn run_inline_instruction(
        program_bytes: &[u8],
        runtime_accounts: Vec<AccountMeta>,
        run_inputs: &[u8],
    ) -> Instruction {
        Instruction {
            program_id: ID,
            accounts: runtime_accounts,
            data: encode_run_inline(RunFlags::NONE, program_bytes, run_inputs),
        }
    }
}
