//! Pinocchio handler CVLR specifications for `ballista::processor::{guard, trailer}` and pure
//! arithmetic in `ballista_common::math` (`INV-VM-02`, `INV-VM-05`, `INV-CUSTODY-08`,
//! `INV-TRAILER-02..05`):
//! - `guard_signer_group` (SOL drain, SPL/Token-2022 Account & Mint authorities, sorted-unique)
//! - `parse_and_snapshot_with_hasher` + `verify_post_conditions_with_hasher` (all 7 Lighthouse v2
//!   post-condition kinds)
//! - `ballista_common::math::{mul_div_u64, pow10_u64, pow10_u128, signed_delta_*}`

use ballista::processor::{
    guard::{guard_signer_group, GuardContext},
    trailer::{parse_and_snapshot_with_hasher, verify_post_conditions_with_hasher},
};
use ballista_common::{
    guard::is_pair_strictly_ascending,
    math::{
        mul64, mul_div_u64, pow10_u128, pow10_u64, signed_delta_i64_to_i128,
        signed_delta_u128_to_i128, signed_delta_u64_to_i128, signed_delta_u64_to_i64, MathError,
    },
    template::{
        trailer::is_spl_token_owner, GUARD_FLAGS_MASK, GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
        GUARD_FLAG_REQUIRE_SORTED_UNIQUE, PC_ACCOUNT_DATA_EQ, PC_ACCOUNT_OWNER_IS,
        PC_SOL_MAX_DEBIT, PC_SOL_MIN_DELTA, PC_TOKEN_AUTHORITY_UNCHANGED, PC_TOKEN_MAX_DEBIT,
        PC_TOKEN_MIN_DELTA, SYSTEM_PROGRAM_ADDRESS, TOKEN_2022_PROGRAM_ADDRESS,
        TOKEN_PROGRAM_ADDRESS,
    },
};
use cvlr::prelude::*;
use cvlr_pinocchio::{heap_views, maybe_alias_slot, nondet_bytes, AccountSlot};
use pinocchio::{AccountView, Address};

use super::util::{nondet_pubkey, pick, pubkey_eq, slice32_eq_pubkey};

/// Capacity covering 165 B SPL Token accounts and 166 B Token-2022 accounts/mints with extension tag.
const GUARD_SLOT_DATA: usize = 166;
/// Capacity covering 165 B SPL Token / Token-2022 accounts for Lighthouse v2 trailer rules.
const TOKEN_SLOT_DATA: usize = 165;

#[inline(always)]
fn read_u32_le(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

#[inline(always)]
fn read_u64_le(data: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        data[off],
        data[off + 1],
        data[off + 2],
        data[off + 3],
        data[off + 4],
        data[off + 5],
        data[off + 6],
        data[off + 7],
    ])
}

#[inline(always)]
fn assert_guard_member_safe(
    member: &AccountView,
    signer_key: &[u8; 32],
    allow_signer_writable: bool,
    allowed_by_signer_bit: bool,
) {
    if !member.is_writable() {
        return;
    }
    let member_key = member.address().as_array();
    if allowed_by_signer_bit && pubkey_eq(member_key, signer_key) {
        return;
    }
    if !allow_signer_writable {
        cvlr_assert!(!pubkey_eq(member_key, signer_key));
    }

    let owner = member.owner().as_array();
    let is_token = pubkey_eq(owner, &TOKEN_PROGRAM_ADDRESS);
    let is_token_2022 = !is_token && pubkey_eq(owner, &TOKEN_2022_PROGRAM_ADDRESS);
    if is_token || is_token_2022 {
        let borrow = member.try_borrow();
        cvlr_assert!(borrow.is_ok());
        if let Ok(data) = borrow {
            if data.len() == 82 || (is_token_2022 && data.len() > 165 && data[165] == 1) {
                if read_u32_le(&data, 0) != 0 {
                    cvlr_assert!(!slice32_eq_pubkey(&data, 4, signer_key));
                }
                if read_u32_le(&data, 46) != 0 {
                    cvlr_assert!(!slice32_eq_pubkey(&data, 50, signer_key));
                }
            } else if data.len() >= 165 {
                cvlr_assert!(!slice32_eq_pubkey(&data, 32, signer_key));
                if read_u32_le(&data, 72) != 0 {
                    cvlr_assert!(!slice32_eq_pubkey(&data, 76, signer_key));
                }
                if read_u32_le(&data, 129) != 0 {
                    cvlr_assert!(!slice32_eq_pubkey(&data, 133, signer_key));
                }
            }
        }
    }
}

/// Proves `guard_signer_group` on `[signer, m0, m1]` (with `m1` optionally aliasing `m0`) enforces
/// all 6 `INV-VM-05` invariants through Pinocchio `try_borrow()`: flag validation, sorted-unique
/// ordering (rejecting aliased `m0 == m1`), SOL drain block, SPL Mint (82 B) & Token-2022 Mint
/// (`166 B, data[165] == 1`) authority checks, and SPL Token / Token-2022 Account (`owner`,
/// `delegate`, `close_authority`) checks.
#[rule]
pub fn rule_pinocchio_guard_signer_group_sol_token_mint_and_sorted() {
    let signer_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    let m0_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    let m1_view = maybe_alias_slot(m0_slot);
    let accounts = heap_views([signer_slot.view(), m0_slot.view(), m1_view]);

    let flags: u8 = nondet();
    let allow_bit0 = nondet::<bool>();
    let allowed_mask: u64 = if allow_bit0 { 1u64 } else { 0u64 };

    let res = guard_signer_group(&GuardContext {
        accounts,
        group_start: 1,
        group_len: 2,
        signer: &accounts[0],
        flags,
        allowed_mask,
        fixed_count: 1,
        batch_stride: 0,
        row_base: None,
    });

    if res.is_ok() {
        cvlr_assert!((flags & !GUARD_FLAGS_MASK) == 0);
        if (flags & GUARD_FLAG_REQUIRE_SORTED_UNIQUE) != 0 {
            cvlr_assert!(is_pair_strictly_ascending(
                accounts[1].address().as_array(),
                accounts[2].address().as_array()
            ));
            cvlr_assert!(!pubkey_eq(
                accounts[1].address().as_array(),
                accounts[2].address().as_array()
            ));
        }

        let allow_signer_writable = (flags & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) != 0;
        let signer_key = accounts[0].address().as_array();
        assert_guard_member_safe(&accounts[1], signer_key, allow_signer_writable, allow_bit0);
        assert_guard_member_safe(&accounts[2], signer_key, allow_signer_writable, allow_bit0);
    }
}

