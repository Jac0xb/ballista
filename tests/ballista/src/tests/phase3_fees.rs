//! Phase 3 SOL-Only Protocol Creation Fees End-to-End SBF Integration Suite.
//!
//! Exercises `InitFeeConfig` (`14`), `UpdateFeeConfig` (`15`), and creation-fee enforcement on
//! `CreateTemplate` (`0`), `FinalizeTemplate` (`3`), and `CreateGrant` (`9`) against the real
//! compiled `target/deploy/ballista.so` SBF binary via Mollusk:
//! - Uninitialized pass-through (0 fee) and fail-closed `InvalidFeeConfig` (`6052`)
//! - `InitFeeConfig` BPF Loader v3 `ProgramData` upgrade-authority checks, pre-funded PDA
//!   tolerance (1-lamport dust, exact rent, 10 SOL over-funding), genesis freeze, Refinement B
//! - Live fee collection with exact lamport deltas, chunked-upload anti-bypass, failed-finalize
//!   0-fee guarantee, Refinement C readonly-creator guard, treasury anti-aliasing, self-payment,
//!   configured 0-fee, and all 11 permanently free instructions at max caps
//! - `UpdateFeeConfig` rotation, caps, Refinement B, irreversible freeze (`6055`), and
//!   non-closability of the singleton `FeeConfig` PDA.

use super::*;
use ballista_common::{
    instruction::{
        encode_close_grant, encode_create_grant, encode_init_fee_config, encode_revoke_grant,
        encode_run_as_grant, encode_update_fee_config, encode_vault_owner_invoke,
        FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
    },
    template::{
        FeeConfigAccount, FeeConfigHeader, ACCOUNT_VAULT_SIGNER,
        BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS, CAP_ALL_PROGRAMS_PINNED,
        DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS, EMPTY_BOUND_PARAMS_HASH,
        FEE_CONFIG_ACCOUNT_LEN, GRANT_SEED, MAX_GRANT_FEE_LAMPORTS, MAX_TEMPLATE_FEE_LAMPORTS,
        PROGRAM_DATA_HEADER_LEN, TEMPLATE_FLAG_IMMUTABLE, UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
        VAULT_SEED,
    },
};
use mollusk_svm::result::ProgramResult;
use solana_program_error::ProgramError;

const BPF_LOADER_UPGRADEABLE_ID: Pubkey =
    Pubkey::new_from_array(BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS);

// Runtime error kinds (6000..=6057)
const INVALID_INSTRUCTION_DATA: u32 = 6000;
const INVALID_TEMPLATE_ACCOUNT: u32 = 6001;
const INVALID_CHUNK_OFFSET: u32 = 6007;
const HASH_MISMATCH: u32 = 6008;
const INVALID_ACCOUNT_RANGE: u32 = 6012;
const ACCOUNT_NOT_WRITABLE: u32 = 6033;
const INVALID_GRANT_ACCOUNT: u32 = 6034;
const INVALID_FEE_CONFIG: u32 = 6052;
const FEE_CONFIG_ALREADY_INITIALIZED: u32 = 6053;
const INVALID_FEE_AUTHORITY: u32 = 6054;
const FEE_CONFIG_FROZEN: u32 = 6055;
const FEE_EXCEEDS_CAP: u32 = 6056;
const INVALID_FEE_TREASURY: u32 = 6057;

fn find_program_data_pda() -> (Pubkey, u8) {
    Pubkey::find_program_address(&[ID.as_ref()], &BPF_LOADER_UPGRADEABLE_ID)
}

fn find_vault_pda(owner: &Pubkey, policy_template: &Pubkey, salt: u16) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[
            VAULT_SEED,
            owner.as_ref(),
            policy_template.as_ref(),
            &salt.to_le_bytes(),
        ],
        &ID,
    )
}

fn find_grant_pda(vault_pda: &Pubkey, grant_id: u16) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[GRANT_SEED, vault_pda.as_ref(), &grant_id.to_le_bytes()], &ID)
}

fn program_data_account(upgrade_authority: Option<Pubkey>) -> Account {
    let mut data = vec![0u8; PROGRAM_DATA_HEADER_LEN + 64];
    data[0..4].copy_from_slice(&UPGRADEABLE_LOADER_STATE_PROGRAM_DATA.to_le_bytes());
    data[4..12].copy_from_slice(&123_456u64.to_le_bytes());
    if let Some(auth) = upgrade_authority {
        data[12] = 1;
        data[13..45].copy_from_slice(auth.as_ref());
    }
    let mut acct = Account::new(10_000_000, data.len(), &BPF_LOADER_UPGRADEABLE_ID);
    acct.data = data;
    acct
}

fn program_error(result: &mollusk_svm::result::InstructionResult) -> Option<ProgramError> {
    match &result.program_result {
        ProgramResult::Failure(err) => Some(err.clone()),
        _ => None,
    }
}

fn trivial_payload() -> Vec<u8> {
    let mut b = ProgramBuilder::new();
    let ok = b.const_bool(true);
    b.require(ok);
    b.build().expect("trivial payload builds")
}

/// Minimal vault-eligible immutable policy template (vault-signed SOL transfer).
fn vault_transfer_payload() -> Vec<u8> {
    let mut b = ProgramBuilder::new();
    let sys = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let vault = b.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let dst = b.account(ACCOUNT_WRITABLE, None, None, 0);
    let amount_in = b.input(INPUT_U64, 0);
    let amount = b.load_input(amount_in);
    let disc = b.blob(&2u32.to_le_bytes());
    let cpi = b.cpi(
        sys,
        &[
            (vault, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE),
            (dst, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(disc),
            Segment::Register(DATA_REG_U64, amount),
        ],
    );
    b.invoke_vault_signed(cpi, None);
    let bytes = b.build().expect("vault transfer payload builds");
    ProgramView::parse(&bytes)
        .and_then(|p| p.verify(&ID.to_bytes(), TEMPLATE_FLAG_IMMUTABLE, None))
        .expect("vault transfer payload verifies immutably");
    bytes
}

/// Empty-code BVM2 payload that parses cleanly but fails verification (verifier error 61xx).
fn unverifiable_payload() -> Vec<u8> {
    ProgramBuilder::new().build().expect("empty code builds")
}

fn init_fee_config_ix(
    upgrade_authority: Pubkey,
    payer: Pubkey,
    flags: u8,
    authority: Pubkey,
    treasury: Pubkey,
    template_fee: u64,
    grant_fee: u64,
) -> Instruction {
    let (program_data, _) = find_program_data_pda();
    let (fee_config, _) = find_fee_config_pda();
    let auth_meta = if upgrade_authority == payer {
        AccountMeta::new(upgrade_authority, true)
    } else {
        AccountMeta::new_readonly(upgrade_authority, true)
    };
    Instruction {
        program_id: ID,
        accounts: vec![
            auth_meta,
            AccountMeta::new(payer, true),
            AccountMeta::new_readonly(program_data, false),
            AccountMeta::new(fee_config, false),
            AccountMeta::new_readonly(system_program::id(), false),
        ],
        data: encode_init_fee_config(
            flags,
            &authority.to_bytes(),
            &treasury.to_bytes(),
            template_fee,
            grant_fee,
        ),
    }
}

fn update_fee_config_ix(
    authority: Pubkey,
    flags: u8,
    new_authority: Pubkey,
    new_treasury: Pubkey,
    template_fee: u64,
    grant_fee: u64,
) -> Instruction {
    let (fee_config, _) = find_fee_config_pda();
    Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(authority, true),
            AccountMeta::new(fee_config, false),
        ],
        data: encode_update_fee_config(
            flags,
            &new_authority.to_bytes(),
            &new_treasury.to_bytes(),
            template_fee,
            grant_fee,
        ),
    }
}

fn create_template_with_fee_ix(
    creator: Pubkey,
    template_id: u16,
    flags: u8,
    payload: &[u8],
    treasury: Option<Pubkey>,
) -> Instruction {
    let (template, _) = find_template_pda(&creator, template_id);
    let (fee_config, _) = find_fee_config_pda();
    let hash = template_hash(payload);
    let mut accounts = vec![
        AccountMeta::new(creator, true),
        AccountMeta::new(template, false),
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new_readonly(fee_config, false),
    ];
    if let Some(tr) = treasury {
        accounts.push(AccountMeta::new(tr, false));
    }
    Instruction {
        program_id: ID,
        accounts,
        data: encode_create_template(template_id, flags, &hash, payload),
    }
}

fn finalize_template_with_fee_ix(
    creator: Pubkey,
    template: Pubkey,
    treasury: Option<Pubkey>,
) -> Instruction {
    let (fee_config, _) = find_fee_config_pda();
    let mut accounts = vec![
        AccountMeta::new(creator, true),
        AccountMeta::new(template, false),
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new_readonly(fee_config, false),
    ];
    if let Some(tr) = treasury {
        accounts.push(AccountMeta::new(tr, false));
    }
    Instruction {
        program_id: ID,
        accounts,
        data: encode_finalize_template(),
    }
}

