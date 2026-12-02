//! Kani harnesses and deterministic mutant-killing mirrors for `OP_GUARD_SIGNER_GROUP`
//! (`ballista_common::guard`, `INV-VM-05`) and all 7 canonical Lighthouse v2 post-conditions
//! (`ballista_common::template::trailer`, `INV-TRAILER-02..05`).

use ballista_common::guard::{
    check_signer_group_member, is_pair_strictly_ascending, is_strictly_sorted_unique,
    is_token_program_owner, GuardError,
};
use ballista_common::template::trailer::{
    capture_pre_snapshot, evaluate_post_condition, AccountSnapshotInput, PostCondition,
    TrailerSnapshot,
};
use ballista_common::template::{
    SYSTEM_PROGRAM_ADDRESS, TOKEN_2022_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS,
};

use crate::cover;
use crate::sym::{any, any_address, any_bool, any_bytes, any_range, eq_bytes32};

/// Loop-free linear byte-folding digest over the 3 fixed-width authority slices of an SPL Token /
/// Token-2022 account (`owner` 32 B, `delegate+state` 37 B, `delegated_amount+close_authority`
/// 44 B). Mathematically collision-free for any single-byte mutation anywhere across `a`, `b`, or
/// `c` while compiling to zero loops in CBMC.
#[inline(always)]
fn xor_fold_hash3(a: &[u8], b: &[u8], c: &[u8]) -> [u8; 32] {
    assert!(a.len() == 32 && b.len() == 37 && c.len() == 44);
    let mut out = [0u8; 32];
    macro_rules! fold_lane {
        ($i:expr) => {{
            out[$i] = a[$i] ^ b[$i] ^ c[$i];
        }};
    }
    fold_lane!(0);
    fold_lane!(1);
    fold_lane!(2);
    fold_lane!(3);
    fold_lane!(4);
    fold_lane!(5);
    fold_lane!(6);
    fold_lane!(7);
    fold_lane!(8);
    fold_lane!(9);
    fold_lane!(10);
    fold_lane!(11);
    fold_lane!(12);
    fold_lane!(13);
    fold_lane!(14);
    fold_lane!(15);
    fold_lane!(16);
    fold_lane!(17);
    fold_lane!(18);
    fold_lane!(19);
    fold_lane!(20);
    fold_lane!(21);
    fold_lane!(22);
    fold_lane!(23);
    fold_lane!(24);
    fold_lane!(25);
    fold_lane!(26);
    fold_lane!(27);
    fold_lane!(28);
    fold_lane!(29);
    fold_lane!(30);
    fold_lane!(31);
    // Remaining 5 bytes of `b` (indices 32..37).
    out[0] ^= b[32];
    out[1] ^= b[33];
    out[2] ^= b[34];
    out[3] ^= b[35];
    out[4] ^= b[36];
    // Remaining 12 bytes of `c` (indices 32..44).
    out[0] ^= c[32];
    out[1] ^= c[33];
    out[2] ^= c[34];
    out[3] ^= c[35];
    out[4] ^= c[36];
    out[5] ^= c[37];
    out[6] ^= c[38];
    out[7] ^= c[39];
    out[8] ^= c[40];
    out[9] ^= c[41];
    out[10] ^= c[42];
    out[11] ^= c[43];
    out[0] ^= 32;
    out[1] ^= 37;
    out[2] ^= 44;
    out
}