/// Non-vacuity reachability check for `guard_signer_group`.
#[rule]
pub fn rule_pinocchio_guard_signer_group_reaches_ok() {
    let signer_key = [0x11u8; 32];
    let other_key = [0x22u8; 32];

    let signer_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    signer_slot.header.address = Address::new_from_array(signer_key);
    signer_slot.header.is_signer = 1;

    let m0_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    m0_slot.header.address = Address::new_from_array([0x30u8; 32]);
    m0_slot.header.owner = Address::new_from_array(TOKEN_PROGRAM_ADDRESS);
    m0_slot.header.is_writable = 1;
    m0_slot.header.data_len = 165;
    m0_slot.data[32..64].copy_from_slice(&other_key);
    m0_slot.data[72..76].copy_from_slice(&0u32.to_le_bytes());
    m0_slot.data[129..133].copy_from_slice(&0u32.to_le_bytes());

    let m1_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    m1_slot.header.address = Address::new_from_array([0x40u8; 32]);
    m1_slot.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
    m1_slot.header.is_writable = 0;
    m1_slot.header.data_len = 0;

    let accounts = heap_views([signer_slot.view(), m0_slot.view(), m1_slot.view()]);
    let res = guard_signer_group(&GuardContext {
        accounts,
        group_start: 1,
        group_len: 2,
        signer: &accounts[0],
        flags: GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
        allowed_mask: 0,
        fixed_count: 1,
        batch_stride: 0,
        row_base: None,
    });
    cvlr_satisfy!(res.is_ok());
}

/// Runs `parse_and_snapshot_with_hasher`, applies symbolic post-execution lamport mutations, and
/// runs `verify_post_conditions_with_hasher` inside a dedicated frame so the 512 B `Snapshots`
/// buffer and `RunError::VmAt` stay out of the rule frame and return only scalar results.
#[inline(never)]
fn eval_trailer_sol_pair(
    buf: &[u8],
    accounts: &mut [AccountView; 2],
    new_l0: u64,
    new_l1: u64,
) -> (bool, bool, u64, u64) {
    let Ok((trailer, snapshots)) = parse_and_snapshot_with_hasher(buf, accounts, |_, _, _| [0u8; 32])
    else {
        return (false, false, 0, 0);
    };
    accounts[0].set_lamports(new_l0);
    accounts[1].set_lamports(new_l1);
    let post0 = accounts[0].lamports();
    let post1 = accounts[1].lamports();
    let ver_ok =
        verify_post_conditions_with_hasher(&trailer, &snapshots, accounts, |_, _, _| [0u8; 32])
            .is_ok();
    (true, ver_ok, post0, post1)
}

#[inline(never)]
fn eval_trailer_sol_single(buf: &[u8], accounts: &mut [AccountView; 1], new_l0: u64) -> (bool, bool) {
    let Ok((trailer, snapshots)) = parse_and_snapshot_with_hasher(buf, accounts, |_, _, _| [0u8; 32])
    else {
        return (false, false);
    };
    accounts[0].set_lamports(new_l0);
    let ver_ok =
        verify_post_conditions_with_hasher(&trailer, &snapshots, accounts, |_, _, _| [0u8; 32])
            .is_ok();
    (true, ver_ok)
}

/// Proves `parse_and_snapshot_with_hasher` + `verify_post_conditions_with_hasher` enforce exact
/// overflow-free `i128` delta (`SolMinDelta`) and `saturating_sub` (`SolMaxDebit`) semantics on a
/// 2-account slice with optional duplicate-account aliasing (`INV-TRAILER-02`, `INV-TRAILER-05`).
#[rule]
pub fn rule_pinocchio_trailer_sol_min_delta_and_max_debit() {
    let a0_slot = AccountSlot::<0>::nondet();
    let a1_view = maybe_alias_slot(a0_slot);
    let accounts = heap_views([a0_slot.view(), a1_view]);

    let min_delta: i64 = nondet();
    let max_debit: u64 = nondet();
    let buf = nondet_bytes::<21>();
    buf[0] = 2;
    buf[1] = PC_SOL_MIN_DELTA;
    buf[2] = 0;
    buf[3..11].copy_from_slice(&min_delta.to_le_bytes());
    buf[11] = PC_SOL_MAX_DEBIT;
    buf[12] = 1;
    buf[13..21].copy_from_slice(&max_debit.to_le_bytes());

    let pre0 = accounts[0].lamports();
    let pre1 = accounts[1].lamports();
    let new_l0: u64 = nondet();
    let new_l1: u64 = nondet();

    let (snap_ok, ver_ok, post0, post1) = eval_trailer_sol_pair(buf, accounts, new_l0, new_l1);
    cvlr_assert!(snap_ok);
    let ok0 = (post0 as i128) - (pre0 as i128) >= (min_delta as i128);
    let ok1 = pre1.saturating_sub(post1) <= max_debit;
    cvlr_assert!(ver_ok == (ok0 && ok1));
}