fn create_grant_with_fee_ix(
    owner: Pubkey,
    payer: Pubkey,
    template: Pubkey,
    salt: u16,
    grant_id: u16,
    delegate: Pubkey,
    treasury: Option<Pubkey>,
) -> (Instruction, Pubkey, u8, Pubkey) {
    let (vault_pda, vault_bump) = find_vault_pda(&owner, &template, salt);
    let (grant_pda, _) = find_grant_pda(&vault_pda, grant_id);
    let (fee_config, _) = find_fee_config_pda();
    let owner_meta = if owner == payer {
        AccountMeta::new(owner, true)
    } else {
        AccountMeta::new_readonly(owner, true)
    };
    let mut accounts = vec![
        owner_meta,
        AccountMeta::new(payer, true),
        AccountMeta::new_readonly(template, false),
        AccountMeta::new(grant_pda, false),
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new_readonly(fee_config, false),
    ];
    if let Some(tr) = treasury {
        accounts.push(AccountMeta::new(tr, false));
    }
    let ix = Instruction {
        program_id: ID,
        accounts,
        data: encode_create_grant(
            salt,
            grant_id,
            0,
            0,
            0,
            0,
            0,
            &delegate.to_bytes(),
            &EMPTY_BOUND_PARAMS_HASH,
            &[],
        ),
    };
    (ix, vault_pda, vault_bump, grant_pda)
}

// =========================================================================
// 1. Uninitialized FeeConfig (0 Fee) & Fail-Closed InvalidFeeConfig (6052)
// =========================================================================

