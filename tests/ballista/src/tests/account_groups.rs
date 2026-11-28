//! `GUARD_SIGNER_GROUP` and `META_GROUP_LEN` against the on-chain BVM2 program: first-class
//! anti-drain protection over dynamic account groups.

use super::*;
use ballista_common::template::{
    CMP_GTE, GUARD_FLAG_ALLOW_SIGNER_WRITABLE, MAX_RUNTIME_ACCOUNTS,
};

const TOKEN_2022: Pubkey = pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
const SIGNER_GROUP_VIOLATION: u32 = 6030;

type Context = MolluskContext<HashMap<Pubkey, Account>>;

fn guard_signer_group_fixture() -> Vec<u8> {
    let hex = include_str!("../../../../fixtures/guard-signer-group.hex").trim();
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect();
    ProgramView::parse(&bytes)
        .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
        .expect("the fixture verifies");
    bytes
}

fn token_account_data(
    mint: Pubkey,
    owner: Pubkey,
    delegate: Option<Pubkey>,
    close_authority: Option<Pubkey>,
    amount: u64,
    len: usize,
) -> Vec<u8> {
    let mut data = vec![0u8; len.max(165)];
    data[0..32].copy_from_slice(mint.as_ref());
    data[32..64].copy_from_slice(owner.as_ref());
    data[64..72].copy_from_slice(&amount.to_le_bytes());
    if let Some(d) = delegate {
        data[72..76].copy_from_slice(&1u32.to_le_bytes());
        data[76..108].copy_from_slice(d.as_ref());
    }
    data[108] = 1; // Initialized
    if let Some(ca) = close_authority {
        data[129..133].copy_from_slice(&1u32.to_le_bytes());
        data[133..165].copy_from_slice(ca.as_ref());
    }
    data.truncate(len);
    data
}

fn owned(program: Pubkey, data: Vec<u8>) -> Account {
    Account {
        lamports: 2_039_280,
        data,
        owner: program,
        executable: false,
        rent_epoch: 0,
    }
}

fn upload(context: &Context, id: u16, payload: &[u8]) -> Pubkey {
    let creator = Pubkey::new_unique();
    context.account_store.borrow_mut().insert(
        creator,
        Account::new(10_000_000_000, 0, &system_program::id()),
    );
    let created = context.process_instruction(&create_template_instruction(creator, id, payload));
    assert!(created.program_result.is_ok(), "{created:#?}");
    find_template_pda(&creator, id).0
}