/// Collision-free stateful 3-slice digest oracle backed by a 128-byte heap scratch buffer.
/// First call records `(a, b, c)` and returns `DIGEST_PRE`; subsequent calls return `DIGEST_PRE`
/// iff `(a, b, c)` matches the recorded slices byte-for-byte, else `DIGEST_DIFF`.
struct ExactAuthorityOracle<'a> {
    recorded: u64,
    a_len: usize,
    b_len: usize,
    c_len: usize,
    buf: &'a mut [u8; 128],
}

const DIGEST_PRE: [u8; 32] = [0xAA; 32];
const DIGEST_DIFF: [u8; 32] = [0x55; 32];

impl<'a> ExactAuthorityOracle<'a> {
    #[inline(always)]
    fn new(buf: &'a mut [u8; 128]) -> Self {
        Self {
            recorded: 0,
            a_len: 0,
            b_len: 0,
            c_len: 0,
            buf,
        }
    }

    #[inline(always)]
    fn hash3(&mut self, a: &[u8], b: &[u8], c: &[u8]) -> [u8; 32] {
        if self.recorded == 0 {
            self.recorded = 1;
            self.a_len = a.len().min(32);
            self.b_len = b.len().min(40);
            self.c_len = c.len().min(48);
            self.buf[..self.a_len].copy_from_slice(&a[..self.a_len]);
            self.buf[32..32 + self.b_len].copy_from_slice(&b[..self.b_len]);
            self.buf[72..72 + self.c_len].copy_from_slice(&c[..self.c_len]);
            DIGEST_PRE
        } else if a.len() == self.a_len
            && b.len() == self.b_len
            && c.len() == self.c_len
            && a == &self.buf[..self.a_len]
            && b == &self.buf[32..32 + self.b_len]
            && c == &self.buf[72..72 + self.c_len]
        {
            DIGEST_PRE
        } else {
            DIGEST_DIFF
        }
    }
}

/// Runs `parse_and_snapshot_with_hasher` on `pre_accounts` followed by
/// `verify_post_conditions_with_hasher` on `post_accounts` using [`ExactAuthorityOracle`],
/// returning `(snap_ok, ver_ok)` as compact scalars.
#[inline(never)]
fn eval_trailer_with_oracle(
    buf: &[u8],
    pre_accounts: &[AccountView],
    post_accounts: &[AccountView],
    oracle_buf: &mut [u8; 128],
) -> (bool, bool) {
    let mut oracle = ExactAuthorityOracle::new(oracle_buf);
    let Ok((trailer, snapshots)) =
        parse_and_snapshot_with_hasher(buf, pre_accounts, |a, b, c| oracle.hash3(a, b, c))
    else {
        return (false, false);
    };
    let ver_ok =
        verify_post_conditions_with_hasher(&trailer, &snapshots, post_accounts, |a, b, c| {
            oracle.hash3(a, b, c)
        })
        .is_ok();
    (true, ver_ok)
}

/// Proves `parse_and_snapshot_with_hasher` + `verify_post_conditions_with_hasher` across all three
/// token post-condition kinds (`TokenMinDelta` including empty System -> ATA, `TokenMaxDebit`
/// rejecting empty System, and `TokenAuthorityUnchanged` covering `owner`, `delegate + state`, and
/// `delegated_amount + close_authority` while allowing `amount` changes) (`INV-TRAILER-02..03`).
#[rule]
pub fn rule_pinocchio_trailer_token_min_delta_max_debit_and_authority() {
    let pre_slot = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
    let post_slot = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
    let pre_accounts = heap_views([pre_slot.view()]);
    let post_accounts = heap_views([post_slot.view()]);

    let pre_owner = *pre_accounts[0].owner().as_array();
    let pre_len = pre_accounts[0].data_len();
    let pre_is_sys_empty = pre_len == 0 && pubkey_eq(&pre_owner, &SYSTEM_PROGRAM_ADDRESS);
    let pre_is_tok = is_spl_token_owner(&pre_owner) && pre_len >= 165;
    let pre_amt = if pre_is_tok {
        read_u64_le(&pre_slot.data, 64)
    } else {
        0
    };

    let post_owner = *post_accounts[0].owner().as_array();
    let post_len = post_accounts[0].data_len();
    let post_is_tok = is_spl_token_owner(&post_owner) && post_len >= 165;
    let post_amt = if post_is_tok {
        read_u64_le(&post_slot.data, 64)
    } else {
        0
    };

    let kind = pick!(
        PC_TOKEN_MIN_DELTA,
        PC_TOKEN_MAX_DEBIT,
        PC_TOKEN_AUTHORITY_UNCHANGED
    );

    let buf = nondet_bytes::<11>();
    let oracle_buf = nondet_bytes::<128>();
    let min_delta: i64 = nondet();
    let max_debit: u64 = nondet();

    let buf_len = if kind == PC_TOKEN_MIN_DELTA {
        buf[0] = 1;
        buf[1] = PC_TOKEN_MIN_DELTA;
        buf[2] = 0;
        buf[3..11].copy_from_slice(&min_delta.to_le_bytes());
        11
    } else if kind == PC_TOKEN_MAX_DEBIT {
        buf[0] = 1;
        buf[1] = PC_TOKEN_MAX_DEBIT;
        buf[2] = 0;
        buf[3..11].copy_from_slice(&max_debit.to_le_bytes());
        11
    } else {
        buf[0] = 1;
        buf[1] = PC_TOKEN_AUTHORITY_UNCHANGED;
        buf[2] = 0;
        3
    };

    let (snap_ok, ver_ok) =
        eval_trailer_with_oracle(&buf[..buf_len], pre_accounts, post_accounts, oracle_buf);

    if kind == PC_TOKEN_MIN_DELTA {
        cvlr_assert!(snap_ok == (pre_is_sys_empty || pre_is_tok));
        if snap_ok {
            let delta_ok = (post_amt as i128) - (pre_amt as i128) >= (min_delta as i128);
            cvlr_assert!(ver_ok == (post_is_tok && delta_ok));
        }
    } else if kind == PC_TOKEN_MAX_DEBIT {
        cvlr_assert!(snap_ok == pre_is_tok);
        if snap_ok {
            let debit_ok = pre_amt.saturating_sub(post_amt) <= max_debit;
            cvlr_assert!(ver_ok == (post_is_tok && debit_ok));
        }
    } else {
        cvlr_assert!(snap_ok == pre_is_tok);
        if snap_ok {
            let auth_same = pre_slot.data[32..64] == post_slot.data[32..64]
                && pre_slot.data[72..109] == post_slot.data[72..109]
                && pre_slot.data[121..165] == post_slot.data[121..165];
            cvlr_assert!(ver_ok == (post_is_tok && auth_same));
        }
    }
}