#[test]
fn uninitialized_fee_config_allows_zero_fee_and_fails_closed_on_corrupt_or_missing() {
    let creator = Pubkey::new_unique();
    let owner = Pubkey::new_unique();
    let delegate = Pubkey::new_unique();
    let bogus_treasury = Pubkey::new_unique();
    let wrong_fee_config = Pubkey::new_unique();
    let (fee_config, fee_bump) = find_fee_config_pda();

    let mut accounts = funded_accounts([creator, owner, bogus_treasury], 10_000_000_000);
    accounts.insert(fee_config, Account::new(0, 0, &system_program::id()));
    let ctx = context(accounts);

    let payload = vault_transfer_payload();
    let hash = template_hash(&payload);

    // 1. Uninitialized (System-owned, 0 B): CreateTemplate succeeds with 0 fee both with and
    //    without a trailing treasury account (even readonly!).
    let creator_before = lamports(&ctx, creator);
    let tr_before = lamports(&ctx, bogus_treasury);
    let r1 = ctx.process_instruction(&create_template_with_fee_ix(
        creator,
        1,
        TEMPLATE_FLAG_IMMUTABLE,
        &payload,
        None,
    ));
    assert!(r1.program_result.is_ok(), "{r1:#?}");
    let (tpl1, _) = find_template_pda(&creator, 1);
    let tpl_rent = lamports(&ctx, tpl1);
    assert_eq!(lamports(&ctx, creator), creator_before - tpl_rent);
    assert_eq!(lamports(&ctx, bogus_treasury), tr_before);

    // Trailing readonly bogus treasury is ignored when uninitialized.
    let mut create_with_ro_tr = create_template_with_fee_ix(
        creator,
        2,
        TEMPLATE_FLAG_IMMUTABLE,
        &payload,
        Some(bogus_treasury),
    );
    create_with_ro_tr.accounts[4].is_writable = false;
    let r2 = ctx.process_instruction(&create_with_ro_tr);
    assert!(r2.program_result.is_ok(), "{r2:#?}");
    assert_eq!(lamports(&ctx, bogus_treasury), tr_before);

    // 2. Uninitialized FinalizeTemplate succeeds with 0 fee (with and without trailing treasury).
    for (id, with_trailing) in [(3u16, false), (4u16, true)] {
        let (tpl, _) = find_template_pda(&creator, id);
        assert!(ctx
            .process_instruction(&begin_template_instruction_with_flags(
                creator,
                id,
                TEMPLATE_FLAG_IMMUTABLE,
                payload.len() as u32,
                hash,
            ))
            .program_result
            .is_ok());
        assert!(ctx
            .process_instruction(&write_template_chunk_instruction(creator, tpl, 0, &payload))
            .program_result
            .is_ok());
        let before_fin = lamports(&ctx, creator);
        let mut fin_ix = finalize_template_with_fee_ix(
            creator,
            tpl,
            with_trailing.then_some(bogus_treasury),
        );
        if with_trailing {
            fin_ix.accounts[4].is_writable = false;
        }
        let r_fin = ctx.process_instruction(&fin_ix);
        assert!(r_fin.program_result.is_ok(), "id={id}: {r_fin:#?}");
        assert_eq!(lamports(&ctx, creator), before_fin);
        assert_eq!(lamports(&ctx, bogus_treasury), tr_before);
    }

    // 3. Uninitialized CreateGrant succeeds with 0 fee (with and without trailing treasury).
    for (grant_id, with_trailing) in [(0u16, false), (1u16, true)] {
        let before_owner = lamports(&ctx, owner);
        let (mut cg_ix, _, _, grant_pda) = create_grant_with_fee_ix(
            owner,
            owner,
            tpl1,
            0,
            grant_id,
            delegate,
            with_trailing.then_some(bogus_treasury),
        );
        if with_trailing {
            cg_ix.accounts[6].is_writable = false;
        }
        let r_cg = ctx.process_instruction(&cg_ix);
        assert!(r_cg.program_result.is_ok(), "grant={grant_id}: {r_cg:#?}");
        let grant_rent = lamports(&ctx, grant_pda);
        assert_eq!(lamports(&ctx, owner), before_owner - grant_rent);
        assert_eq!(lamports(&ctx, bogus_treasury), tr_before);
    }

    // Stage an uploading template for negative FinalizeTemplate checks.
    let (staged_tpl, _) = find_template_pda(&creator, 50);
    assert!(ctx
        .process_instruction(&begin_template_instruction_with_flags(
            creator,
            50,
            TEMPLATE_FLAG_IMMUTABLE,
            payload.len() as u32,
            hash,
        ))
        .program_result
        .is_ok());
    assert!(ctx
        .process_instruction(&write_template_chunk_instruction(
            creator,
            staged_tpl,
            0,
            &payload
        ))
        .program_result
        .is_ok());

    // 4. Omitting `fee_config` fails with NotEnoughAccountKeys on all 3 creation instructions;
    //    passing extra accounts fails with InvalidAccountRange (6012).
    {
        let mut create_short = create_template_with_fee_ix(
            creator,
            60,
            TEMPLATE_FLAG_IMMUTABLE,
            &payload,
            None,
        );
        create_short.accounts.pop();
        assert_eq!(
            program_error(&ctx.process_instruction(&create_short)),
            Some(ProgramError::NotEnoughAccountKeys)
        );
        let mut create_long = create_template_with_fee_ix(
            creator,
            60,
            TEMPLATE_FLAG_IMMUTABLE,
            &payload,
            Some(bogus_treasury),
        );
        create_long
            .accounts
            .push(AccountMeta::new_readonly(Pubkey::new_unique(), false));
        assert_eq!(
            decode_kind(&ctx.process_instruction(&create_long)),
            Some(INVALID_ACCOUNT_RANGE)
        );

        let mut fin_short = finalize_template_with_fee_ix(creator, staged_tpl, None);
        fin_short.accounts.pop();
        assert_eq!(
            program_error(&ctx.process_instruction(&fin_short)),
            Some(ProgramError::NotEnoughAccountKeys)
        );
        let mut fin_long =
            finalize_template_with_fee_ix(creator, staged_tpl, Some(bogus_treasury));
        fin_long
            .accounts
            .push(AccountMeta::new_readonly(Pubkey::new_unique(), false));
        assert_eq!(
            decode_kind(&ctx.process_instruction(&fin_long)),
            Some(INVALID_ACCOUNT_RANGE)
        );

        let (mut cg_short, _, _, _) =
            create_grant_with_fee_ix(owner, owner, tpl1, 0, 50, delegate, None);
        cg_short.accounts.pop();
        assert_eq!(
            program_error(&ctx.process_instruction(&cg_short)),
            Some(ProgramError::NotEnoughAccountKeys)
        );
        let (mut cg_long, _, _, _) = create_grant_with_fee_ix(
            owner,
            owner,
            tpl1,
            0,
            50,
            delegate,
            Some(bogus_treasury),
        );
        cg_long
            .accounts
            .push(AccountMeta::new_readonly(Pubkey::new_unique(), false));
        assert_eq!(
            decode_kind(&ctx.process_instruction(&cg_long)),
            Some(INVALID_ACCOUNT_RANGE)
        );
    }

    // 5. Wrong `fee_config` PDA fails closed with InvalidFeeConfig (6052) on all 3 instructions.
    {
        let mut c_ix = create_template_with_fee_ix(
            creator,
            61,
            TEMPLATE_FLAG_IMMUTABLE,
            &payload,
            None,
        );
        c_ix.accounts[3] = AccountMeta::new_readonly(wrong_fee_config, false);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&c_ix)),
            Some(INVALID_FEE_CONFIG)
        );

        let mut f_ix = finalize_template_with_fee_ix(creator, staged_tpl, None);
        f_ix.accounts[3] = AccountMeta::new_readonly(wrong_fee_config, false);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&f_ix)),
            Some(INVALID_FEE_CONFIG)
        );

        let (mut g_ix, _, _, _) =
            create_grant_with_fee_ix(owner, owner, tpl1, 0, 61, delegate, None);
        g_ix.accounts[5] = AccountMeta::new_readonly(wrong_fee_config, false);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&g_ix)),
            Some(INVALID_FEE_CONFIG)
        );
    }

    // 6. Canonical `fee_config` PDA with invalid owner, System-owned non-empty data, or corrupt
    //    Ballista-owned data fails closed with InvalidFeeConfig (6052) on all 3 instructions.
    let valid_hdr = FeeConfigHeader::new(
        fee_bump,
        [0x11; 32],
        bogus_treasury.to_bytes(),
        DEFAULT_TEMPLATE_FEE_LAMPORTS,
        DEFAULT_GRANT_FEE_LAMPORTS,
    )
    .expect("valid header")
    .as_bytes()
    .to_vec();

    let mut bad_disc = valid_hdr.clone();
    bad_disc[0] = 1;
    let mut bad_ver = valid_hdr.clone();
    bad_ver[1] = 2;
    let mut bad_bump = valid_hdr.clone();
    bad_bump[2] = fee_bump.wrapping_sub(1);
    let mut bad_flags = valid_hdr.clone();
    bad_flags[3] = 1;
    let mut bad_reserved = valid_hdr.clone();
    bad_reserved[4] = 1;
    let mut bad_zero_tr = valid_hdr.clone();
    bad_zero_tr[40..72].fill(0);
    let mut bad_over_cap = valid_hdr.clone();
    bad_over_cap[72..80].copy_from_slice(&(MAX_TEMPLATE_FEE_LAMPORTS + 1).to_le_bytes());
    let mut long_hdr = valid_hdr.clone();
    long_hdr.push(0);

    let corrupt_accounts: Vec<(&str, Account)> = vec![
        ("wrong owner (Token)", Account::new(1_000_000, 0, &token::ID)),
        (
            "System-owned data_len > 0 (4 B)",
            Account {
                lamports: 1_000_000,
                data: vec![0u8; 4],
                owner: system_program::id(),
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "System-owned 88 B valid-looking header",
            Account {
                lamports: 1_000_000,
                data: valid_hdr.clone(),
                owner: system_program::id(),
                executable: false,
                rent_epoch: 0,
            },
        ),
        ("Ballista-owned 0 B", Account::new(1_000_000, 0, &ID)),
        (
            "Ballista-owned 87 B short",
            Account {
                lamports: 1_000_000,
                data: valid_hdr[..87].to_vec(),
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "Ballista-owned 89 B long",
            Account {
                lamports: 1_000_000,
                data: long_hdr,
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "Ballista-owned wrong disc",
            Account {
                lamports: 1_000_000,
                data: bad_disc,
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "Ballista-owned wrong version",
            Account {
                lamports: 1_000_000,
                data: bad_ver,
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "Ballista-owned wrong bump",
            Account {
                lamports: 1_000_000,
                data: bad_bump,
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "Ballista-owned non-zero flags",
            Account {
                lamports: 1_000_000,
                data: bad_flags,
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "Ballista-owned non-zero reserved",
            Account {
                lamports: 1_000_000,
                data: bad_reserved,
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "Ballista-owned zero treasury",
            Account {
                lamports: 1_000_000,
                data: bad_zero_tr,
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
        (
            "Ballista-owned over-cap fee",
            Account {
                lamports: 1_000_000,
                data: bad_over_cap,
                owner: ID,
                executable: false,
                rent_epoch: 0,
            },
        ),
    ];

    let create_ix = create_template_with_fee_ix(
        creator,
        70,
        TEMPLATE_FLAG_IMMUTABLE,
        &payload,
        Some(bogus_treasury),
    );
    let finalize_ix = finalize_template_with_fee_ix(creator, staged_tpl, Some(bogus_treasury));
    let (grant_ix, _, _, _) = create_grant_with_fee_ix(
        owner,
        owner,
        tpl1,
        0,
        70,
        delegate,
        Some(bogus_treasury),
    );

    for (label, acct) in corrupt_accounts {
        ctx.account_store
            .borrow_mut()
            .insert(fee_config, acct.clone());
        assert_eq!(
            decode_kind(&ctx.process_instruction(&create_ix)),
            Some(INVALID_FEE_CONFIG),
            "CreateTemplate on {label}"
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&finalize_ix)),
            Some(INVALID_FEE_CONFIG),
            "FinalizeTemplate on {label}"
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&grant_ix)),
            Some(INVALID_FEE_CONFIG),
            "CreateGrant on {label}"
        );
    }
}

// =========================================================================
// 2. InitFeeConfig (14): Security, Pre-funding, Refinement B, Genesis Freeze
// =========================================================================

#[test]
fn init_fee_config_security_prefunding_refinement_b_and_genesis_freeze() {
    let upgrade_authority = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let config_authority = Pubkey::new_unique();
    let treasury = Pubkey::new_unique();
    let stranger = Pubkey::new_unique();
    let (program_data, _) = find_program_data_pda();
    let (fee_config, fee_bump) = find_fee_config_pda();

    let fresh_ctx = |prefund_lamports: u64| {
        let mut accounts = funded_accounts([upgrade_authority, payer, stranger], 20_000_000_000);
        accounts.insert(program_data, program_data_account(Some(upgrade_authority)));
        if prefund_lamports > 0 {
            accounts.insert(
                fee_config,
                Account::new(prefund_lamports, 0, &system_program::id()),
            );
        }
        context(accounts)
    };

    // A. Negative validation matrix on fresh uninitialized context.
    {
        let ctx = fresh_ctx(0);
        let valid = init_fee_config_ix(
            upgrade_authority,
            payer,
            0,
            config_authority,
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );

        // Account counts & system_program checks.
        let mut too_few = valid.clone();
        too_few.accounts.pop();
        assert_eq!(
            program_error(&ctx.process_instruction(&too_few)),
            Some(ProgramError::NotEnoughAccountKeys)
        );
        let mut too_many = valid.clone();
        too_many
            .accounts
            .push(AccountMeta::new_readonly(Pubkey::new_unique(), false));
        assert_eq!(
            decode_kind(&ctx.process_instruction(&too_many)),
            Some(INVALID_ACCOUNT_RANGE)
        );
        let mut bad_sys = valid.clone();
        bad_sys.accounts[4] = AccountMeta::new_readonly(token::ID, false);
        assert_eq!(
            program_error(&ctx.process_instruction(&bad_sys)),
            Some(ProgramError::IncorrectProgramId)
        );

        // Missing signer & writability checks.
        let mut ns_auth = valid.clone();
        ns_auth.accounts[0].is_signer = false;
        assert_eq!(
            program_error(&ctx.process_instruction(&ns_auth)),
            Some(ProgramError::MissingRequiredSignature)
        );
        let mut ns_payer = valid.clone();
        ns_payer.accounts[1].is_signer = false;
        assert_eq!(
            program_error(&ctx.process_instruction(&ns_payer)),
            Some(ProgramError::MissingRequiredSignature)
        );
        let mut ro_payer = valid.clone();
        ro_payer.accounts[1].is_writable = false;
        assert_eq!(
            decode_kind(&ctx.process_instruction(&ro_payer)),
            Some(ACCOUNT_NOT_WRITABLE)
        );
        let mut ro_fc = valid.clone();
        ro_fc.accounts[3].is_writable = false;
        assert_eq!(
            decode_kind(&ctx.process_instruction(&ro_fc)),
            Some(ACCOUNT_NOT_WRITABLE)
        );

        // Wrong program_data PDA.
        let fake_pd = Pubkey::new_unique();
        ctx.account_store
            .borrow_mut()
            .insert(fake_pd, program_data_account(Some(upgrade_authority)));
        let mut bad_pd_addr = valid.clone();
        bad_pd_addr.accounts[2] = AccountMeta::new_readonly(fake_pd, false);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&bad_pd_addr)),
            Some(INVALID_FEE_AUTHORITY)
        );

        // Wrong program_data owner.
        let mut wrong_owner_pd = program_data_account(Some(upgrade_authority));
        wrong_owner_pd.owner = system_program::id();
        ctx.account_store
            .borrow_mut()
            .insert(program_data, wrong_owner_pd);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&valid)),
            Some(INVALID_FEE_AUTHORITY)
        );

        // program_data < 45 B (44 B).
        let mut short_pd = program_data_account(Some(upgrade_authority));
        short_pd.data.truncate(44);
        ctx.account_store.borrow_mut().insert(program_data, short_pd);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&valid)),
            Some(INVALID_FEE_AUTHORITY)
        );

        // program_data disc != 3 (e.g. disc = 2 Program state).
        let mut bad_disc_pd = program_data_account(Some(upgrade_authority));
        bad_disc_pd.data[0..4].copy_from_slice(&2u32.to_le_bytes());
        ctx.account_store
            .borrow_mut()
            .insert(program_data, bad_disc_pd);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&valid)),
            Some(INVALID_FEE_AUTHORITY)
        );

        // program_data Option::None (immutable program) and corrupt tag 2.
        ctx.account_store
            .borrow_mut()
            .insert(program_data, program_data_account(None));
        assert_eq!(
            decode_kind(&ctx.process_instruction(&valid)),
            Some(INVALID_FEE_AUTHORITY)
        );
        let mut tag2_pd = program_data_account(Some(upgrade_authority));
        tag2_pd.data[12] = 2;
        ctx.account_store.borrow_mut().insert(program_data, tag2_pd);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&valid)),
            Some(INVALID_FEE_AUTHORITY)
        );

        // Restore valid program_data and test wrong upgrade_authority signer.
        ctx.account_store
            .borrow_mut()
            .insert(program_data, program_data_account(Some(upgrade_authority)));
        let wrong_signer_ix = init_fee_config_ix(
            stranger,
            payer,
            0,
            config_authority,
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&wrong_signer_ix)),
            Some(INVALID_FEE_AUTHORITY)
        );

        // Wrong fee_config PDA, System-owned non-empty, wrong owner, fee_config == payer.
        let mut bad_fc_pda = valid.clone();
        bad_fc_pda.accounts[3] = AccountMeta::new(Pubkey::new_unique(), false);
        assert_eq!(
            decode_kind(&ctx.process_instruction(&bad_fc_pda)),
            Some(INVALID_FEE_CONFIG)
        );
        ctx.account_store.borrow_mut().insert(
            fee_config,
            Account {
                lamports: 1_000,
                data: vec![1, 2, 3],
                owner: system_program::id(),
                executable: false,
                rent_epoch: 0,
            },
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&valid)),
            Some(INVALID_FEE_CONFIG)
        );
        ctx.account_store
            .borrow_mut()
            .insert(fee_config, Account::new(1_000, 0, &token::ID));
        assert_eq!(
            decode_kind(&ctx.process_instruction(&valid)),
            Some(INVALID_FEE_CONFIG)
        );
        ctx.account_store
            .borrow_mut()
            .insert(fee_config, Account::new(0, 0, &system_program::id()));

        // Freeze-flag mismatch (both directions) & unknown flags -> InvalidInstructionData (6000).
        assert_eq!(
            decode_kind(&ctx.process_instruction(&init_fee_config_ix(
                upgrade_authority,
                payer,
                0,
                Pubkey::default(),
                treasury,
                0,
                0,
            ))),
            Some(INVALID_INSTRUCTION_DATA)
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&init_fee_config_ix(
                upgrade_authority,
                payer,
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                config_authority,
                treasury,
                0,
                0,
            ))),
            Some(INVALID_INSTRUCTION_DATA)
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&init_fee_config_ix(
                upgrade_authority,
                payer,
                0x02,
                config_authority,
                treasury,
                0,
                0,
            ))),
            Some(INVALID_INSTRUCTION_DATA)
        );

        // Refinement B: authority == fee_config || authority == crate::ID -> InvalidFeeAuthority (6054).
        assert_eq!(
            decode_kind(&ctx.process_instruction(&init_fee_config_ix(
                upgrade_authority,
                payer,
                0,
                fee_config,
                treasury,
                0,
                0,
            ))),
            Some(INVALID_FEE_AUTHORITY)
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&init_fee_config_ix(
                upgrade_authority,
                payer,
                0,
                ID,
                treasury,
                0,
                0,
            ))),
            Some(INVALID_FEE_AUTHORITY)
        );

        // Over-cap fees -> FeeExceedsCap (6056).
        assert_eq!(
            decode_kind(&ctx.process_instruction(&init_fee_config_ix(
                upgrade_authority,
                payer,
                0,
                config_authority,
                treasury,
                MAX_TEMPLATE_FEE_LAMPORTS + 1,
                0,
            ))),
            Some(FEE_EXCEEDS_CAP)
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&init_fee_config_ix(
                upgrade_authority,
                payer,
                0,
                config_authority,
                treasury,
                0,
                MAX_GRANT_FEE_LAMPORTS + 1,
            ))),
            Some(FEE_EXCEEDS_CAP)
        );

        // Invalid treasury ([0; 32], fee_config, ID) -> InvalidFeeTreasury (6057).
        for bad_tr in [Pubkey::default(), fee_config, ID] {
            assert_eq!(
                decode_kind(&ctx.process_instruction(&init_fee_config_ix(
                    upgrade_authority,
                    payer,
                    0,
                    config_authority,
                    bad_tr,
                    0,
                    0,
                ))),
                Some(INVALID_FEE_TREASURY),
                "bad treasury {bad_tr}"
            );
        }
    }

    // B. Separate upgrade_authority (readonly signer) vs payer (writable signer), plus second
    //    InitFeeConfig rejection -> FeeConfigAlreadyInitialized (6053).
    {
        let ctx = fresh_ctx(0);
        let required_rent = ctx.mollusk.sysvars.rent.minimum_balance(FEE_CONFIG_ACCOUNT_LEN);
        let auth_before = lamports(&ctx, upgrade_authority);
        let payer_before = lamports(&ctx, payer);

        let ix = init_fee_config_ix(
            upgrade_authority,
            payer,
            0,
            config_authority,
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );
        let res = ctx.process_instruction(&ix);
        assert!(res.program_result.is_ok(), "{res:#?}");
        assert_eq!(lamports(&ctx, upgrade_authority), auth_before);
        assert_eq!(lamports(&ctx, payer), payer_before - required_rent);
        assert_eq!(lamports(&ctx, fee_config), required_rent);
        {
            let store = ctx.account_store.borrow();
            let acct = &store[&fee_config];
            assert_eq!(acct.owner, ID);
            assert_eq!(acct.data.len(), FEE_CONFIG_ACCOUNT_LEN);
            let parsed = FeeConfigAccount::parse(&acct.data).expect("valid FeeConfig");
            assert_eq!(parsed.header().bump(), fee_bump);
            assert_eq!(parsed.header().authority(), config_authority.as_ref());
            assert_eq!(parsed.header().treasury(), treasury.as_ref());
            assert_eq!(
                parsed.header().template_fee_lamports(),
                DEFAULT_TEMPLATE_FEE_LAMPORTS
            );
            assert_eq!(
                parsed.header().grant_fee_lamports(),
                DEFAULT_GRANT_FEE_LAMPORTS
            );
            assert!(!parsed.header().is_frozen());
        }

        // Second init rejected with FeeConfigAlreadyInitialized (6053).
        let second = ctx.process_instruction(&ix);
        assert_eq!(
            decode_kind(&second),
            Some(FEE_CONFIG_ALREADY_INITIALIZED),
            "{second:#?}"
        );
    }

    // C. Single-wallet upgrade_authority == payer.
    {
        let ctx = fresh_ctx(0);
        let required_rent = ctx.mollusk.sysvars.rent.minimum_balance(FEE_CONFIG_ACCOUNT_LEN);
        let auth_before = lamports(&ctx, upgrade_authority);
        let ix = init_fee_config_ix(
            upgrade_authority,
            upgrade_authority,
            0,
            config_authority,
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );
        let res = ctx.process_instruction(&ix);
        assert!(res.program_result.is_ok(), "{res:#?}");
        assert_eq!(lamports(&ctx, upgrade_authority), auth_before - required_rent);
        assert_eq!(lamports(&ctx, fee_config), required_rent);
    }

    // D. Pre-funded fee_config PDA: 1-lamport dust, exact rent, and 10 SOL over-funding.
    {
        let probe_rent = fresh_ctx(0)
            .mollusk
            .sysvars
            .rent
            .minimum_balance(FEE_CONFIG_ACCOUNT_LEN);
        for (label, prefund, expected_payer_debit, expected_final_balance) in [
            ("1-lamport dust", 1u64, probe_rent - 1, probe_rent),
            ("exact rent", probe_rent, 0, probe_rent),
            (
                "10 SOL over-funding",
                10_000_000_000,
                0,
                10_000_000_000,
            ),
        ] {
            let ctx = fresh_ctx(prefund);
            let payer_before = lamports(&ctx, payer);
            let res = ctx.process_instruction(&init_fee_config_ix(
                upgrade_authority,
                payer,
                0,
                config_authority,
                treasury,
                DEFAULT_TEMPLATE_FEE_LAMPORTS,
                DEFAULT_GRANT_FEE_LAMPORTS,
            ));
            assert!(res.program_result.is_ok(), "{label}: {res:#?}");
            assert_eq!(
                lamports(&ctx, payer),
                payer_before - expected_payer_debit,
                "{label}: payer debit"
            );
            assert_eq!(
                lamports(&ctx, fee_config),
                expected_final_balance,
                "{label}: final balance"
            );
            let store = ctx.account_store.borrow();
            let parsed = FeeConfigAccount::parse(&store[&fee_config].data).expect("parses");
            assert_eq!(parsed.header().authority(), config_authority.as_ref());
        }
    }

    // E. Genesis freeze (`FEE_UPDATE_FLAG_FREEZE_AUTHORITY` + `[0; 32]`) succeeds and permanently
    //    rejects all future updates with FeeConfigFrozen (6055).
    {
        let ctx = fresh_ctx(0);
        let res = ctx.process_instruction(&init_fee_config_ix(
            upgrade_authority,
            payer,
            FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            Pubkey::default(),
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        ));
        assert!(res.program_result.is_ok(), "{res:#?}");
        {
            let store = ctx.account_store.borrow();
            let parsed = FeeConfigAccount::parse(&store[&fee_config].data).expect("parses");
            assert!(parsed.header().is_frozen());
            assert_eq!(parsed.header().authority(), &[0u8; 32]);
        }
        let upd = ctx.process_instruction(&update_fee_config_ix(
            upgrade_authority,
            0,
            config_authority,
            treasury,
            0,
            0,
        ));
        assert_eq!(decode_kind(&upd), Some(FEE_CONFIG_FROZEN), "{upd:#?}");
    }
}