#[test]
fn guard_signer_group_fixture_enforces_anti_drain_and_sorted_unique() {
    let source = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let other = Pubkey::new_unique();
    // Deterministic sorted keys for group members.
    let mut key_bytes = [
        [0x10; 32],
        [0x20; 32],
        [0x30; 32],
        [0x40; 32],
        [0x50; 32],
        [0x60; 32],
    ];
    key_bytes.sort();
    let destination = Pubkey::new_from_array(key_bytes[0]);
    let pool_vault_spl = Pubkey::new_from_array(key_bytes[1]);
    let pool_vault_t22 = Pubkey::new_from_array(key_bytes[2]);
    let victim_owner = Pubkey::new_from_array(key_bytes[3]);
    let victim_delegate = Pubkey::new_from_array(key_bytes[4]);
    let victim_close_auth = Pubkey::new_from_array(key_bytes[5]);

    let mut accounts: HashMap<Pubkey, Account> = HashMap::new();
    accounts.insert(source, Account::new(10_000_000_000, 0, &system_program::id()));
    accounts.insert(
        destination,
        Account::new(1_000_000, 0, &system_program::id()),
    );
    accounts.insert(
        pool_vault_spl,
        owned(
            token::ID,
            token_account_data(mint, other, None, None, 1_000, 165),
        ),
    );
    accounts.insert(
        pool_vault_t22,
        owned(
            TOKEN_2022,
            token_account_data(mint, other, None, None, 2_000, 170),
        ),
    );
    accounts.insert(
        victim_owner,
        owned(
            token::ID,
            token_account_data(mint, source, None, None, 9_999, 165),
        ),
    );
    accounts.insert(
        victim_delegate,
        owned(
            token::ID,
            token_account_data(mint, other, Some(source), None, 9_999, 165),
        ),
    );
    accounts.insert(
        victim_close_auth,
        owned(
            TOKEN_2022,
            token_account_data(mint, other, None, Some(source), 9_999, 165),
        ),
    );

    let context = context(accounts);
    let template = upload(&context, 1, &guard_signer_group_fixture());

    let run = |route: &[(Pubkey, bool)]| {
        let mut metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(source, true),
            AccountMeta::new(destination, false),
        ];
        for &(addr, writable) in route {
            metas.push(if writable {
                AccountMeta::new(addr, false)
            } else {
                AccountMeta::new_readonly(addr, false)
            });
        }
        let mut inputs = vec![route.len() as u8];
        inputs.extend_from_slice(&500u64.to_le_bytes());
        context.process_instruction(&run_instruction(template, metas, &inputs))
    };

    // Allowed destination (writable) + pool vaults (writable) in strictly sorted order succeeds.
    let before = lamports(&context, destination);
    let ok = run(&[
        (destination, true),
        (pool_vault_spl, true),
        (pool_vault_t22, true),
    ]);
    assert!(ok.program_result.is_ok(), "{ok:#?}");
    assert_eq!(lamports(&context, destination), before + 500);

    // Victim accounts passed READ-ONLY are permitted (cannot be mutated by callee).
    let readonly_ok = run(&[
        (pool_vault_spl, true),
        (victim_owner, false),
        (victim_delegate, false),
        (victim_close_auth, false),
    ]);
    assert!(readonly_ok.program_result.is_ok(), "{readonly_ok:#?}");

    // Each writable signer-controlled victim fails with SignerGroupViolation (6030).
    for (label, victim) in [
        ("writable signer SOL account", source),
        ("writable SPL token owner=signer", victim_owner),
        ("writable SPL token delegate=signer", victim_delegate),
        ("writable Token-2022 close_authority=signer", victim_close_auth),
    ] {
        let blocked = run(&[(victim, true)]);
        assert_eq!(
            decode_kind(&blocked),
            Some(SIGNER_GROUP_VIOLATION),
            "{label}: {blocked:#?}"
        );
    }

    // Unsorted or duplicate keys fail when requireSortedUnique is enabled.
    let unsorted = run(&[(pool_vault_t22, true), (pool_vault_spl, true)]);
    assert_eq!(
        decode_kind(&unsorted),
        Some(SIGNER_GROUP_VIOLATION),
        "unsorted: {unsorted:#?}"
    );
    let duplicate = run(&[(pool_vault_spl, true), (pool_vault_spl, true)]);
    assert_eq!(
        decode_kind(&duplicate),
        Some(SIGNER_GROUP_VIOLATION),
        "duplicate: {duplicate:#?}"
    );
}

#[test]
fn guard_signer_group_checks_mint_authorities_and_allow_signer_writable_flag() {
    let signer = Pubkey::new_unique();
    let other = Pubkey::new_unique();
    let mint_with_mint_auth = Pubkey::new_unique();
    let mint_with_freeze_auth = Pubkey::new_unique();
    let mut accounts = funded_accounts([signer], 10_000_000_000);
    // SPL Mint layout (82 bytes): mint_authority option @ 0..4, pubkey @ 4..36;
    // freeze_authority option @ 46..50, pubkey @ 50..82.
    let mut mint_a = vec![0u8; 82];
    mint_a[0..4].copy_from_slice(&1u32.to_le_bytes());
    mint_a[4..36].copy_from_slice(signer.as_ref());
    accounts.insert(mint_with_mint_auth, owned(token::ID, mint_a));

    let mut mint_b = vec![0u8; 82];
    mint_b[0..4].copy_from_slice(&1u32.to_le_bytes());
    mint_b[4..36].copy_from_slice(other.as_ref());
    mint_b[46..50].copy_from_slice(&1u32.to_le_bytes());
    mint_b[50..82].copy_from_slice(signer.as_ref());
    accounts.insert(mint_with_freeze_auth, owned(TOKEN_2022, mint_b));

    let context = context(accounts);

    let build = |flags: u8| {
        let mut b = ProgramBuilder::new();
        let s = b.account(ACCOUNT_SIGNER, None, None, 0);
        b.account_groups(1);
        b.guard_signer_group(flags, 0, s, 0);
        b.build().unwrap()
    };
    let strict = upload(&context, 10, &build(0));
    let allow_sol = upload(&context, 11, &build(GUARD_FLAG_ALLOW_SIGNER_WRITABLE));

    for (label, target) in [
        ("mint_authority", mint_with_mint_auth),
        ("freeze_authority", mint_with_freeze_auth),
    ] {
        let res = context.process_instruction(&run_instruction(
            strict,
            vec![
                AccountMeta::new_readonly(signer, true),
                AccountMeta::new(target, false),
            ],
            &[1],
        ));
        assert_eq!(
            decode_kind(&res),
            Some(SIGNER_GROUP_VIOLATION),
            "{label}: {res:#?}"
        );
    }

    // With GUARD_FLAG_ALLOW_SIGNER_WRITABLE, writable signer SOL account passes, while
    // mint_authority is still blocked.
    let sol_ok = context.process_instruction(&run_instruction(
        allow_sol,
        vec![
            AccountMeta::new(signer, true),
            AccountMeta::new(signer, false),
        ],
        &[1],
    ));
    assert!(sol_ok.program_result.is_ok(), "{sol_ok:#?}");

    let mint_still_blocked = context.process_instruction(&run_instruction(
        allow_sol,
        vec![
            AccountMeta::new(signer, true),
            AccountMeta::new(mint_with_mint_auth, false),
        ],
        &[1],
    ));
    assert_eq!(
        decode_kind(&mint_still_blocked),
        Some(SIGNER_GROUP_VIOLATION),
        "{mint_still_blocked:#?}"
    );
}