/// Proves `parse_and_snapshot_with_hasher` + `verify_post_conditions_with_hasher` enforce exact
/// `AccountOwnerIs` and `AccountDataEq` semantics including out-of-bounds / `offset + len`
/// rejection (`INV-TRAILER-04`).
#[rule]
pub fn rule_pinocchio_trailer_owner_is_and_data_eq() {
    let slot = AccountSlot::<64>::nondet();
    let accounts = heap_views([slot.view()]);

    let expected_owner = nondet_pubkey();
    let offset: u16 = nondet();
    let e0: u8 = nondet();
    let e1: u8 = nondet();
    let e2: u8 = nondet();
    let e3: u8 = nondet();

    // 1 (count) + 34 (AccountOwnerIs) + 9 (AccountDataEq with 4-byte expected) = 44 B.
    let buf = nondet_bytes::<44>();
    buf[0] = 2;
    buf[1] = PC_ACCOUNT_OWNER_IS;
    buf[2] = 0;
    buf[3..35].copy_from_slice(&expected_owner);
    buf[35] = PC_ACCOUNT_DATA_EQ;
    buf[36] = 0;
    let off_le = offset.to_le_bytes();
    buf[37] = off_le[0];
    buf[38] = off_le[1];
    buf[39] = 4;
    buf[40] = e0;
    buf[41] = e1;
    buf[42] = e2;
    buf[43] = e3;

    let oracle_buf = nondet_bytes::<128>();
    let (snap_ok, ver_ok) = eval_trailer_with_oracle(buf, accounts, accounts, oracle_buf);
    cvlr_assert!(snap_ok);

    let owner_ok = pubkey_eq(accounts[0].owner().as_array(), &expected_owner);
    let start = usize::from(offset);
    let data_len = accounts[0].data_len();
    let data_ok = match start.checked_add(4) {
        Some(end) if end <= data_len => {
            slot.data[start] == e0
                && slot.data[start + 1] == e1
                && slot.data[start + 2] == e2
                && slot.data[start + 3] == e3
        }
        _ => false,
    };
    cvlr_assert!(ver_ok == (owner_ok && data_ok));
}

#[inline(always)]
fn mul64_u128(a: u64, b: u64) -> u128 {
    let (hi, lo) = mul64(a, b);
    ((hi as u128) << 64) | (lo as u128)
}

/// Proves exact bounds/overflow for `pow10_u64` (`0..=19`), `pow10_u128` (`0..=38`), all four
/// `signed_delta_*` modes, and algebraic cross-multiplication exactness of `mul_div_u64` across
/// `c == 0`, power-of-two, and representative constant divisors (`INV-VM-02`).
#[rule]
pub fn rule_math_mul_div_u64_pow10_and_signed_delta() {
    // 1. pow10_u64 & pow10_u128 inductive exactness and overflow bounds.
    let exp: u64 = nondet();
    match pow10_u64(exp) {
        Ok(v) => {
            cvlr_assert!(exp <= 19);
            cvlr_assert!(v >= 1);
            if exp == 0 {
                cvlr_assert!(v == 1);
            }
            if exp < 19 {
                cvlr_assert!(pow10_u64(exp + 1) == Ok(v * 10));
            }
        }
        Err(e) => {
            cvlr_assert!(e == MathError::ArithmeticOverflow);
            cvlr_assert!(exp > 19);
        }
    }
    match pow10_u128(exp) {
        Ok(v) => {
            cvlr_assert!(exp <= 38);
            cvlr_assert!(v >= 1);
            if exp == 0 {
                cvlr_assert!(v == 1);
            }
            if exp <= 19 {
                cvlr_assert!(pow10_u64(exp) == Ok(v as u64));
            }
            if exp < 38 {
                cvlr_assert!(pow10_u128(exp + 1) == Ok(v * 10));
            }
        }
        Err(e) => {
            cvlr_assert!(e == MathError::ArithmeticOverflow);
            cvlr_assert!(exp > 38);
        }
    }

    // 2. All 4 signed_delta modes match exact mathematical `after - before`.
    let a64: u64 = nondet();
    let b64: u64 = nondet();
    let exact_u64 = (a64 as i128) - (b64 as i128);
    cvlr_assert!(signed_delta_u64_to_i128(a64, b64) == exact_u64);
    match signed_delta_u64_to_i64(a64, b64) {
        Ok(d) => cvlr_assert!((d as i128) == exact_u64),
        Err(e) => {
            cvlr_assert!(e == MathError::ArithmeticOverflow);
            cvlr_assert!(exact_u64 < i64::MIN as i128 || exact_u64 > i64::MAX as i128);
        }
    }

    let ai64: i64 = nondet();
    let bi64: i64 = nondet();
    cvlr_assert!(signed_delta_i64_to_i128(ai64, bi64) == (ai64 as i128) - (bi64 as i128));

    let a128: u128 = nondet();
    let b128: u128 = nondet();
    match signed_delta_u128_to_i128(a128, b128) {
        Ok(d) => {
            if a128 >= b128 {
                let diff = a128 - b128;
                cvlr_assert!(diff <= i128::MAX as u128);
                cvlr_assert!(d >= 0);
                cvlr_assert!((d as u128) == diff);
            } else {
                let diff = b128 - a128;
                cvlr_assert!(diff <= (1u128 << 127));
                cvlr_assert!(d < 0);
                cvlr_assert!(d.unsigned_abs() == diff);
            }
        }
        Err(e) => {
            cvlr_assert!(e == MathError::ArithmeticOverflow);
            if a128 >= b128 {
                cvlr_assert!(a128 - b128 > i128::MAX as u128);
            } else {
                cvlr_assert!(b128 - a128 > (1u128 << 127));
            }
        }
    }

    // 3. `mul_div_u64` exact Euclidean cross-multiplication (zero `__multi3` / `__udivti3`).
    let a: u64 = nondet();
    let b: u64 = nondet();
    let c: u64 = pick!(0u64, 1, 2, 10, 1_000, 1u64 << 32, 1u64 << 63, u64::MAX);
    let round_up: bool = nondet();
    let prod = mul64_u128(a, b);
    let c128 = c as u128;

    match mul_div_u64(a, b, c, round_up) {
        Ok(q) => {
            cvlr_assert!(c > 0);
            let qc = mul64_u128(q, c);
            if !round_up {
                cvlr_assert!(qc <= prod);
                cvlr_assert!(prod - qc < c128);
            } else {
                cvlr_assert!(prod <= qc);
                cvlr_assert!(qc - prod < c128);
            }
        }
        Err(MathError::DivisionByZero) => {
            cvlr_assert!(c == 0);
        }
        Err(MathError::ArithmeticOverflow) => {
            cvlr_assert!(c > 0);
            let max_qc = mul64_u128(u64::MAX, c);
            if !round_up {
                cvlr_assert!(prod >= max_qc + c128);
            } else {
                cvlr_assert!(prod > max_qc);
            }
        }
    }
}