/// Harness 1 (`INV-VM-05`):
/// Proves `is_strictly_sorted_unique` / `is_pair_strictly_ascending` enforce strict ascending
/// lexicographical ordering (rejecting all duplicates and inversions), and proves
/// `check_signer_group_member` + `check_token_member_data` enforce every anti-drain rule across
/// SOL, SPL Mint (82 B), Token-2022 Mint with extension (`166 B, data[165] == 1`), SPL Token
/// Account (`165 B`), and Token-2022 Token Account (`166 B, data[165] == 2`) with zero panics.
#[cfg_attr(kani, kani::proof)]
pub fn proof_guard_signer_group_all_account_types_and_sorted_unique() {
    // Part A: Strict lexicographical sorted-unique over 3 symbolic keys `[k0, k1, k2]`.
    let k0 = any_address();
    let k1 = any_address();
    let k2 = any_address();
    assert!(is_strictly_sorted_unique(&[]));
    assert!(is_strictly_sorted_unique(&[&k0]));
    assert_eq!(is_pair_strictly_ascending(&k0, &k1), k0 < k1);
    assert!(!is_pair_strictly_ascending(&k0, &k0)); // duplicate MUST be rejected
    assert_eq!(is_strictly_sorted_unique(&[&k0, &k1, &k2]), k0 < k1 && k1 < k2);
    assert!(!is_strictly_sorted_unique(&[&k0, &k0, &k2]));
    cover!(k0 < k1 && k1 < k2, "strictly sorted 3-key group accepted");
    cover!(eq_bytes32(&k0, &k1), "duplicate key pair rejected");

    // Part B: Single-member anti-drain rules across all 5 account types.
    let signer_key = any_address();
    let member_key = any_address();
    let is_writable = any_bool();
    let is_allowed = any_bool();
    let allow_signer_writable = any_bool();

    // 0 = non-token (System/arbitrary), 1 = SPL Mint (82 B), 2 = T22 Mint ext (166 B, [165]=1),
    // 3 = SPL Token Account (165 B), 4 = T22 Token Account (166 B, [165]=2).
    let acct_kind = any_range(0, 4);
    let other_owner = any_address();
    let member_owner = match acct_kind {
        0 => other_owner,
        1 | 3 => TOKEN_PROGRAM_ADDRESS,
        _ => TOKEN_2022_PROGRAM_ADDRESS,
    };
    let expected_is_token_prog = eq_bytes32(&member_owner, &TOKEN_PROGRAM_ADDRESS)
        || eq_bytes32(&member_owner, &TOKEN_2022_PROGRAM_ADDRESS);
    assert_eq!(is_token_program_owner(&member_owner), expected_is_token_prog);

    let mut data_buf = [0u8; 166];
    let tag_a: u32 = any();
    let tag_b: u32 = any();
    let key_a = any_address();
    let key_b = any_address();
    let key_c = any_address();

    let (data_len, is_mint_layout) = match acct_kind {
        0 => (0usize, false),
        1 => {
            // SPL Mint (82 B): COption mint_authority @ 0..36, freeze_authority @ 46..82.
            data_buf[0..4].copy_from_slice(&tag_a.to_le_bytes());
            data_buf[4..36].copy_from_slice(&key_a);
            data_buf[46..50].copy_from_slice(&tag_b.to_le_bytes());
            data_buf[50..82].copy_from_slice(&key_b);
            (82usize, true)
        }
        2 => {
            // Token-2022 Mint with extensions (166 B, account_type byte [165] == 1).
            data_buf[0..4].copy_from_slice(&tag_a.to_le_bytes());
            data_buf[4..36].copy_from_slice(&key_a);
            data_buf[46..50].copy_from_slice(&tag_b.to_le_bytes());
            data_buf[50..82].copy_from_slice(&key_b);
            data_buf[165] = 1;
            (166usize, true)
        }
        3 => {
            // SPL Token Account (165 B): owner @ 32..64, delegate @ 72..108, close_auth @ 129..165.
            data_buf[32..64].copy_from_slice(&key_a);
            data_buf[72..76].copy_from_slice(&tag_a.to_le_bytes());
            data_buf[76..108].copy_from_slice(&key_b);
            data_buf[129..133].copy_from_slice(&tag_b.to_le_bytes());
            data_buf[133..165].copy_from_slice(&key_c);
            (165usize, false)
        }
        _ => {
            // Token-2022 Token Account (166 B, account_type byte [165] == 2).
            data_buf[32..64].copy_from_slice(&key_a);
            data_buf[72..76].copy_from_slice(&tag_a.to_le_bytes());
            data_buf[76..108].copy_from_slice(&key_b);
            data_buf[129..133].copy_from_slice(&tag_b.to_le_bytes());
            data_buf[133..165].copy_from_slice(&key_c);
            data_buf[165] = 2;
            (166usize, false)
        }
    };

    let data_opt = if acct_kind == 0 {
        None
    } else {
        Some(&data_buf[..data_len])
    };
    let res = check_signer_group_member(
        &member_key,
        &member_owner,
        is_writable,
        is_allowed,
        allow_signer_writable,
        &signer_key,
        data_opt,
    );

    if !is_writable || is_allowed {
        assert_eq!(res, Ok(()));
    } else if !allow_signer_writable && eq_bytes32(&member_key, &signer_key) {
        assert_eq!(res, Err(GuardError::SignerWritableViolation));
        cover!(true, "writable signer SOL drain blocked");
    } else if acct_kind == 0 {
        assert_eq!(res, Ok(()));
    } else if is_mint_layout {
        let mint_hit = (tag_a != 0 && eq_bytes32(&key_a, &signer_key))
            || (tag_b != 0 && eq_bytes32(&key_b, &signer_key));
        if mint_hit {
            assert_eq!(res, Err(GuardError::MintAuthorityViolation));
            cover!(acct_kind == 2, "Token-2022 extended Mint authority violation blocked");
        } else {
            assert_eq!(res, Ok(()));
        }
    } else {
        let tok_hit = eq_bytes32(&key_a, &signer_key)
            || (tag_a != 0 && eq_bytes32(&key_b, &signer_key))
            || (tag_b != 0 && eq_bytes32(&key_c, &signer_key));
        if tok_hit {
            assert_eq!(res, Err(GuardError::TokenAuthorityViolation));
            cover!(
                tag_b != 0 && eq_bytes32(&key_c, &signer_key),
                "close_authority (129..165) violation blocked"
            );
        } else {
            assert_eq!(res, Ok(()));
        }
    }
}