// =========================================================================
// 3. Live Fee Collection, Chunked Anti-Bypass, Refinement C, Treasury Guards,
//    Self-Pay, and Configured 0-Fee
// =========================================================================

#[test]
fn live_fee_collection_chunked_anti_bypass_refinement_c_treasury_guards_and_self_pay() {
    let upgrade_authority = Pubkey::new_unique();
    let config_authority = Pubkey::new_unique();
    let creator = Pubkey::new_unique();
    let owner = Pubkey::new_unique();
    let relayer = Pubkey::new_unique();
    let delegate = Pubkey::new_unique();
    let treasury = Pubkey::new_unique();
    let wrong_treasury = Pubkey::new_unique();
    let (program_data, _) = find_program_data_pda();

    let mut accounts = funded_accounts(
        [
            upgrade_authority,
            config_authority,
            creator,
            owner,
            relayer,
            treasury,
            wrong_treasury,
        ],
        20_000_000_000,
    );
    accounts.insert(program_data, program_data_account(Some(upgrade_authority)));
    let ctx = context(accounts);

    // Initialize live fees: 10_000_000 template, 2_000_000 grant.
    assert!(ctx
        .process_instruction(&init_fee_config_ix(
            upgrade_authority,
            upgrade_authority,
            0,
            config_authority,
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        ))
        .program_result
        .is_ok());

    let vault_payload = vault_transfer_payload();
    let vault_hash = template_hash(&vault_payload);

    // A. Live CreateTemplate: exact lamport deltas (`creator -= rent + fee`, `treasury += fee`,
    //    `template += rent`).
    let creator_before = lamports(&ctx, creator);
    let tr_before = lamports(&ctx, treasury);
    let r_ct = ctx.process_instruction(&create_template_with_fee_ix(
        creator,
        1,
        TEMPLATE_FLAG_IMMUTABLE,
        &vault_payload,
        Some(treasury),
    ));
    assert!(r_ct.program_result.is_ok(), "{r_ct:#?}");
    let (tpl1, _) = find_template_pda(&creator, 1);
    let tpl_rent = lamports(&ctx, tpl1);
    assert!(tpl_rent > 0);
    assert_eq!(
        lamports(&ctx, creator),
        creator_before - tpl_rent - DEFAULT_TEMPLATE_FEE_LAMPORTS
    );
    assert_eq!(
        lamports(&ctx, treasury),
        tr_before + DEFAULT_TEMPLATE_FEE_LAMPORTS
    );

    // Failed CreateTemplate (verifier error & bad hash) charges 0 fee.
    let c_before_fail = lamports(&ctx, creator);
    let t_before_fail = lamports(&ctx, treasury);
    let bad_ver = ctx.process_instruction(&create_template_with_fee_ix(
        creator,
        2,
        0,
        &unverifiable_payload(),
        Some(treasury),
    ));
    assert!(bad_ver.program_result.is_err());
    assert_eq!(lamports(&ctx, creator), c_before_fail);
    assert_eq!(lamports(&ctx, treasury), t_before_fail);

    let (tpl_bad_hash, _) = find_template_pda(&creator, 3);
    let (fee_config, _) = find_fee_config_pda();
    let bad_hash_ct = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new(creator, true),
            AccountMeta::new(tpl_bad_hash, false),
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new_readonly(fee_config, false),
            AccountMeta::new(treasury, false),
        ],
        data: encode_create_template(3, TEMPLATE_FLAG_IMMUTABLE, &[0xAB; 32], &vault_payload),
    });
    assert_eq!(decode_kind(&bad_hash_ct), Some(HASH_MISMATCH));
    assert_eq!(lamports(&ctx, creator), c_before_fail);
    assert_eq!(lamports(&ctx, treasury), t_before_fail);

    // B. Chunked upload anti-bypass: BeginTemplate (0 fee) -> WriteTemplateChunk (0 fee) ->
    //    FinalizeTemplate (exact 10_000_000 fee), plus Refinement C readonly creator guard!
    let (chunked_tpl, _) = find_template_pda(&creator, 10);
    let c0 = lamports(&ctx, creator);
    let t0 = lamports(&ctx, treasury);
    assert!(ctx
        .process_instruction(&begin_template_instruction_with_flags(
            creator,
            10,
            TEMPLATE_FLAG_IMMUTABLE,
            vault_payload.len() as u32,
            vault_hash,
        ))
        .program_result
        .is_ok());
    let chunked_rent = lamports(&ctx, chunked_tpl);
    assert_eq!(lamports(&ctx, creator), c0 - chunked_rent);
    assert_eq!(lamports(&ctx, treasury), t0);

    let mid = vault_payload.len() / 2;
    assert!(ctx
        .process_instruction(&write_template_chunk_instruction(
            creator,
            chunked_tpl,
            0,
            &vault_payload[..mid],
        ))
        .program_result
        .is_ok());
    // Incomplete FinalizeTemplate -> InvalidChunkOffset (6007) and 0 fee charged.
    let inc_fin = ctx.process_instruction(&finalize_template_with_fee_ix(
        creator,
        chunked_tpl,
        Some(treasury),
    ));
    assert_eq!(decode_kind(&inc_fin), Some(INVALID_CHUNK_OFFSET));
    assert_eq!(lamports(&ctx, treasury), t0);

    assert!(ctx
        .process_instruction(&write_template_chunk_instruction(
            creator,
            chunked_tpl,
            mid as u32,
            &vault_payload[mid..],
        ))
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, creator), c0 - chunked_rent);
    assert_eq!(lamports(&ctx, treasury), t0);

    // Refinement C: FinalizeTemplate with readonly `creator` when fee > 0 and creator != treasury
    // MUST return AccountNotWritable (6033) and charge 0 fee!
    let mut ro_creator_fin = finalize_template_with_fee_ix(creator, chunked_tpl, Some(treasury));
    ro_creator_fin.accounts[0].is_writable = false;
    let r_ro_creator = ctx.process_instruction(&ro_creator_fin);
    assert_eq!(
        decode_kind(&r_ro_creator),
        Some(ACCOUNT_NOT_WRITABLE),
        "Refinement C readonly creator on FinalizeTemplate: {r_ro_creator:#?}"
    );
    assert_eq!(lamports(&ctx, creator), c0 - chunked_rent);
    assert_eq!(lamports(&ctx, treasury), t0);

    // Valid FinalizeTemplate charges exact template_fee_lamports (10_000_000).
    let r_fin = ctx.process_instruction(&finalize_template_with_fee_ix(
        creator,
        chunked_tpl,
        Some(treasury),
    ));
    assert!(r_fin.program_result.is_ok(), "{r_fin:#?}");
    assert_eq!(
        lamports(&ctx, creator),
        c0 - chunked_rent - DEFAULT_TEMPLATE_FEE_LAMPORTS
    );
    assert_eq!(
        lamports(&ctx, treasury),
        t0 + DEFAULT_TEMPLATE_FEE_LAMPORTS
    );
    assert_eq!(lamports(&ctx, chunked_tpl), chunked_rent);

    // C. Failed FinalizeTemplate (bad hash AND verifier error) charges 0 fee, and CancelTemplate
    //    refunds full rent with 0 fee!
    for (id, expected_hash, bad_bytes, expect_hash_err) in [
        (11u16, [0xEE; 32], vault_payload.clone(), true),
        (
            12u16,
            template_hash(&unverifiable_payload()),
            unverifiable_payload(),
            false,
        ),
    ] {
        let (tpl, _) = find_template_pda(&creator, id);
        let c_start = lamports(&ctx, creator);
        let t_start = lamports(&ctx, treasury);
        assert!(ctx
            .process_instruction(&begin_template_instruction(
                creator,
                id,
                bad_bytes.len() as u32,
                expected_hash,
            ))
            .program_result
            .is_ok());
        assert!(ctx
            .process_instruction(&write_template_chunk_instruction(creator, tpl, 0, &bad_bytes))
            .program_result
            .is_ok());
        let fin_fail = ctx.process_instruction(&finalize_template_with_fee_ix(
            creator,
            tpl,
            Some(treasury),
        ));
        if expect_hash_err {
            assert_eq!(decode_kind(&fin_fail), Some(HASH_MISMATCH));
        } else {
            let kind = decode_kind(&fin_fail).expect("verifier error kind");
            assert!((6100..=6138).contains(&kind), "got verifier kind {kind}");
        }
        // Treasury strictly unchanged on failed finalize!
        assert_eq!(lamports(&ctx, treasury), t_start);

        // CancelTemplate refunds 100% of rent with 0 fee!
        let r_cancel = ctx.process_instruction(&cancel_template_instruction(creator, tpl));
        assert!(r_cancel.program_result.is_ok(), "{r_cancel:#?}");
        assert_eq!(lamports(&ctx, creator), c_start);
        assert_eq!(lamports(&ctx, treasury), t_start);
        assert_eq!(lamports(&ctx, tpl), 0);
    }

    // D. Live CreateGrant (2_000_000): both owner == payer and Squads-style owner != payer.
    {
        let o_before = lamports(&ctx, owner);
        let t_before = lamports(&ctx, treasury);
        let (cg1, _, _, g1) =
            create_grant_with_fee_ix(owner, owner, tpl1, 0, 1, delegate, Some(treasury));
        let r_g1 = ctx.process_instruction(&cg1);
        assert!(r_g1.program_result.is_ok(), "{r_g1:#?}");
        let g1_rent = lamports(&ctx, g1);
        assert_eq!(
            lamports(&ctx, owner),
            o_before - g1_rent - DEFAULT_GRANT_FEE_LAMPORTS
        );
        assert_eq!(
            lamports(&ctx, treasury),
            t_before + DEFAULT_GRANT_FEE_LAMPORTS
        );

        // Separate relayer pays rent + grant fee; readonly signer owner pays 0!
        let o_before2 = lamports(&ctx, owner);
        let rel_before = lamports(&ctx, relayer);
        let t_before2 = lamports(&ctx, treasury);
        let (cg2, _, _, g2) =
            create_grant_with_fee_ix(owner, relayer, tpl1, 0, 2, delegate, Some(treasury));
        let r_g2 = ctx.process_instruction(&cg2);
        assert!(r_g2.program_result.is_ok(), "{r_g2:#?}");
        let g2_rent = lamports(&ctx, g2);
        assert_eq!(lamports(&ctx, owner), o_before2);
        assert_eq!(
            lamports(&ctx, relayer),
            rel_before - g2_rent - DEFAULT_GRANT_FEE_LAMPORTS
        );
        assert_eq!(
            lamports(&ctx, treasury),
            t_before2 + DEFAULT_GRANT_FEE_LAMPORTS
        );
    }

    // E. Treasury validation & anti-aliasing guards when fee > 0:
    //    missing -> 6057, wrong -> 6057, readonly -> 6033, Ballista-owned -> 6057, aliased -> 6057.
    let (staged_for_guards, _) = find_template_pda(&creator, 20);
    assert!(ctx
        .process_instruction(&begin_template_instruction_with_flags(
            creator,
            20,
            TEMPLATE_FLAG_IMMUTABLE,
            vault_payload.len() as u32,
            vault_hash,
        ))
        .program_result
        .is_ok());
    assert!(ctx
        .process_instruction(&write_template_chunk_instruction(
            creator,
            staged_for_guards,
            0,
            &vault_payload,
        ))
        .program_result
        .is_ok());

    // Missing treasury -> 6057
    assert_eq!(
        decode_kind(&ctx.process_instruction(&create_template_with_fee_ix(
            creator,
            21,
            TEMPLATE_FLAG_IMMUTABLE,
            &vault_payload,
            None,
        ))),
        Some(INVALID_FEE_TREASURY)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&finalize_template_with_fee_ix(
            creator,
            staged_for_guards,
            None,
        ))),
        Some(INVALID_FEE_TREASURY)
    );
    let (cg_missing_tr, _, _, _) =
        create_grant_with_fee_ix(owner, owner, tpl1, 0, 21, delegate, None);
    assert_eq!(
        decode_kind(&ctx.process_instruction(&cg_missing_tr)),
        Some(INVALID_FEE_TREASURY)
    );

    // Wrong treasury address -> 6057
    assert_eq!(
        decode_kind(&ctx.process_instruction(&create_template_with_fee_ix(
            creator,
            21,
            TEMPLATE_FLAG_IMMUTABLE,
            &vault_payload,
            Some(wrong_treasury),
        ))),
        Some(INVALID_FEE_TREASURY)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&finalize_template_with_fee_ix(
            creator,
            staged_for_guards,
            Some(wrong_treasury),
        ))),
        Some(INVALID_FEE_TREASURY)
    );
    let (cg_wrong_tr, _, _, _) =
        create_grant_with_fee_ix(owner, owner, tpl1, 0, 21, delegate, Some(wrong_treasury));
    assert_eq!(
        decode_kind(&ctx.process_instruction(&cg_wrong_tr)),
        Some(INVALID_FEE_TREASURY)
    );

    // Readonly treasury -> AccountNotWritable (6033)
    {
        let mut ct_ro = create_template_with_fee_ix(
            creator,
            21,
            TEMPLATE_FLAG_IMMUTABLE,
            &vault_payload,
            Some(treasury),
        );
        ct_ro.accounts[4].is_writable = false;
        assert_eq!(
            decode_kind(&ctx.process_instruction(&ct_ro)),
            Some(ACCOUNT_NOT_WRITABLE)
        );

        let mut ft_ro = finalize_template_with_fee_ix(creator, staged_for_guards, Some(treasury));
        ft_ro.accounts[4].is_writable = false;
        assert_eq!(
            decode_kind(&ctx.process_instruction(&ft_ro)),
            Some(ACCOUNT_NOT_WRITABLE)
        );

        let (mut cg_ro, _, _, _) =
            create_grant_with_fee_ix(owner, owner, tpl1, 0, 21, delegate, Some(treasury));
        cg_ro.accounts[6].is_writable = false;
        assert_eq!(
            decode_kind(&ctx.process_instruction(&cg_ro)),
            Some(ACCOUNT_NOT_WRITABLE)
        );
    }

    // Ballista-owned treasury (config points to existing Ballista template `tpl1`) -> 6057.
    assert!(ctx
        .process_instruction(&update_fee_config_ix(
            config_authority,
            0,
            config_authority,
            tpl1,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        ))
        .program_result
        .is_ok());
    assert_eq!(
        decode_kind(&ctx.process_instruction(&create_template_with_fee_ix(
            creator,
            22,
            0,
            &trivial_payload(),
            Some(tpl1),
        ))),
        Some(INVALID_FEE_TREASURY)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&finalize_template_with_fee_ix(
            creator,
            staged_for_guards,
            Some(tpl1),
        ))),
        Some(INVALID_FEE_TREASURY)
    );
    let (cg_ballista_tr, _, _, _) =
        create_grant_with_fee_ix(owner, owner, tpl1, 0, 22, delegate, Some(tpl1));
    assert_eq!(
        decode_kind(&ctx.process_instruction(&cg_ballista_tr)),
        Some(INVALID_FEE_TREASURY)
    );

    // Forbidden account aliasing (even when the aliased target is System-owned!):
    // 1. CreateTemplate: treasury == new template PDA -> 6057
    let (alias_ct_pda, _) = find_template_pda(&creator, 23);
    assert!(ctx
        .process_instruction(&update_fee_config_ix(
            config_authority,
            0,
            config_authority,
            alias_ct_pda,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        ))
        .program_result
        .is_ok());
    assert_eq!(
        decode_kind(&ctx.process_instruction(&create_template_with_fee_ix(
            creator,
            23,
            0,
            &trivial_payload(),
            Some(alias_ct_pda),
        ))),
        Some(INVALID_FEE_TREASURY)
    );
    // 2. FinalizeTemplate: treasury == template PDA -> 6057
    assert!(ctx
        .process_instruction(&update_fee_config_ix(
            config_authority,
            0,
            config_authority,
            staged_for_guards,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        ))
        .program_result
        .is_ok());
    assert_eq!(
        decode_kind(&ctx.process_instruction(&finalize_template_with_fee_ix(
            creator,
            staged_for_guards,
            Some(staged_for_guards),
        ))),
        Some(INVALID_FEE_TREASURY)
    );
    // 3. CreateGrant: treasury == grant_pda AND treasury == vault_pda -> 6057!
    let (vault_alias, _) = find_vault_pda(&owner, &tpl1, 9);
    let (grant_alias, _) = find_grant_pda(&vault_alias, 9);
    for (alias_label, alias_addr) in [("grant_pda", grant_alias), ("vault_pda", vault_alias)] {
        assert!(ctx
            .process_instruction(&update_fee_config_ix(
                config_authority,
                0,
                config_authority,
                alias_addr,
                DEFAULT_TEMPLATE_FEE_LAMPORTS,
                DEFAULT_GRANT_FEE_LAMPORTS,
            ))
            .program_result
            .is_ok());
        let (cg_alias, _, _, _) =
            create_grant_with_fee_ix(owner, owner, tpl1, 9, 9, delegate, Some(alias_addr));
        assert_eq!(
            decode_kind(&ctx.process_instruction(&cg_alias)),
            Some(INVALID_FEE_TREASURY),
            "CreateGrant treasury aliasing {alias_label}"
        );
    }

    // F. Self-payment (`payer == treasury`): succeeds cleanly with net 0 fee transfer!
    assert!(ctx
        .process_instruction(&update_fee_config_ix(
            config_authority,
            0,
            config_authority,
            creator,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        ))
        .program_result
        .is_ok());
    {
        // Self-pay CreateTemplate: only exact rent deducted (0 fee transfer).
        let c_before = lamports(&ctx, creator);
        let r = ctx.process_instruction(&create_template_with_fee_ix(
            creator,
            30,
            TEMPLATE_FLAG_IMMUTABLE,
            &vault_payload,
            Some(creator),
        ));
        assert!(r.program_result.is_ok(), "{r:#?}");
        let (tpl30, _) = find_template_pda(&creator, 30);
        let rent30 = lamports(&ctx, tpl30);
        assert_eq!(lamports(&ctx, creator), c_before - rent30);

        // Self-pay FinalizeTemplate: exact 0 lamports moved (skips redundant System::Transfer).
        let c_before_fin = lamports(&ctx, creator);
        let r_fin = ctx.process_instruction(&finalize_template_with_fee_ix(
            creator,
            staged_for_guards,
            Some(creator),
        ));
        assert!(r_fin.program_result.is_ok(), "{r_fin:#?}");
        assert_eq!(lamports(&ctx, creator), c_before_fin);

        // Self-pay CreateGrant (payer == treasury == creator): only exact grant rent deducted.
        let c_before_cg = lamports(&ctx, creator);
        let (cg_self, _, _, g_self) =
            create_grant_with_fee_ix(owner, creator, tpl1, 0, 30, delegate, Some(creator));
        let r_cg = ctx.process_instruction(&cg_self);
        assert!(r_cg.program_result.is_ok(), "{r_cg:#?}");
        let g_rent = lamports(&ctx, g_self);
        assert_eq!(lamports(&ctx, creator), c_before_cg - g_rent);
    }

    // G. Configured 0-fee: after setting fees = (0, 0), all 3 creation instructions succeed both
    //    with and without treasury (0 fee moved).
    assert!(ctx
        .process_instruction(&update_fee_config_ix(
            config_authority,
            0,
            config_authority,
            treasury,
            0,
            0,
        ))
        .program_result
        .is_ok());
    {
        let c_before = lamports(&ctx, creator);
        let t_before = lamports(&ctx, treasury);
        assert!(ctx
            .process_instruction(&create_template_with_fee_ix(
                creator,
                40,
                0,
                &trivial_payload(),
                None,
            ))
            .program_result
            .is_ok());
        let (tpl40, _) = find_template_pda(&creator, 40);
        assert_eq!(lamports(&ctx, creator), c_before - lamports(&ctx, tpl40));
        assert_eq!(lamports(&ctx, treasury), t_before);

        let (tpl41, _) = find_template_pda(&creator, 41);
        let triv = trivial_payload();
        assert!(ctx
            .process_instruction(&begin_template_instruction(
                creator,
                41,
                triv.len() as u32,
                template_hash(&triv),
            ))
            .program_result
            .is_ok());
        assert!(ctx
            .process_instruction(&write_template_chunk_instruction(creator, tpl41, 0, &triv))
            .program_result
            .is_ok());
        let c_before_fin = lamports(&ctx, creator);
        assert!(ctx
            .process_instruction(&finalize_template_with_fee_ix(creator, tpl41, None))
            .program_result
            .is_ok());
        assert_eq!(lamports(&ctx, creator), c_before_fin);
        assert_eq!(lamports(&ctx, treasury), t_before);

        let o_before = lamports(&ctx, owner);
        let (cg0, _, _, g0) = create_grant_with_fee_ix(owner, owner, tpl1, 0, 40, delegate, None);
        assert!(ctx.process_instruction(&cg0).program_result.is_ok());
        assert_eq!(lamports(&ctx, owner), o_before - lamports(&ctx, g0));
        assert_eq!(lamports(&ctx, treasury), t_before);
    }
}

