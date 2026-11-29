//! Phase 3 SOL-only protocol creation fees end-to-end LiteSVM integration test:
//! deploys compiled `target/deploy/ballista.so` via a real BPF Loader Upgradeable v3 `Program` +
//! `ProgramData` account pair, initializes `FeeConfig` (`14`), verifies live SOL fee collection on
//! `CreateTemplate` (`0`), chunked `BeginTemplate -> WriteTemplateChunk -> FinalizeTemplate` (`3`),
//! and `CreateGrant` (`9`), and verifies `UpdateFeeConfig` (`15`) rotation + irreversible freeze
//! alongside permanently free execution.

use {
    ballista_protocol_tests::{
        decode_hex,
        snapshot::BALLISTA_SO,
        tx,
        wallet::{fund, keypair, SOL},
    },
    ballista_sdk::{
        ballista_common::template::{
            FEE_CONFIG_ACCOUNT_LEN, PROGRAM_DATA_HEADER_LEN,
            UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
        },
        begin_template_instruction, close_template_instruction, create_grant,
        create_template_instruction, create_template_instruction_with_fee,
        decode_fee_config_account, finalize_template_instruction,
        finalize_template_instruction_with_fee, find_fee_config_pda, find_grant_pda,
        find_policy_vault_pda, find_program_data_pda, find_template_pda, init_fee_config,
        run_instruction, template_hash, update_fee_config, write_template_chunk_instruction,
        CreateGrantParams, InitFeeConfigParams, RunInputs, UpdateFeeConfigParams,
        BPF_LOADER_UPGRADEABLE_PROGRAM_ID, DEFAULT_GRANT_FEE_LAMPORTS,
        DEFAULT_TEMPLATE_FEE_LAMPORTS, SYSTEM_PROGRAM_ID,
    },
    litesvm::LiteSVM,
    solana_account::Account,
    solana_address::Address,
    solana_instruction::AccountMeta,
    solana_signer::Signer,
    std::fs,
};

const SYSTEM_TRANSFER_HEX: &str = include_str!("../../../fixtures/system-transfer.hex");
const AI_AGENT_VAULT_HEX: &str = include_str!("../../../fixtures/ai-agent-payment-vault.hex");

/// Deploys compiled `ballista.so` into LiteSVM as a real BPF Loader Upgradeable v3 program with
/// `upgrade_authority` recorded in its canonical `ProgramData` account.
fn deploy_upgradeable_ballista(svm: &mut LiteSVM, upgrade_authority: Address) -> Address {
    let elf = fs::read(BALLISTA_SO).unwrap_or_else(|err| {
        panic!("reading {BALLISTA_SO} failed ({err}); build programs/ballista first")
    });
    let (program_data_pda, _) = find_program_data_pda();

    // 1. Write ProgramData first so LiteSVM compiles and caches the ELF when the Program account
    //    is written (mirrors `Snapshot::into_svm`).
    let mut pd_data = Vec::with_capacity(PROGRAM_DATA_HEADER_LEN + elf.len());
    pd_data.extend_from_slice(&UPGRADEABLE_LOADER_STATE_PROGRAM_DATA.to_le_bytes());
    pd_data.extend_from_slice(&1u64.to_le_bytes()); // slot
    pd_data.push(1u8); // Option::Some(upgrade_authority)
    pd_data.extend_from_slice(upgrade_authority.as_ref());
    pd_data.extend_from_slice(&elf);
    let pd_rent = svm.minimum_balance_for_rent_exemption(pd_data.len());
    svm.set_account(
        program_data_pda,
        Account {
            lamports: pd_rent,
            data: pd_data,
            owner: BPF_LOADER_UPGRADEABLE_PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        },
    )
    .expect("set ProgramData account");

    // 2. Write the executable Program account (`UpgradeableLoaderState::Program` = disc 2).
    let mut prog_data = Vec::with_capacity(36);
    prog_data.extend_from_slice(&2u32.to_le_bytes());
    prog_data.extend_from_slice(program_data_pda.as_ref());
    let prog_rent = svm.minimum_balance_for_rent_exemption(prog_data.len());
    svm.set_account(
        ballista_sdk::ID,
        Account {
            lamports: prog_rent,
            data: prog_data,
            owner: BPF_LOADER_UPGRADEABLE_PROGRAM_ID,
            executable: true,
            rent_epoch: 0,
        },
    )
    .expect("set Program account");

    let deployed = svm
        .accounts_db()
        .programs_cache
        .find(&ballista_sdk::ID)
        .is_some_and(|entry| !entry.is_tombstone());
    assert!(deployed, "Ballista must be compiled from real ProgramData");
    program_data_pda
}