/// Harness 2 (`INV-TRAILER-02..05`):
/// Proves `capture_pre_snapshot` and `evaluate_post_condition` across ALL 7 canonical Lighthouse
/// v2 `PostCondition` variants, overflow-free `i128` deltas, `SolMaxDebit` / `TokenMaxDebit`
/// boundaries, empty System pre-account distinction (`TokenMinDelta` accepts as `0`,
/// `TokenMaxDebit` rejects), `TokenAuthorityUnchanged` sensitivity to every byte in `owner`
/// (`32..64`), `delegate+state` (`72..109`), and `delegated_amount+close_authority` (`121..165`)
/// while ignoring `amount` (`64..72`) and `is_native` (`109..121`), `AccountOwnerIs`,
/// `AccountDataEq` (including `u16::MAX` offset overflow), and duplicate-account snapshot
/// consistency.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(6))]
pub fn proof_lighthouse_v2_all_7_post_conditions() {
    #[inline(always)]
    fn assert_snap_u64(snap: TrailerSnapshot, expected: u64) {
        match snap {
            TrailerSnapshot::U64(v) => {
                assert_eq!(v, expected);
            }
            _ => panic!("expected TrailerSnapshot::U64"),
        }
    }

    #[inline(always)]
    fn assert_snap_none(snap: TrailerSnapshot) {
        assert!(matches!(snap, TrailerSnapshot::None));
    }

    #[inline(always)]
    fn check_account_data_eq(data_slice: &[u8], expected_slice: &[u8], offset: u16) -> bool {
        let post = AccountSnapshotInput {
            lamports: 0,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            data: data_slice,
        };
        let cond = PostCondition::AccountDataEq {
            account_index: 0,
            offset,
            expected: expected_slice,
        };
        let snap = capture_pre_snapshot(cond, post, xor_fold_hash3).unwrap();
        assert_snap_none(snap);
        let ok = evaluate_post_condition(cond, snap, post, xor_fold_hash3);
        let start = usize::from(offset);
        let expected = start
            .checked_add(expected_slice.len())
            .filter(|&end| end <= data_slice.len())
            .is_some_and(|end| &data_slice[start..end] == expected_slice);
        assert_eq!(ok, expected);
        ok
    }

    let variant = any_range(0, 7);

    match variant {
        0 => {
            // SolMinDelta: overflow-free across full u64 pre/post and i64 min_delta.
            let pre_lamports: u64 = any();
            let post_lamports: u64 = any();
            let min_delta: i64 = any();
            let cond = PostCondition::SolMinDelta {
                account_index: 0,
                min_delta,
            };
            let pre = AccountSnapshotInput {
                lamports: pre_lamports,
                owner: &SYSTEM_PROGRAM_ADDRESS,
                data: &[],
            };
            let post = AccountSnapshotInput {
                lamports: post_lamports,
                owner: &SYSTEM_PROGRAM_ADDRESS,
                data: &[],
            };
            let snap = capture_pre_snapshot(cond, pre, xor_fold_hash3).unwrap();
            assert_snap_u64(snap, pre_lamports);
            let ok = evaluate_post_condition(cond, snap, post, xor_fold_hash3);
            let expected = (post_lamports as i128) - (pre_lamports as i128) >= (min_delta as i128);
            assert_eq!(ok, expected);
            cover!(ok && min_delta < 0, "SolMinDelta negative tolerance passes");
            cover!(!ok, "SolMinDelta violation fails");
        }
        1 => {
            // SolMaxDebit: post >= pre always passes; pre - post > max_debit always fails.
            let pre_lamports: u64 = any();
            let post_lamports: u64 = any();
            let max_debit: u64 = any();
            let cond = PostCondition::SolMaxDebit {
                account_index: 0,
                max_debit,
            };
            let pre = AccountSnapshotInput {
                lamports: pre_lamports,
                owner: &SYSTEM_PROGRAM_ADDRESS,
                data: &[],
            };
            let post = AccountSnapshotInput {
                lamports: post_lamports,
                owner: &SYSTEM_PROGRAM_ADDRESS,
                data: &[],
            };
            let snap = capture_pre_snapshot(cond, pre, xor_fold_hash3).unwrap();
            let ok = evaluate_post_condition(cond, snap, post, xor_fold_hash3);
            let expected = post_lamports >= pre_lamports || (pre_lamports - post_lamports) <= max_debit;
            assert_eq!(ok, expected);
            cover!(post_lamports >= pre_lamports && ok, "SolMaxDebit credit always passes");
            cover!(pre_lamports > post_lamports && !ok, "SolMaxDebit overdraft rejected");
        }
        2 => {
            // TokenMinDelta: empty System pre-account -> 0; invalid pre fails; post must be valid token.
            let pre_kind = any_range(0, 3); // 0=empty System, 1=SPL Token, 2=T22 Token, 3=invalid/short
            let post_valid = any_bool();
            let pre_amt: u64 = any();
            let post_amt: u64 = any();
            let min_delta: i64 = any();

            let mut pre_buf = [0u8; 165];
            pre_buf[64..72].copy_from_slice(&pre_amt.to_le_bytes());
            let mut post_buf = [0u8; 165];
            post_buf[64..72].copy_from_slice(&post_amt.to_le_bytes());

            let other_owner = [0x99u8; 32];
            let (pre_owner, pre_data): (&[u8; 32], &[u8]) = match pre_kind {
                0 => (&SYSTEM_PROGRAM_ADDRESS, &[]),
                1 => (&TOKEN_PROGRAM_ADDRESS, &pre_buf),
                2 => (&TOKEN_2022_PROGRAM_ADDRESS, &pre_buf),
                _ => (&other_owner, &pre_buf[..80]),
            };
            let post_owner = if post_valid {
                if any_bool() {
                    &TOKEN_PROGRAM_ADDRESS
                } else {
                    &TOKEN_2022_PROGRAM_ADDRESS
                }
            } else {
                &SYSTEM_PROGRAM_ADDRESS
            };
            let post_data: &[u8] = if post_valid { &post_buf } else { &[] };

            let cond = PostCondition::TokenMinDelta {
                account_index: 0,
                min_delta,
            };
            let snap_res = capture_pre_snapshot(
                cond,
                AccountSnapshotInput {
                    lamports: 0,
                    owner: pre_owner,
                    data: pre_data,
                },
                xor_fold_hash3,
            );
            if pre_kind == 3 {
                assert!(snap_res.is_err());
            } else {
                let snap = snap_res.unwrap();
                let eff_pre = if pre_kind == 0 { 0u64 } else { pre_amt };
                assert_snap_u64(snap, eff_pre);
                let ok = evaluate_post_condition(
                    cond,
                    snap,
                    AccountSnapshotInput {
                        lamports: 0,
                        owner: post_owner,
                        data: post_data,
                    },
                    xor_fold_hash3,
                );
                let expected =
                    post_valid && ((post_amt as i128) - (eff_pre as i128) >= (min_delta as i128));
                assert_eq!(ok, expected);
                cover!(pre_kind == 0 && ok, "TokenMinDelta empty System -> new ATA passes");
            }
        }
        3 => {
            // TokenMaxDebit: rejects empty System pre-account; valid token enforces saturating_sub <= max_debit.
            let pre_is_empty_sys = any_bool();
            let pre_amt: u64 = any();
            let post_amt: u64 = any();
            let max_debit: u64 = any();

            let mut pre_buf = [0u8; 165];
            pre_buf[64..72].copy_from_slice(&pre_amt.to_le_bytes());
            let mut post_buf = [0u8; 165];
            post_buf[64..72].copy_from_slice(&post_amt.to_le_bytes());

            let cond = PostCondition::TokenMaxDebit {
                account_index: 0,
                max_debit,
            };
            let pre_acct = if pre_is_empty_sys {
                AccountSnapshotInput {
                    lamports: 0,
                    owner: &SYSTEM_PROGRAM_ADDRESS,
                    data: &[],
                }
            } else {
                AccountSnapshotInput {
                    lamports: 0,
                    owner: if any_bool() {
                        &TOKEN_PROGRAM_ADDRESS
                    } else {
                        &TOKEN_2022_PROGRAM_ADDRESS
                    },
                    data: &pre_buf,
                }
            };
            let snap_res = capture_pre_snapshot(cond, pre_acct, xor_fold_hash3);
            if pre_is_empty_sys {
                assert!(snap_res.is_err());
                cover!(true, "TokenMaxDebit rejects empty System pre-account");
            } else {
                let snap = snap_res.unwrap();
                let ok = evaluate_post_condition(
                    cond,
                    snap,
                    AccountSnapshotInput {
                        lamports: 0,
                        owner: pre_acct.owner,
                        data: &post_buf,
                    },
                    xor_fold_hash3,
                );
                assert_eq!(ok, pre_amt.saturating_sub(post_amt) <= max_debit);
            }
        }
        4 => {
            // TokenAuthorityUnchanged: ANY byte mutation in 32..64, 72..109, or 121..165 fails;
            // mutations solely in amount (64..72) or is_native (109..121) succeed.
            let pre_tok = [0x2Au8; 165];
            let mut post_tok = pre_tok;
            let mut_region = any_range(0, 6);
            let delta = any::<u8>() | 1; // guaranteed nonzero

            let should_pass = match mut_region {
                0 => true,
                1 => {
                    // Mutate `amount` (64..72): permitted.
                    let idx = any_range(64, 71);
                    post_tok[idx] ^= delta;
                    true
                }
                2 => {
                    // Mutate `is_native` (109..121): permitted.
                    let idx = any_range(109, 120);
                    post_tok[idx] ^= delta;
                    true
                }
                3 => {
                    // Mutate `owner` (32..64): forbidden.
                    let idx = any_range(32, 63);
                    post_tok[idx] ^= delta;
                    false
                }
                4 => {
                    // Mutate `delegate + state` (72..109): forbidden.
                    let idx = any_range(72, 108);
                    post_tok[idx] ^= delta;
                    false
                }
                5 => {
                    // Mutate `delegated_amount` (121..129): forbidden.
                    let idx = any_range(121, 128);
                    post_tok[idx] ^= delta;
                    false
                }
                _ => {
                    // Mutate `close_authority` (129..165): forbidden.
                    let idx = any_range(129, 164);
                    post_tok[idx] ^= delta;
                    false
                }
            };

            let owner = if any_bool() {
                &TOKEN_PROGRAM_ADDRESS
            } else {
                &TOKEN_2022_PROGRAM_ADDRESS
            };
            let cond = PostCondition::TokenAuthorityUnchanged { account_index: 0 };
            let snap = capture_pre_snapshot(
                cond,
                AccountSnapshotInput {
                    lamports: 0,
                    owner,
                    data: &pre_tok,
                },
                xor_fold_hash3,
            )
            .unwrap();
            let ok = evaluate_post_condition(
                cond,
                snap,
                AccountSnapshotInput {
                    lamports: 0,
                    owner,
                    data: &post_tok,
                },
                xor_fold_hash3,
            );
            assert_eq!(ok, should_pass);
            cover!(mut_region == 1 && ok, "amount-only mutation passes TokenAuthorityUnchanged");
            cover!(mut_region == 6 && !ok, "close_authority mutation fails TokenAuthorityUnchanged");
        }
        5 => {
            // AccountOwnerIs: exact 32-byte owner equality (loop-free 4×u64).
            let expected_owner = any_address();
            let actual_owner = any_address();
            let cond = PostCondition::AccountOwnerIs {
                account_index: 0,
                expected_owner: &expected_owner,
            };
            let snap = capture_pre_snapshot(
                cond,
                AccountSnapshotInput {
                    lamports: 0,
                    owner: &actual_owner,
                    data: &[],
                },
                xor_fold_hash3,
            )
            .unwrap();
            assert_snap_none(snap);
            let ok = evaluate_post_condition(
                cond,
                snap,
                AccountSnapshotInput {
                    lamports: 0,
                    owner: &actual_owner,
                    data: &[],
                },
                xor_fold_hash3,
            );
            assert_eq!(ok, eq_bytes32(&actual_owner, &expected_owner));
        }
        6 => {
            // AccountDataEq: OOB and offset overflow return false; exact byte match returns true.
            // Dispatch concrete `data_len ∈ {0, 4, 8, 16}` and `exp_len ∈ 1..=4` so `memcmp`
            // exits within `<= 4` iterations (`unwind(6)`).
            let data_buf: [u8; 16] = any_bytes();
            let data_slice: &[u8] = match any_range(0, 3) {
                0 => &data_buf[..0],
                1 => &data_buf[..4],
                2 => &data_buf[..8],
                _ => &data_buf[..16],
            };
            let exp_buf: [u8; 4] = any_bytes();
            let exp_len = any_range(1, 4);
            let offset: u16 = if any_bool() {
                any_range(0, 20) as u16
            } else {
                u16::MAX
            };
            let ok = match exp_len {
                1 => check_account_data_eq(data_slice, &exp_buf[..1], offset),
                2 => check_account_data_eq(data_slice, &exp_buf[..2], offset),
                3 => check_account_data_eq(data_slice, &exp_buf[..3], offset),
                _ => check_account_data_eq(data_slice, &exp_buf[..4], offset),
            };
            cover!(offset == u16::MAX && !ok, "AccountDataEq u16::MAX offset rejected");
        }
        _ => {
            // Duplicate-account snapshot consistency (`INV-TRAILER-05`): two conditions on the
            // same `account_index = 0` capture and evaluate consistently against the same state.
            let pre_lamports: u64 = any();
            let post_lamports: u64 = any();
            let min_delta: i64 = any();
            let max_debit: u64 = any();
            let pre = AccountSnapshotInput {
                lamports: pre_lamports,
                owner: &SYSTEM_PROGRAM_ADDRESS,
                data: &[],
            };
            let post = AccountSnapshotInput {
                lamports: post_lamports,
                owner: &SYSTEM_PROGRAM_ADDRESS,
                data: &[],
            };
            let c1 = PostCondition::SolMinDelta {
                account_index: 0,
                min_delta,
            };
            let c2 = PostCondition::SolMaxDebit {
                account_index: 0,
                max_debit,
            };
            let s1 = capture_pre_snapshot(c1, pre, xor_fold_hash3).unwrap();
            let s2 = capture_pre_snapshot(c2, pre, xor_fold_hash3).unwrap();
            assert_snap_u64(s1, pre_lamports);
            assert_snap_u64(s2, pre_lamports);
            let ok1 = evaluate_post_condition(c1, s1, post, xor_fold_hash3);
            let ok2 = evaluate_post_condition(c2, s2, post, xor_fold_hash3);
            assert_eq!(
                ok1,
                (post_lamports as i128) - (pre_lamports as i128) >= (min_delta as i128)
            );
            assert_eq!(ok2, pre_lamports.saturating_sub(post_lamports) <= max_debit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sym;
    use ballista_common::guard::check_token_member_data;

    fn run_many(base_seed: u64, iters: u64, f: fn()) {
        for i in 0..iters {
            sym::seed(base_seed.wrapping_add(i));
            f();
        }
    }

    /// Deterministic mutant killers for `VM-05`, `VM-06`, `TRL-02`, `TRL-03`, and `TRL-04`.
    #[test]
    fn deterministic_guard_and_trailer_mutant_killers() {
        let signer = [0x11u8; 32];
        let other = [0x22u8; 32];

        // VM-05: `is_pair_strictly_ascending` MUST reject duplicates (`prev == next`).
        assert!(!is_pair_strictly_ascending(&signer, &signer));
        assert!(!is_strictly_sorted_unique(&[&signer, &signer]));
        assert!(is_strictly_sorted_unique(&[&signer, &other]));

        // VM-06: `check_token_member_data` MUST reject `close_authority` (`129..165`) == signer.
        let mut tok = [0u8; 165];
        tok[32..64].copy_from_slice(&other);
        tok[129..133].copy_from_slice(&1u32.to_le_bytes());
        tok[133..165].copy_from_slice(&signer);
        assert_eq!(
            check_token_member_data(false, &tok, &signer),
            Err(GuardError::TokenAuthorityViolation)
        );
        assert_eq!(
            check_token_member_data(true, &tok, &signer),
            Err(GuardError::TokenAuthorityViolation)
        );

        // TRL-02: `SolMaxDebit` exact boundary (`pre - post == max_debit` passes, `+1` fails).
        let sol_pre = AccountSnapshotInput {
            lamports: 1_000,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            data: &[],
        };
        let sol_post_exact = AccountSnapshotInput {
            lamports: 700,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            data: &[],
        };
        let sol_post_over = AccountSnapshotInput {
            lamports: 699,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            data: &[],
        };
        let cond_debit = PostCondition::SolMaxDebit {
            account_index: 0,
            max_debit: 300,
        };
        let snap = capture_pre_snapshot(cond_debit, sol_pre, xor_fold_hash3).unwrap();
        assert!(evaluate_post_condition(cond_debit, snap, sol_post_exact, xor_fold_hash3));
        assert!(!evaluate_post_condition(cond_debit, snap, sol_post_over, xor_fold_hash3));

        // TRL-03: `TokenMaxDebit` MUST reject empty System-owned pre-account.
        let empty_sys = AccountSnapshotInput {
            lamports: 0,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            data: &[],
        };
        assert!(capture_pre_snapshot(
            PostCondition::TokenMaxDebit {
                account_index: 0,
                max_debit: 100,
            },
            empty_sys,
            xor_fold_hash3,
        )
        .is_err());
        assert_eq!(
            capture_pre_snapshot(
                PostCondition::TokenMinDelta {
                    account_index: 0,
                    min_delta: 1,
                },
                empty_sys,
                xor_fold_hash3,
            ),
            Ok(TrailerSnapshot::U64(0))
        );

        // TRL-04: `TokenAuthorityUnchanged` MUST fail when `close_authority` (129..165) changes.
        let pre_tok = [0x33u8; 165];
        let mut post_tok = pre_tok;
        post_tok[140] ^= 0xFF;
        let auth_cond = PostCondition::TokenAuthorityUnchanged { account_index: 0 };
        let auth_snap = capture_pre_snapshot(
            auth_cond,
            AccountSnapshotInput {
                lamports: 0,
                owner: &TOKEN_PROGRAM_ADDRESS,
                data: &pre_tok,
            },
            xor_fold_hash3,
        )
        .unwrap();
        assert!(!evaluate_post_condition(
            auth_cond,
            auth_snap,
            AccountSnapshotInput {
                lamports: 0,
                owner: &TOKEN_PROGRAM_ADDRESS,
                data: &post_tok,
            },
            xor_fold_hash3,
        ));
    }

    #[test]
    fn mirror_guard_and_trailer_harnesses() {
        run_many(
            0x3301,
            2_000,
            proof_guard_signer_group_all_account_types_and_sorted_unique,
        );
        run_many(0x3302, 3_000, proof_lighthouse_v2_all_7_post_conditions);
    }
}