// =========================================================================
// 4. All 11 Permanently Free Instructions Charge 0 Fee Even at MAX Caps
// =========================================================================

#[test]
fn all_eleven_free_instructions_charge_zero_fee_at_max_fees() {
    let upgrade_authority = Pubkey::new_unique();
    let config_authority = Pubkey::new_unique();
    let creator = Pubkey::new_unique();
    let owner = Pubkey::new_unique();
    let runner = Pubkey::new_unique();
    let recipient = Pubkey::new_unique();
    let delegate = Pubkey::new_unique();
    let treasury = Pubkey::new_unique();
    let (program_data, _) = find_program_data_pda();

    let mut accounts = funded_accounts(
        [
            upgrade_authority,
            config_authority,
            creator,
            owner,
            runner,
            recipient,
            delegate,
            treasury,
        ],
        20_000_000_000,
    );
    accounts.insert(program_data, program_data_account(Some(upgrade_authority)));
    let ctx = context(accounts);

    // Activate MAXIMUM protocol fees (100_000_000 template, 20_000_000 grant).
    assert!(ctx
        .process_instruction(&init_fee_config_ix(
            upgrade_authority,
            upgrade_authority,
            0,
            config_authority,
            treasury,
            MAX_TEMPLATE_FEE_LAMPORTS,
            MAX_GRANT_FEE_LAMPORTS,
        ))
        .program_result
        .is_ok());

    let transfer_payload = system_transfer_template(None, false);
    let transfer_hash = template_hash(&transfer_payload);
    let vault_payload = vault_transfer_payload();

    // Setup templates & grant (paying max creation fees).
    assert!(ctx
        .process_instruction(&create_template_with_fee_ix(
            creator,
            1,
            0,
            &transfer_payload,
            Some(treasury),
        ))
        .program_result
        .is_ok());
    let (closable_tpl, _) = find_template_pda(&creator, 1);

    assert!(ctx
        .process_instruction(&create_template_with_fee_ix(
            creator,
            2,
            TEMPLATE_FLAG_IMMUTABLE,
            &vault_payload,
            Some(treasury),
        ))
        .program_result
        .is_ok());
    let (vault_tpl, _) = find_template_pda(&creator, 2);

    let (cg_ix, vault_pda, vault_bump, grant_pda) =
        create_grant_with_fee_ix(owner, owner, vault_tpl, 0, 1, delegate, Some(treasury));
    assert!(ctx.process_instruction(&cg_ix).program_result.is_ok());
    ctx.account_store.borrow_mut().insert(
        vault_pda,
        Account::new(1_000_000_000, 0, &system_program::id()),
    );

    // Record treasury baseline; EVERY ONE of the 11 free instructions below MUST leave treasury
    // completely unchanged and deduct 0 protocol fee!
    let treasury_baseline = lamports(&ctx, treasury);
    let transfer_amt = 10_000u64;
    let transfer_metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(runner, true),
        AccountMeta::new(recipient, false),
    ];

    // 1. Run (6)
    let r_before = lamports(&ctx, runner);
    let rec_before = lamports(&ctx, recipient);
    assert!(ctx
        .process_instruction(&run_instruction(
            closable_tpl,
            transfer_metas.clone(),
            &transfer_amt.to_le_bytes(),
        ))
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, runner), r_before - transfer_amt);
    assert_eq!(lamports(&ctx, recipient), rec_before + transfer_amt);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    // 2. RunChecked (7)
    let r_before = lamports(&ctx, runner);
    assert!(ctx
        .process_instruction(&run_checked_instruction(
            closable_tpl,
            transfer_hash,
            CAP_ALL_PROGRAMS_PINNED,
            transfer_metas.clone(),
            &transfer_amt.to_le_bytes(),
        ))
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, runner), r_before - transfer_amt);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    // 3. RunInline (8)
    let r_before = lamports(&ctx, runner);
    assert!(ctx
        .process_instruction(&run_inline_instruction(
            &transfer_payload,
            transfer_metas,
            &transfer_amt.to_le_bytes(),
        ))
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, runner), r_before - transfer_amt);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    // 4. RunAsGrant (12)
    let v_before = lamports(&ctx, vault_pda);
    let d_before = lamports(&ctx, delegate);
    let run_grant_ix = Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(vault_tpl, false),
            AccountMeta::new(grant_pda, false),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new_readonly(delegate, true),
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new(recipient, false),
        ],
        data: encode_run_as_grant(RunFlags::NONE, &[], &transfer_amt.to_le_bytes()),
    };
    let r_rag = ctx.process_instruction(&run_grant_ix);
    assert!(r_rag.program_result.is_ok(), "{r_rag:#?}");
    assert_eq!(lamports(&ctx, vault_pda), v_before - transfer_amt);
    assert_eq!(lamports(&ctx, delegate), d_before);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    // 5. VaultOwnerInvoke (13)
    let v_before = lamports(&ctx, vault_pda);
    let o_before = lamports(&ctx, owner);
    let mut sys_transfer_data = 2u32.to_le_bytes().to_vec();
    sys_transfer_data.extend_from_slice(&transfer_amt.to_le_bytes());
    let voi_ix = Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new(recipient, false),
        ],
        data: encode_vault_owner_invoke(
            &vault_tpl.to_bytes(),
            0,
            vault_bump,
            None,
            &sys_transfer_data,
        ),
    };
    let r_voi = ctx.process_instruction(&voi_ix);
    assert!(r_voi.program_result.is_ok(), "{r_voi:#?}");
    assert_eq!(lamports(&ctx, vault_pda), v_before - transfer_amt);
    assert_eq!(lamports(&ctx, owner), o_before);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    // 6. RevokeGrant (10)
    let o_before = lamports(&ctx, owner);
    assert!(ctx
        .process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(owner, true),
                AccountMeta::new(grant_pda, false),
            ],
            data: encode_revoke_grant(),
        })
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, owner), o_before);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    // 7. CloseGrant (11)
    let grant_rent = lamports(&ctx, grant_pda);
    let o_before = lamports(&ctx, owner);
    assert!(ctx
        .process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(owner, true),
                AccountMeta::new(grant_pda, false),
                AccountMeta::new(owner, false),
            ],
            data: encode_close_grant(),
        })
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, owner), o_before + grant_rent);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    // 8. CloseTemplate (5)
    let tpl_rent = lamports(&ctx, closable_tpl);
    let c_before = lamports(&ctx, creator);
    assert!(ctx
        .process_instruction(&close_template_instruction(creator, closable_tpl))
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, creator), c_before + tpl_rent);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    // 9. BeginTemplate (1), 10. WriteTemplateChunk (2), 11. CancelTemplate (4)
    let (staged, _) = find_template_pda(&creator, 99);
    let c_before = lamports(&ctx, creator);
    assert!(ctx
        .process_instruction(&begin_template_instruction(
            creator,
            99,
            transfer_payload.len() as u32,
            transfer_hash,
        ))
        .program_result
        .is_ok());
    let staged_rent = lamports(&ctx, staged);
    assert_eq!(lamports(&ctx, creator), c_before - staged_rent);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    assert!(ctx
        .process_instruction(&write_template_chunk_instruction(
            creator,
            staged,
            0,
            &transfer_payload,
        ))
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, creator), c_before - staged_rent);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);

    assert!(ctx
        .process_instruction(&cancel_template_instruction(creator, staged))
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, creator), c_before);
    assert_eq!(lamports(&ctx, treasury), treasury_baseline);
}