fn measuring_template(with_guard: bool) -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    let user = builder.account(ACCOUNT_SIGNER, None, None, 0);
    builder.account_groups(1);
    if with_guard {
        builder.guard_signer_group(0, 0, user, 0);
    }
    let len = builder.group_len(0);
    let zero = builder.const_u64(0);
    let ok = builder.cmp64(CMP_GTE, len, zero);
    builder.require(ok);
    let bytes = builder.build().unwrap();
    ProgramView::parse(&bytes)
        .unwrap()
        .verify(&ID.to_bytes(), 0, None)
        .expect("verifies");
    bytes
}

/// Prints what `GUARD_SIGNER_GROUP` costs per member across account kinds.
#[test]
fn guard_signer_group_scales_linearly_per_member() {
    let user = Pubkey::new_unique();
    let other = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    // 1 template + 1 signer + 62 members = 64 accounts (the BVM2 runtime ceiling).
    let count = MAX_RUNTIME_ACCOUNTS - 2;
    let kinds: [(&str, Account); 3] = [
        (
            "writable SPL token (other owner)",
            owned(
                token::ID,
                token_account_data(mint, other, None, None, 1_000, 165),
            ),
        ),
        (
            "writable Token-2022 (other owner)",
            owned(
                TOKEN_2022,
                token_account_data(mint, other, None, None, 1_000, 170),
            ),
        ),
        (
            "writable non-token account",
            Account::new(1_000_000, 165, &system_program::id()),
        ),
    ];
    let mut accounts: HashMap<Pubkey, Account> = HashMap::new();
    accounts.insert(user, Account::new(1_000_000_000, 0, &system_program::id()));
    let mut members: Vec<Vec<Pubkey>> = Vec::new();
    for (_, account) in &kinds {
        let addresses: Vec<Pubkey> = (0..count).map(|_| Pubkey::new_unique()).collect();
        for address in &addresses {
            accounts.insert(*address, account.clone());
        }
        members.push(addresses);
    }
    let context = context(accounts);
    let guarded = upload(&context, 20, &measuring_template(true));
    let length_only = upload(&context, 21, &measuring_template(false));

    let units = |template: Pubkey, route: &[Pubkey]| {
        let mut metas = vec![AccountMeta::new_readonly(user, true)];
        metas.extend(route.iter().map(|address| AccountMeta::new(*address, false)));
        let result =
            context.process_instruction(&run_instruction(template, metas, &[route.len() as u8]));
        assert!(result.program_result.is_ok(), "{result:#?}");
        result.compute_units_consumed
    };
    let guard_units = |route: &[Pubkey]| units(guarded, route) - units(length_only, route);
    let fixed = guard_units(&[]);
    eprintln!("GUARD_SIGNER_GROUP, empty group: {fixed} CU over META_GROUP_LEN");
    for ((name, _), addresses) in kinds.iter().zip(&members) {
        let per = |n: usize| (guard_units(&addresses[..n]) - fixed) as f64 / n as f64;
        let (one, ten, all) = (per(1), per(10), per(count));
        eprintln!(
            "GUARD_SIGNER_GROUP, {name}: {one:.1} CU/member over 1, {ten:.1} over 10, {all:.1} over {count}"
        );
        assert!(
            (ten - all).abs() <= 8.0,
            "{name}: {ten} against {all} CU/member"
        );
        assert!(all <= 120.0, "{name}: {all} CU/member");
    }
}