/// Twin (MUST FAIL): claims `guard_signer_group` accepts a writable Token account whose `delegate`
/// equals `signer`.
#[rule]
pub fn rule_twin_pinocchio_guard_allows_token_delegate_drain() {
    let signer_key = [0x11u8; 32];
    let other_key = [0x22u8; 32];

    let signer_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    signer_slot.header.address = Address::new_from_array(signer_key);
    signer_slot.header.is_signer = 1;

    let tok_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    tok_slot.header.address = Address::new_from_array([0x33u8; 32]);
    tok_slot.header.owner = Address::new_from_array(TOKEN_PROGRAM_ADDRESS);
    tok_slot.header.is_writable = 1;
    tok_slot.header.data_len = 165;
    tok_slot.data[32..64].copy_from_slice(&other_key);
    tok_slot.data[72..76].copy_from_slice(&1u32.to_le_bytes());
    tok_slot.data[76..108].copy_from_slice(&signer_key);

    let accounts = heap_views([signer_slot.view(), tok_slot.view()]);
    let res = guard_signer_group(&GuardContext {
        accounts,
        group_start: 1,
        group_len: 1,
        signer: &accounts[0],
        flags: 0,
        allowed_mask: 0,
        fixed_count: 1,
        batch_stride: 0,
        row_base: None,
    });
    cvlr_assert!(res.is_ok());
}

/// Twin (MUST FAIL): claims `guard_signer_group` with `GUARD_FLAG_REQUIRE_SORTED_UNIQUE` accepts
/// an aliased duplicate member (`m1` aliases `m0`).
#[rule]
pub fn rule_twin_pinocchio_guard_allows_duplicate_when_sorted_unique() {
    let signer_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    let m0_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
    m0_slot.header.is_writable = 0;

    let accounts = heap_views([signer_slot.view(), m0_slot.view(), m0_slot.view()]);
    let res = guard_signer_group(&GuardContext {
        accounts,
        group_start: 1,
        group_len: 2,
        signer: &accounts[0],
        flags: GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
        allowed_mask: 0,
        fixed_count: 1,
        batch_stride: 0,
        row_base: None,
    });
    cvlr_assert!(res.is_ok());
}

/// Twin (MUST FAIL): claims `SolMaxDebit` accepts an overdraft of `max_debit + 1`.
#[rule]
pub fn rule_twin_pinocchio_trailer_sol_max_debit_allows_overdraft() {
    let max_debit: u64 = nondet();
    let pre: u64 = nondet();
    cvlr_assume!(max_debit < u64::MAX);
    cvlr_assume!(pre >= max_debit + 1);

    let slot = AccountSlot::<0>::nondet();
    slot.header.lamports = pre;
    let accounts = heap_views([slot.view()]);

    let buf = nondet_bytes::<11>();
    buf[0] = 1;
    buf[1] = PC_SOL_MAX_DEBIT;
    buf[2] = 0;
    buf[3..11].copy_from_slice(&max_debit.to_le_bytes());

    let (snap_ok, ver_ok) = eval_trailer_sol_single(buf, accounts, pre - (max_debit + 1));
    cvlr_assume!(snap_ok);
    cvlr_assert!(ver_ok);
}