#[test]
fn end_to_end_init_fee_config_and_live_creation_fee_collection_in_litesvm() {
    let mut svm = LiteSVM::new();

    let upgrade_authority = keypair(b"ballista-phase3-upgrade-auth-001");
    let fee_authority = keypair(b"ballista-phase3-config-auth--001");
    let payer = keypair(b"ballista-phase3-init-payer---001");
    let creator = keypair(b"ballista-phase3-creator------001");
    let owner = keypair(b"ballista-phase3-vault-owner--001");
    let relayer = keypair(b"ballista-phase3-grant-payer--001");
    let delegate = keypair(b"ballista-phase3-delegate-----001");
    let treasury = keypair(b"ballista-phase3-treasury-----001").pubkey();
    let treasury2 = keypair(b"ballista-phase3-treasury-----002").pubkey();
    let recipient = keypair(b"ballista-phase3-recipient----001").pubkey();

    deploy_upgradeable_ballista(&mut svm, upgrade_authority.pubkey());

    for addr in [
        upgrade_authority.pubkey(),
        fee_authority.pubkey(),
        payer.pubkey(),
        creator.pubkey(),
        owner.pubkey(),
        relayer.pubkey(),
        treasury,
        treasury2,
        recipient,
    ] {
        fund(&mut svm, &addr, 10 * SOL);
    }

    let transfer_payload = decode_hex(SYSTEM_TRANSFER_HEX);
    let vault_payload = decode_hex(AI_AGENT_VAULT_HEX);
    let (fee_config_pda, fee_bump) = find_fee_config_pda();

    // 1. Before InitFeeConfig: CreateTemplate succeeds with 0 protocol fee.
    let pre_init_creator = svm.get_balance(&creator.pubkey()).unwrap();
    let pre_init_ix = create_template_instruction(creator.pubkey(), 1, false, &transfer_payload);
    let pre_init_out = tx::send(&mut svm, &creator, &[], &[pre_init_ix], &[]).unwrap();
    let (pre_tpl, _) = find_template_pda(&creator.pubkey(), 1);
    let pre_rent = svm.get_account(&pre_tpl).unwrap().lamports;
    assert_eq!(
        svm.get_balance(&creator.pubkey()),
        Some(pre_init_creator - pre_rent - pre_init_out.fee)
    );

    // 2. InitFeeConfig with real ProgramData, separate readonly upgrade_authority + writable payer.
    let auth_before = svm.get_balance(&upgrade_authority.pubkey()).unwrap();
    let payer_before = svm.get_balance(&payer.pubkey()).unwrap();
    let init_ix = init_fee_config(
        &InitFeeConfigParams::new(
            upgrade_authority.pubkey(),
            fee_authority.pubkey(),
            treasury,
        )
        .payer(payer.pubkey()),
    )
    .expect("valid InitFeeConfig params");
    let init_out = tx::send(&mut svm, &payer, &[&upgrade_authority], &[init_ix.clone()], &[])
        .unwrap_or_else(|err| panic!("InitFeeConfig failed: {err:?}"));

    let fc_account = svm
        .get_account(&fee_config_pda)
        .expect("FeeConfig PDA created");
    assert_eq!(fc_account.owner, ballista_sdk::ID);
    assert_eq!(fc_account.data.len(), FEE_CONFIG_ACCOUNT_LEN);
    let fc_rent = svm.minimum_balance_for_rent_exemption(FEE_CONFIG_ACCOUNT_LEN);
    assert_eq!(fc_account.lamports, fc_rent);
    assert_eq!(svm.get_balance(&upgrade_authority.pubkey()), Some(auth_before));
    assert_eq!(
        svm.get_balance(&payer.pubkey()),
        Some(payer_before - fc_rent - init_out.fee)
    );

    let decoded = decode_fee_config_account(&fc_account.data).expect("FeeConfig decodes");
    assert_eq!(decoded.header().bump(), fee_bump);
    assert_eq!(
        decoded.header().authority(),
        fee_authority.pubkey().as_array()
    );
    assert_eq!(decoded.header().treasury(), treasury.as_array());
    assert_eq!(
        decoded.header().template_fee_lamports(),
        DEFAULT_TEMPLATE_FEE_LAMPORTS
    );
    assert_eq!(
        decoded.header().grant_fee_lamports(),
        DEFAULT_GRANT_FEE_LAMPORTS
    );
    assert!(!decoded.header().is_frozen());

    // Second InitFeeConfig rejected with FeeConfigAlreadyInitialized (6053).
    let reinit_err = tx::send(&mut svm, &payer, &[&upgrade_authority], &[init_ix], &[]).unwrap_err();
    assert_eq!(
        tx::ballista_error(&reinit_err),
        Some(("FeeConfigAlreadyInitialized", 0))
    );

    // 3. Live CreateTemplate: omitting treasury fails InvalidFeeTreasury (6057); passing treasury
    //    charges exact DEFAULT_TEMPLATE_FEE_LAMPORTS (10_000_000).
    let missing_tr_ct = create_template_instruction(creator.pubkey(), 2, true, &vault_payload);
    let err = tx::send(&mut svm, &creator, &[], &[missing_tr_ct], &[]).unwrap_err();
    assert_eq!(tx::ballista_error(&err), Some(("InvalidFeeTreasury", 0)));

    let creator_before = svm.get_balance(&creator.pubkey()).unwrap();
    let treasury_before = svm.get_balance(&treasury).unwrap();
    let create_ix = create_template_instruction_with_fee(
        creator.pubkey(),
        2,
        true,
        &vault_payload,
        Some(treasury),
    );
    let create_out = tx::send(&mut svm, &creator, &[], &[create_ix], &[]).unwrap();
    let (vault_tpl, _) = find_template_pda(&creator.pubkey(), 2);
    let vault_tpl_rent = svm.get_account(&vault_tpl).unwrap().lamports;
    assert_eq!(
        svm.get_balance(&creator.pubkey()),
        Some(creator_before - vault_tpl_rent - DEFAULT_TEMPLATE_FEE_LAMPORTS - create_out.fee)
    );
    assert_eq!(
        svm.get_balance(&treasury),
        Some(treasury_before + DEFAULT_TEMPLATE_FEE_LAMPORTS)
    );

    // 4. Live chunked upload: BeginTemplate (0 fee) -> 2x WriteTemplateChunk (0 fee) ->
    //    FinalizeTemplate (exact 10_000_000 fee, zero bypass!).
    let (chunked_tpl, _) = find_template_pda(&creator.pubkey(), 3);
    let chunked_hash = template_hash(&transfer_payload);
    let treasury_before_chunk = svm.get_balance(&treasury).unwrap();

    let begin_ix = begin_template_instruction(
        creator.pubkey(),
        3,
        false,
        transfer_payload.len() as u32,
        chunked_hash,
    );
    tx::send(&mut svm, &creator, &[], &[begin_ix], &[]).unwrap();
    assert_eq!(svm.get_balance(&treasury), Some(treasury_before_chunk));

    let mid = transfer_payload.len() / 2;
    let w1 = write_template_chunk_instruction(
        creator.pubkey(),
        chunked_tpl,
        0,
        &transfer_payload[..mid],
    );
    let w2 = write_template_chunk_instruction(
        creator.pubkey(),
        chunked_tpl,
        mid as u32,
        &transfer_payload[mid..],
    );
    tx::send(&mut svm, &creator, &[], &[w1, w2], &[]).unwrap();
    assert_eq!(svm.get_balance(&treasury), Some(treasury_before_chunk));

    // FinalizeTemplate without treasury rejected with InvalidFeeTreasury (6057).
    let fin_no_tr = finalize_template_instruction(creator.pubkey(), chunked_tpl);
    let fin_err = tx::send(&mut svm, &creator, &[], &[fin_no_tr], &[]).unwrap_err();
    assert_eq!(tx::ballista_error(&fin_err), Some(("InvalidFeeTreasury", 0)));
    assert_eq!(svm.get_balance(&treasury), Some(treasury_before_chunk));

    // FinalizeTemplate with treasury charges exact DEFAULT_TEMPLATE_FEE_LAMPORTS.
    let creator_before_fin = svm.get_balance(&creator.pubkey()).unwrap();
    let tpl_rent_before_fin = svm.get_account(&chunked_tpl).unwrap().lamports;
    let fin_ix = finalize_template_instruction_with_fee(creator.pubkey(), chunked_tpl, Some(treasury));
    let fin_out = tx::send(&mut svm, &creator, &[], &[fin_ix], &[]).unwrap();
    assert_eq!(
        svm.get_balance(&creator.pubkey()),
        Some(creator_before_fin - DEFAULT_TEMPLATE_FEE_LAMPORTS - fin_out.fee)
    );
    assert_eq!(
        svm.get_balance(&treasury),
        Some(treasury_before_chunk + DEFAULT_TEMPLATE_FEE_LAMPORTS)
    );
    assert_eq!(
        svm.get_account(&chunked_tpl).unwrap().lamports,
        tpl_rent_before_fin
    );

    // 5. Live CreateGrant (`owner != payer`, Squads-style): omitting treasury fails 6057; passing
    //    treasury deducts `grant_rent + 2_000_000` from relayer and 0 from readonly owner.
    let cg_no_tr = create_grant(
        &CreateGrantParams::private(owner.pubkey(), vault_tpl, delegate.pubkey())
            .payer(relayer.pubkey())
            .state_len(16),
    )
    .expect("valid params");
    let cg_err = tx::send(&mut svm, &relayer, &[&owner], &[cg_no_tr], &[]).unwrap_err();
    assert_eq!(tx::ballista_error(&cg_err), Some(("InvalidFeeTreasury", 0)));

    let owner_before = svm.get_balance(&owner.pubkey()).unwrap();
    let relayer_before = svm.get_balance(&relayer.pubkey()).unwrap();
    let treasury_before_cg = svm.get_balance(&treasury).unwrap();
    let cg_ix = create_grant(
        &CreateGrantParams::private(owner.pubkey(), vault_tpl, delegate.pubkey())
            .payer(relayer.pubkey())
            .state_len(16)
            .fee_treasury(treasury),
    )
    .expect("valid params");
    let cg_out = tx::send(&mut svm, &relayer, &[&owner], &[cg_ix], &[]).unwrap();

    let (vault_pda, _) = find_policy_vault_pda(&owner.pubkey(), &vault_tpl, 0);
    let (grant_pda, _) = find_grant_pda(&vault_pda, 0);
    let grant_rent = svm.get_account(&grant_pda).unwrap().lamports;
    assert_eq!(svm.get_balance(&owner.pubkey()), Some(owner_before));
    assert_eq!(
        svm.get_balance(&relayer.pubkey()),
        Some(relayer_before - grant_rent - DEFAULT_GRANT_FEE_LAMPORTS - cg_out.fee)
    );
    assert_eq!(
        svm.get_balance(&treasury),
        Some(treasury_before_cg + DEFAULT_GRANT_FEE_LAMPORTS)
    );

    // 6. Execution (`Run`) and closure (`CloseTemplate`) remain 100% free while fees are active.
    let treasury_before_free = svm.get_balance(&treasury).unwrap();
    let run_ix = run_instruction(
        chunked_tpl,
        vec![
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            AccountMeta::new(creator.pubkey(), true),
            AccountMeta::new(recipient, false),
        ],
        &RunInputs::new().u64(50_000).finish(),
    );
    tx::send(&mut svm, &creator, &[], &[run_ix], &[]).unwrap();
    let close_ix = close_template_instruction(creator.pubkey(), chunked_tpl);
    tx::send(&mut svm, &creator, &[], &[close_ix], &[]).unwrap();
    assert_eq!(svm.get_balance(&treasury), Some(treasury_before_free));

    // 7. UpdateFeeConfig freeze transition commits new treasury & fees and permanently locks config.
    let freeze_ix = update_fee_config(&UpdateFeeConfigParams::freeze(
        fee_authority.pubkey(),
        treasury2,
        5_000_000,
        1_000_000,
    ))
    .expect("valid freeze params");
    tx::send(&mut svm, &payer, &[&fee_authority], &[freeze_ix], &[]).unwrap();
    let frozen_acct = svm.get_account(&fee_config_pda).unwrap();
    let frozen_decoded = decode_fee_config_account(&frozen_acct.data).unwrap();
    assert!(frozen_decoded.header().is_frozen());
    assert_eq!(frozen_decoded.header().treasury(), treasury2.as_array());
    assert_eq!(frozen_decoded.header().template_fee_lamports(), 5_000_000);
    assert_eq!(frozen_decoded.header().grant_fee_lamports(), 1_000_000);

    let post_freeze_ix = update_fee_config(&UpdateFeeConfigParams::new(
        fee_authority.pubkey(),
        treasury,
        0,
        0,
    ))
    .expect("valid params");
    let freeze_err =
        tx::send(&mut svm, &payer, &[&fee_authority], &[post_freeze_ix], &[]).unwrap_err();
    assert_eq!(tx::ballista_error(&freeze_err), Some(("FeeConfigFrozen", 0)));
}