// =========================================================================
// 5. UpdateFeeConfig (15): Rotation, Caps, Refinement B, Irreversible Freeze,
//    and Non-Closability of the Singleton FeeConfig PDA
// =========================================================================

#[test]
fn update_fee_config_rotation_caps_refinement_b_freeze_and_non_closability() {
    let upgrade_authority = Pubkey::new_unique();
    let auth1 = Pubkey::new_unique();
    let auth2 = Pubkey::new_unique();
    let stranger = Pubkey::new_unique();
    let tr1 = Pubkey::new_unique();
    let tr2 = Pubkey::new_unique();
    let tr3 = Pubkey::new_unique();
    let (program_data, _) = find_program_data_pda();
    let (fee_config, fee_bump) = find_fee_config_pda();

    let mut accounts = funded_accounts(
        [upgrade_authority, auth1, auth2, stranger, tr1, tr2, tr3],
        10_000_000_000,
    );
    accounts.insert(program_data, program_data_account(Some(upgrade_authority)));
    let ctx = context(accounts);

    // UpdateFeeConfig on uninitialized fee_config -> InvalidFeeConfig (6052).
    assert_eq!(
        decode_kind(&ctx.process_instruction(&update_fee_config_ix(
            auth1, 0, auth2, tr2, 0, 0
        ))),
        Some(INVALID_FEE_CONFIG)
    );

    // Initialize FeeConfig.
    assert!(ctx
        .process_instruction(&init_fee_config_ix(
            upgrade_authority,
            upgrade_authority,
            0,
            auth1,
            tr1,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        ))
        .program_result
        .is_ok());

    let valid_rot = update_fee_config_ix(
        auth1,
        0,
        auth2,
        tr2,
        MAX_TEMPLATE_FEE_LAMPORTS,
        MAX_GRANT_FEE_LAMPORTS,
    );

    // Account count / signer / writable / wrong PDA checks.
    let mut short_ix = valid_rot.clone();
    short_ix.accounts.pop();
    assert_eq!(
        program_error(&ctx.process_instruction(&short_ix)),
        Some(ProgramError::NotEnoughAccountKeys)
    );
    let mut long_ix = valid_rot.clone();
    long_ix
        .accounts
        .push(AccountMeta::new_readonly(Pubkey::new_unique(), false));
    assert_eq!(
        decode_kind(&ctx.process_instruction(&long_ix)),
        Some(INVALID_ACCOUNT_RANGE)
    );
    let mut ns_ix = valid_rot.clone();
    ns_ix.accounts[0].is_signer = false;
    assert_eq!(
        program_error(&ctx.process_instruction(&ns_ix)),
        Some(ProgramError::MissingRequiredSignature)
    );
    let mut ro_ix = valid_rot.clone();
    ro_ix.accounts[1].is_writable = false;
    assert_eq!(
        decode_kind(&ctx.process_instruction(&ro_ix)),
        Some(ACCOUNT_NOT_WRITABLE)
    );
    let mut wrong_fc_ix = valid_rot.clone();
    wrong_fc_ix.accounts[1] = AccountMeta::new(Pubkey::new_unique(), false);
    assert_eq!(
        decode_kind(&ctx.process_instruction(&wrong_fc_ix)),
        Some(INVALID_FEE_CONFIG)
    );

    // Unauthorized signer -> InvalidFeeAuthority (6054).
    assert_eq!(
        decode_kind(&ctx.process_instruction(&update_fee_config_ix(
            stranger, 0, auth2, tr2, 0, 0
        ))),
        Some(INVALID_FEE_AUTHORITY)
    );

    // Over-cap fees -> FeeExceedsCap (6056).
    assert_eq!(
        decode_kind(&ctx.process_instruction(&update_fee_config_ix(
            auth1,
            0,
            auth2,
            tr2,
            MAX_TEMPLATE_FEE_LAMPORTS + 1,
            0,
        ))),
        Some(FEE_EXCEEDS_CAP)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&update_fee_config_ix(
            auth1,
            0,
            auth2,
            tr2,
            0,
            MAX_GRANT_FEE_LAMPORTS + 1,
        ))),
        Some(FEE_EXCEEDS_CAP)
    );

    // Invalid treasury -> InvalidFeeTreasury (6057).
    for bad_tr in [Pubkey::default(), fee_config, ID] {
        assert_eq!(
            decode_kind(&ctx.process_instruction(&update_fee_config_ix(
                auth1, 0, auth2, bad_tr, 0, 0
            ))),
            Some(INVALID_FEE_TREASURY)
        );
    }

    // Refinement B: new_authority == fee_config || crate::ID -> InvalidFeeAuthority (6054).
    for bad_auth in [fee_config, ID] {
        assert_eq!(
            decode_kind(&ctx.process_instruction(&update_fee_config_ix(
                auth1, 0, bad_auth, tr2, 0, 0
            ))),
            Some(INVALID_FEE_AUTHORITY)
        );
    }

    // Freeze-flag mismatch both directions + unknown flag -> InvalidInstructionData (6000).
    assert_eq!(
        decode_kind(&ctx.process_instruction(&update_fee_config_ix(
            auth1,
            0,
            Pubkey::default(),
            tr2,
            0,
            0,
        ))),
        Some(INVALID_INSTRUCTION_DATA)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&update_fee_config_ix(
            auth1,
            FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            auth2,
            tr2,
            0,
            0,
        ))),
        Some(INVALID_INSTRUCTION_DATA)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&update_fee_config_ix(
            auth1, 0x02, auth2, tr2, 0, 0
        ))),
        Some(INVALID_INSTRUCTION_DATA)
    );

    // Valid rotation to auth2, tr2, and exact max caps.
    assert!(ctx.process_instruction(&valid_rot).program_result.is_ok());
    {
        let store = ctx.account_store.borrow();
        let parsed = FeeConfigAccount::parse(&store[&fee_config].data).expect("parses");
        assert_eq!(parsed.header().bump(), fee_bump);
        assert_eq!(parsed.header().authority(), auth2.as_ref());
        assert_eq!(parsed.header().treasury(), tr2.as_ref());
        assert_eq!(
            parsed.header().template_fee_lamports(),
            MAX_TEMPLATE_FEE_LAMPORTS
        );
        assert_eq!(
            parsed.header().grant_fee_lamports(),
            MAX_GRANT_FEE_LAMPORTS
        );
        assert!(!parsed.header().is_frozen());
    }

    // Old authority auth1 is now rejected with InvalidFeeAuthority (6054).
    assert_eq!(
        decode_kind(&ctx.process_instruction(&valid_rot)),
        Some(INVALID_FEE_AUTHORITY)
    );

    // Freeze transition by auth2 atomically commits final values and permanently locks config.
    let freeze_ix = update_fee_config_ix(
        auth2,
        FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
        Pubkey::default(),
        tr3,
        5_000_000,
        1_000_000,
    );
    assert!(ctx.process_instruction(&freeze_ix).program_result.is_ok());
    let frozen_snapshot = ctx.account_store.borrow()[&fee_config].clone();
    {
        let parsed = FeeConfigAccount::parse(&frozen_snapshot.data).expect("parses");
        assert!(parsed.header().is_frozen());
        assert_eq!(parsed.header().authority(), &[0u8; 32]);
        assert_eq!(parsed.header().treasury(), tr3.as_ref());
        assert_eq!(parsed.header().template_fee_lamports(), 5_000_000);
        assert_eq!(parsed.header().grant_fee_lamports(), 1_000_000);
    }

    // Subsequent updates by previous authority, old authority, or stranger ALL fail with
    // FeeConfigFrozen (6055) — freeze precedence beats wrong signer!
    for signer in [auth2, auth1, stranger] {
        assert_eq!(
            decode_kind(&ctx.process_instruction(&update_fee_config_ix(
                signer, 0, auth2, tr1, 0, 0
            ))),
            Some(FEE_CONFIG_FROZEN),
            "frozen update by {signer}"
        );
        assert_eq!(
            decode_kind(&ctx.process_instruction(&update_fee_config_ix(
                signer,
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                Pubkey::default(),
                tr1,
                0,
                0,
            ))),
            Some(FEE_CONFIG_FROZEN),
            "frozen re-freeze by {signer}"
        );
    }

    // Non-closability: CloseTemplate, CancelTemplate, CloseGrant, and RevokeGrant on fee_config
    // PDA MUST all reject cleanly without modifying lamports or data!
    assert_eq!(
        decode_kind(&ctx.process_instruction(&close_template_instruction(auth2, fee_config))),
        Some(INVALID_TEMPLATE_ACCOUNT)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&cancel_template_instruction(auth2, fee_config))),
        Some(INVALID_TEMPLATE_ACCOUNT)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(auth2, true),
                AccountMeta::new(fee_config, false),
                AccountMeta::new(auth2, false),
            ],
            data: encode_close_grant(),
        })),
        Some(INVALID_GRANT_ACCOUNT)
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(auth2, true),
                AccountMeta::new(fee_config, false),
            ],
            data: encode_revoke_grant(),
        })),
        Some(INVALID_GRANT_ACCOUNT)
    );
    assert_eq!(ctx.account_store.borrow()[&fee_config], frozen_snapshot);
}