/// Twin (MUST FAIL): claims `TokenAuthorityUnchanged` ignores mutations to `close_authority`
/// (`129..165`) between pre-snapshot and post-verification.
#[rule]
pub fn rule_twin_pinocchio_trailer_token_authority_ignores_close_authority() {
    let pre_slot = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
    pre_slot.header.owner = Address::new_from_array(TOKEN_PROGRAM_ADDRESS);
    pre_slot.header.data_len = 165;

    let post_slot = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
    post_slot.header.owner = Address::new_from_array(TOKEN_PROGRAM_ADDRESS);
    post_slot.header.data_len = 165;
    post_slot.data.copy_from_slice(&pre_slot.data);
    // Flip close_authority COption tag bit inside `129..165`.
    post_slot.data[129] = pre_slot.data[129] ^ 1;

    let pre_accounts = heap_views([pre_slot.view()]);
    let post_accounts = heap_views([post_slot.view()]);

    let buf = nondet_bytes::<3>();
    buf[0] = 1;
    buf[1] = PC_TOKEN_AUTHORITY_UNCHANGED;
    buf[2] = 0;

    let oracle_buf = nondet_bytes::<128>();
    let (snap_ok, ver_ok) = eval_trailer_with_oracle(buf, pre_accounts, post_accounts, oracle_buf);
    cvlr_assume!(snap_ok);
    cvlr_assert!(ver_ok);
}

#[cfg(all(test, feature = "rt"))]
mod tests {
    use super::*;
    use ballista_common::template::trailer::{
        capture_pre_snapshot, AccountSnapshotInput, PostCondition,
    };

    fn mk_token_data(
        owner: [u8; 32],
        amount: u64,
        delegate: Option<[u8; 32]>,
        close_auth: Option<[u8; 32]>,
    ) -> [u8; 165] {
        let mut d = [0u8; 165];
        d[32..64].copy_from_slice(&owner);
        d[64..72].copy_from_slice(&amount.to_le_bytes());
        if let Some(del) = delegate {
            d[72..76].copy_from_slice(&1u32.to_le_bytes());
            d[76..108].copy_from_slice(&del);
        }
        d[108] = 1;
        if let Some(cl) = close_auth {
            d[129..133].copy_from_slice(&1u32.to_le_bytes());
            d[133..165].copy_from_slice(&cl);
        }
        d
    }

    fn mk_mint_data(mint_auth: Option<[u8; 32]>, freeze_auth: Option<[u8; 32]>) -> [u8; 82] {
        let mut d = [0u8; 82];
        if let Some(m) = mint_auth {
            d[0..4].copy_from_slice(&1u32.to_le_bytes());
            d[4..36].copy_from_slice(&m);
        }
        if let Some(f) = freeze_auth {
            d[46..50].copy_from_slice(&1u32.to_le_bytes());
            d[50..82].copy_from_slice(&f);
        }
        d
    }

    #[test]
    fn rt_sound_guard_trailer_and_math_rules_run_without_panic() {
        rule_pinocchio_guard_signer_group_sol_token_mint_and_sorted();
        rule_pinocchio_trailer_sol_min_delta_and_max_debit();
        rule_pinocchio_trailer_token_min_delta_max_debit_and_authority();
        rule_pinocchio_trailer_owner_is_and_data_eq();
        rule_math_mul_div_u64_pow10_and_signed_delta();
    }

    #[test]
    fn guard_signer_group_blocks_sol_drain_close_authority_mint_and_duplicates() {
        let signer = [0x11; 32];
        let other = [0x22; 32];

        let signer_slot = AccountSlot::<GUARD_SLOT_DATA>::nondet();
        signer_slot.header.address = Address::new_from_array(signer);
        signer_slot.header.is_signer = 1;
        signer_slot.header.is_writable = 1;
        signer_slot.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);

        // VM-07: writable SOL alias to signer MUST fail unless ALLOW_SIGNER_WRITABLE or allowed_mask.
        let sol_alias = heap_views([signer_slot.view(), signer_slot.view()]);
        assert!(guard_signer_group(&GuardContext {
            accounts: sol_alias,
            group_start: 1,
            group_len: 1,
            signer: &sol_alias[0],
            flags: 0,
            allowed_mask: 0,
            fixed_count: 1,
            batch_stride: 0,
            row_base: None,
        })
        .is_err());
        assert!(guard_signer_group(&GuardContext {
            accounts: sol_alias,
            group_start: 1,
            group_len: 1,
            signer: &sol_alias[0],
            flags: GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
            allowed_mask: 0,
            fixed_count: 1,
            batch_stride: 0,
            row_base: None,
        })
        .is_ok());

        // VM-06: close_authority == signer (and owner/delegate) rejected on SPL Token & Token-2022.
        for (prog, data) in [
            (TOKEN_PROGRAM_ADDRESS, mk_token_data(signer, 10, None, None)),
            (TOKEN_PROGRAM_ADDRESS, mk_token_data(other, 10, Some(signer), None)),
            (TOKEN_PROGRAM_ADDRESS, mk_token_data(other, 10, None, Some(signer))),
            (TOKEN_2022_PROGRAM_ADDRESS, mk_token_data(other, 10, None, Some(signer))),
        ] {
            let tok = AccountSlot::<GUARD_SLOT_DATA>::nondet();
            tok.header.address = Address::new_from_array([0x33; 32]);
            tok.header.owner = Address::new_from_array(prog);
            tok.header.is_writable = 1;
            tok.header.data_len = 165;
            tok.data[..165].copy_from_slice(&data);
            let accts = heap_views([signer_slot.view(), tok.view()]);
            assert!(guard_signer_group(&GuardContext {
                accounts: accts,
                group_start: 1,
                group_len: 1,
                signer: &accts[0],
                flags: 0,
                allowed_mask: 0,
                fixed_count: 1,
                batch_stride: 0,
                row_base: None,
            })
            .is_err());
        }

        // SPL Mint (82B) & Token-2022 extended Mint (166B, data[165] == 1) rejected.
        let mint_bytes = mk_mint_data(Some(signer), None);
        let t22_mint = AccountSlot::<GUARD_SLOT_DATA>::nondet();
        t22_mint.header.address = Address::new_from_array([0x44; 32]);
        t22_mint.header.owner = Address::new_from_array(TOKEN_2022_PROGRAM_ADDRESS);
        t22_mint.header.is_writable = 1;
        t22_mint.header.data_len = 166;
        t22_mint.data[..82].copy_from_slice(&mint_bytes);
        t22_mint.data[165] = 1;
        let mint_accts = heap_views([signer_slot.view(), t22_mint.view()]);
        assert!(guard_signer_group(&GuardContext {
            accounts: mint_accts,
            group_start: 1,
            group_len: 1,
            signer: &mint_accts[0],
            flags: 0,
            allowed_mask: 0,
            fixed_count: 1,
            batch_stride: 0,
            row_base: None,
        })
        .is_err());

        // VM-05: sorted-unique rejects duplicate (`prev == next`) and reversed pairs.
        let m0 = AccountSlot::<GUARD_SLOT_DATA>::nondet();
        m0.header.address = Address::new_from_array([0x50; 32]);
        m0.header.is_writable = 0;
        let m1 = AccountSlot::<GUARD_SLOT_DATA>::nondet();
        m1.header.address = Address::new_from_array([0x60; 32]);
        m1.header.is_writable = 0;

        assert!(!is_pair_strictly_ascending(&[0x50; 32], &[0x50; 32]));
        assert!(is_pair_strictly_ascending(&[0x50; 32], &[0x60; 32]));

        let dup_accts = heap_views([signer_slot.view(), m0.view(), m0.view()]);
        assert!(guard_signer_group(&GuardContext {
            accounts: dup_accts,
            group_start: 1,
            group_len: 2,
            signer: &dup_accts[0],
            flags: GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
            allowed_mask: 0,
            fixed_count: 1,
            batch_stride: 0,
            row_base: None,
        })
        .is_err());

        let sorted_accts = heap_views([signer_slot.view(), m0.view(), m1.view()]);
        assert!(guard_signer_group(&GuardContext {
            accounts: sorted_accts,
            group_start: 1,
            group_len: 2,
            signer: &sorted_accts[0],
            flags: GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
            allowed_mask: 0,
            fixed_count: 1,
            batch_stride: 0,
            row_base: None,
        })
        .is_ok());
    }

    #[test]
    fn trailer_handlers_enforce_all_seven_kinds_and_kill_mutants() {
        let owner = [0xAA; 32];
        let expected_owner = [0xBB; 32];
        let wrong_owner = [0xCC; 32];

        // TRL-02: SolMaxDebit exact boundary vs overdraft by 1.
        let sol = AccountSlot::<0>::nondet();
        sol.header.lamports = 1_000;
        let sol_views = heap_views([sol.view()]);
        let sol_buf = nondet_bytes::<11>();
        sol_buf[0] = 1;
        sol_buf[1] = PC_SOL_MAX_DEBIT;
        sol_buf[2] = 0;
        sol_buf[3..11].copy_from_slice(&250u64.to_le_bytes());
        let (tr_sol, sn_sol) =
            parse_and_snapshot_with_hasher(sol_buf, sol_views, |_, _, _| [0; 32]).unwrap();
        sol_views[0].set_lamports(750); // exact max_debit
        assert!(verify_post_conditions_with_hasher(&tr_sol, &sn_sol, sol_views, |_, _, _| [0; 32])
            .is_ok());
        sol_views[0].set_lamports(749); // max_debit + 1 overdraft
        assert!(verify_post_conditions_with_hasher(&tr_sol, &sn_sol, sol_views, |_, _, _| [0; 32])
            .is_err());

        // TRL-03: TokenMaxDebit MUST reject empty System-owned pre-account (both pure + Pinocchio).
        let empty_sys = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
        empty_sys.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
        empty_sys.header.data_len = 0;
        assert!(capture_pre_snapshot(
            PostCondition::TokenMaxDebit {
                account_index: 0,
                max_debit: 10,
            },
            AccountSnapshotInput {
                lamports: 0,
                owner: &SYSTEM_PROGRAM_ADDRESS,
                data: &[],
            },
            |_, _, _| [0; 32],
        )
        .is_err());
        let empty_views = heap_views([empty_sys.view()]);
        let tmd_buf = nondet_bytes::<11>();
        tmd_buf[0] = 1;
        tmd_buf[1] = PC_TOKEN_MAX_DEBIT;
        tmd_buf[2] = 0;
        tmd_buf[3..11].copy_from_slice(&10u64.to_le_bytes());
        assert!(parse_and_snapshot_with_hasher(tmd_buf, empty_views, |_, _, _| [0; 32]).is_err());

        // TokenMinDelta accepts empty System pre-account -> newly created ATA with >= min_delta.
        let tmin_buf = nondet_bytes::<11>();
        tmin_buf[0] = 1;
        tmin_buf[1] = PC_TOKEN_MIN_DELTA;
        tmin_buf[2] = 0;
        tmin_buf[3..11].copy_from_slice(&100u64.to_le_bytes());
        let (tr_tmin, sn_tmin) =
            parse_and_snapshot_with_hasher(tmin_buf, empty_views, |_, _, _| [0; 32]).unwrap();
        let post_ata = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
        post_ata.header.owner = Address::new_from_array(TOKEN_PROGRAM_ADDRESS);
        post_ata.header.data_len = 165;
        post_ata.data.copy_from_slice(&mk_token_data(owner, 100, None, None));
        let post_ata_views = heap_views([post_ata.view()]);
        assert!(
            verify_post_conditions_with_hasher(&tr_tmin, &sn_tmin, post_ata_views, |_, _, _| [0; 32])
                .is_ok()
        );

        // TRL-04: TokenAuthorityUnchanged rejects close_authority mutation, allows amount change.
        let tok_pre = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
        tok_pre.header.owner = Address::new_from_array(TOKEN_2022_PROGRAM_ADDRESS);
        tok_pre.header.data_len = 165;
        tok_pre.data.copy_from_slice(&mk_token_data(owner, 500, None, None));

        let tok_amt_only = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
        tok_amt_only.header.owner = Address::new_from_array(TOKEN_2022_PROGRAM_ADDRESS);
        tok_amt_only.header.data_len = 165;
        tok_amt_only.data.copy_from_slice(&mk_token_data(owner, 999, None, None));

        let tok_close_mut = AccountSlot::<TOKEN_SLOT_DATA>::nondet();
        tok_close_mut.header.owner = Address::new_from_array(TOKEN_2022_PROGRAM_ADDRESS);
        tok_close_mut.header.data_len = 165;
        tok_close_mut
            .data
            .copy_from_slice(&mk_token_data(owner, 999, None, Some([0xEE; 32])));

        let auth_buf = nondet_bytes::<3>();
        auth_buf[0] = 1;
        auth_buf[1] = PC_TOKEN_AUTHORITY_UNCHANGED;
        auth_buf[2] = 0;

        let obuf = nondet_bytes::<128>();
        let mut oracle = ExactAuthorityOracle::new(obuf);
        let pre_tok_views = heap_views([tok_pre.view()]);
        let (tr_auth, sn_auth) =
            parse_and_snapshot_with_hasher(auth_buf, pre_tok_views, |a, b, c| oracle.hash3(a, b, c))
                .unwrap();

        let ok_tok_views = heap_views([tok_amt_only.view()]);
        assert!(verify_post_conditions_with_hasher(
            &tr_auth,
            &sn_auth,
            ok_tok_views,
            |a, b, c| oracle.hash3(a, b, c)
        )
        .is_ok());

        let bad_tok_views = heap_views([tok_close_mut.view()]);
        assert!(verify_post_conditions_with_hasher(
            &tr_auth,
            &sn_auth,
            bad_tok_views,
            |a, b, c| oracle.hash3(a, b, c)
        )
        .is_err());

        // TRL-05: AccountOwnerIs mismatch MUST fail; match + AccountDataEq passes.
        let acct_ok = AccountSlot::<64>::nondet();
        acct_ok.header.owner = Address::new_from_array(expected_owner);
        acct_ok.header.data_len = 8;
        acct_ok.data[2..6].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);

        let acct_bad_owner = AccountSlot::<64>::nondet();
        acct_bad_owner.header.owner = Address::new_from_array(wrong_owner);
        acct_bad_owner.header.data_len = 8;
        acct_bad_owner.data[2..6].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);

        let od_buf = nondet_bytes::<44>();
        od_buf[0] = 2;
        od_buf[1] = PC_ACCOUNT_OWNER_IS;
        od_buf[2] = 0;
        od_buf[3..35].copy_from_slice(&expected_owner);
        od_buf[35] = PC_ACCOUNT_DATA_EQ;
        od_buf[36] = 0;
        od_buf[37..39].copy_from_slice(&2u16.to_le_bytes());
        od_buf[39] = 4;
        od_buf[40..44].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);

        let ok_views = heap_views([acct_ok.view()]);
        let (tr_od, sn_od) =
            parse_and_snapshot_with_hasher(od_buf, ok_views, |_, _, _| [0; 32]).unwrap();
        assert!(
            verify_post_conditions_with_hasher(&tr_od, &sn_od, ok_views, |_, _, _| [0; 32]).is_ok()
        );
        let bad_owner_views = heap_views([acct_bad_owner.view()]);
        assert!(verify_post_conditions_with_hasher(
            &tr_od,
            &sn_od,
            bad_owner_views,
            |_, _, _| [0; 32]
        )
        .is_err());
    }

    #[test]
    fn math_host_boundary_checks_kill_round_up_and_signed_delta_mutants() {
        // VM-03: mul_div_u64 round_up & overflow boundaries.
        assert_eq!(mul_div_u64(5, 3, 2, false), Ok(7));
        assert_eq!(mul_div_u64(5, 3, 2, true), Ok(8));
        assert_eq!(mul_div_u64(6, 3, 2, true), Ok(9));
        assert_eq!(mul_div_u64(1, 1, 0, false), Err(MathError::DivisionByZero));
        assert_eq!(
            mul_div_u64(u64::MAX, u64::MAX, u64::MAX - 1, true),
            Err(MathError::ArithmeticOverflow)
        );
        assert_eq!(mul_div_u64(u64::MAX, 1, 1, true), Ok(u64::MAX));

        // VM-04: signed_delta_u128_to_i128 exact i128::MIN and overflow boundaries.
        assert_eq!(signed_delta_u128_to_i128(0, 1u128 << 127), Ok(i128::MIN));
        assert_eq!(
            signed_delta_u128_to_i128(0, (1u128 << 127) + 1),
            Err(MathError::ArithmeticOverflow)
        );
        assert_eq!(signed_delta_u128_to_i128(i128::MAX as u128, 0), Ok(i128::MAX));
        assert_eq!(
            signed_delta_u128_to_i128(1u128 << 127, 0),
            Err(MathError::ArithmeticOverflow)
        );

        // pow10 boundaries.
        assert_eq!(pow10_u64(0), Ok(1));
        assert_eq!(pow10_u64(19), Ok(10_000_000_000_000_000_000));
        assert_eq!(pow10_u64(20), Err(MathError::ArithmeticOverflow));
        assert_eq!(pow10_u128(38), Ok(100_000_000_000_000_000_000_000_000_000_000_000_000));
        assert_eq!(pow10_u128(39), Err(MathError::ArithmeticOverflow));
    }
}
