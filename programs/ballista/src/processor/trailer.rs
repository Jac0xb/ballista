//! Caller-attached Lighthouse v2 post-condition trailer pre-snapshot and post-verification.
//!
//! All 16 snapshots live in a fixed `16 × 32B = 512B` stack array inside an `#[inline(never)]`
//! wrapper entered ONLY when `RUN_FLAG_HAS_TRAILER` is set — costing 0B stack and 0 CU on runs
//! without a trailer.

use ballista_common::template::{
    trailer::{
        evaluate_post_condition, is_spl_token_owner, read_spl_token_amount, token_authority_slices,
        AccountSnapshotInput, TrailerSnapshot,
    },
    PostCondition, PostConditionTrailer, MAX_POST_CONDITIONS, SYSTEM_PROGRAM_ADDRESS,
};
use pinocchio::AccountView;

use super::execute::{RunError, RunResult};
use crate::{
    error::BallistaError,
    utils::hash::{pubkey_eq, sha256_slices3},
};

/// Stack-allocated pre-execution snapshots (`16 × 32B = 512B`).
pub struct Snapshots {
    entries: [[u8; 32]; MAX_POST_CONDITIONS],
}

impl Snapshots {
    #[inline(always)]
    const fn zeroed() -> Self {
        Self {
            entries: [[0u8; 32]; MAX_POST_CONDITIONS],
        }
    }

    #[inline(always)]
    fn set_u64(&mut self, index: usize, value: u64) {
        self.entries[index][..8].copy_from_slice(&value.to_le_bytes());
    }

    #[inline(always)]
    fn get_u64(&self, index: usize) -> u64 {
        let b = &self.entries[index];
        u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
    }
}

/// Parses the caller-attached trailer against `runtime_accounts.len()` and captures pre-state
/// before instruction 0 executes.
#[inline(never)]
pub fn parse_and_snapshot<'data>(
    trailer_bytes: &'data [u8],
    runtime_accounts: &[AccountView],
) -> RunResult<(PostConditionTrailer<'data>, Snapshots)> {
    parse_and_snapshot_inner(trailer_bytes, runtime_accounts, sha256_slices3)
}

/// Verifies every post-condition against post-execution account state (before emitting `BEV2`).
#[inline(never)]
pub fn verify_post_conditions(
    trailer: &PostConditionTrailer<'_>,
    snapshots: &Snapshots,
    runtime_accounts: &[AccountView],
) -> RunResult<()> {
    verify_post_conditions_inner(trailer, snapshots, runtime_accounts, sha256_slices3)
}

/// Exposes [`parse_and_snapshot_inner`] with an injectable 3-slice hasher for formal verification.
#[cfg(feature = "spec-api")]
#[inline(always)]
pub fn parse_and_snapshot_with_hasher<'data, F>(
    trailer_bytes: &'data [u8],
    runtime_accounts: &[AccountView],
    hash3: F,
) -> RunResult<(PostConditionTrailer<'data>, Snapshots)>
where
    F: FnMut(&[u8], &[u8], &[u8]) -> [u8; 32],
{
    parse_and_snapshot_inner(trailer_bytes, runtime_accounts, hash3)
}

/// Exposes [`verify_post_conditions_inner`] with an injectable 3-slice hasher for formal verification.
#[cfg(feature = "spec-api")]
#[inline(always)]
pub fn verify_post_conditions_with_hasher<F>(
    trailer: &PostConditionTrailer<'_>,
    snapshots: &Snapshots,
    runtime_accounts: &[AccountView],
    hash3: F,
) -> RunResult<()>
where
    F: FnMut(&[u8], &[u8], &[u8]) -> [u8; 32],
{
    verify_post_conditions_inner(trailer, snapshots, runtime_accounts, hash3)
}

#[inline(always)]
fn parse_and_snapshot_inner<'data, F>(
    trailer_bytes: &'data [u8],
    runtime_accounts: &[AccountView],
    mut hash3: F,
) -> RunResult<(PostConditionTrailer<'data>, Snapshots)>
where
    F: FnMut(&[u8], &[u8], &[u8]) -> [u8; 32],
{
    let trailer = PostConditionTrailer::parse_for_accounts(trailer_bytes, runtime_accounts.len())
        .map_err(|err| RunError::VmAt(BallistaError::InvalidPostCondition, err.context()))?;

    let mut snapshots = Snapshots::zeroed();
    for (idx, cond) in trailer.iter().enumerate() {
        let acct = runtime_accounts
            .get(cond.account_index() as usize)
            .ok_or(RunError::VmAt(BallistaError::InvalidPostCondition, idx as u16))?;
        match cond {
            PostCondition::SolMinDelta { .. } | PostCondition::SolMaxDebit { .. } => {
                snapshots.set_u64(idx, acct.lamports());
            }
            PostCondition::TokenMinDelta { .. } => {
                let amount = if acct.is_data_empty()
                    && pubkey_eq(acct.owner().as_array(), &SYSTEM_PROGRAM_ADDRESS)
                {
                    0
                } else {
                    read_token_amount(acct)
                        .ok_or(RunError::VmAt(BallistaError::PostConditionFailed, idx as u16))?
                };
                snapshots.set_u64(idx, amount);
            }
            PostCondition::TokenMaxDebit { .. } => {
                let amount = read_token_amount(acct)
                    .ok_or(RunError::VmAt(BallistaError::PostConditionFailed, idx as u16))?;
                snapshots.set_u64(idx, amount);
            }
            PostCondition::TokenAuthorityUnchanged { .. } => {
                let hash = hash_token_authority_with(acct, &mut hash3)
                    .ok_or(RunError::VmAt(BallistaError::PostConditionFailed, idx as u16))?;
                snapshots.entries[idx] = hash;
            }
            PostCondition::AccountOwnerIs { .. } | PostCondition::AccountDataEq { .. } => {}
        }
    }

    Ok((trailer, snapshots))
}

#[inline(always)]
fn verify_post_conditions_inner<F>(
    trailer: &PostConditionTrailer<'_>,
    snapshots: &Snapshots,
    runtime_accounts: &[AccountView],
    mut hash3: F,
) -> RunResult<()>
where
    F: FnMut(&[u8], &[u8], &[u8]) -> [u8; 32],
{
    for (idx, cond) in trailer.iter().enumerate() {
        let fail = || RunError::VmAt(BallistaError::PostConditionFailed, idx as u16);
        let acct = runtime_accounts
            .get(cond.account_index() as usize)
            .ok_or_else(fail)?;
        match cond {
            PostCondition::SolMinDelta { .. } | PostCondition::SolMaxDebit { .. } => {
                let post = AccountSnapshotInput {
                    lamports: acct.lamports(),
                    owner: acct.owner().as_array(),
                    data: &[],
                };
                if !evaluate_post_condition(
                    cond,
                    TrailerSnapshot::U64(snapshots.get_u64(idx)),
                    post,
                    &mut hash3,
                ) {
                    return Err(fail());
                }
            }
            PostCondition::TokenMinDelta { .. } | PostCondition::TokenMaxDebit { .. } => {
                let owner = acct.owner().as_array();
                if !is_spl_token_owner(owner) {
                    return Err(fail());
                }
                let data = acct.try_borrow().map_err(|_| fail())?;
                let post = AccountSnapshotInput {
                    lamports: 0,
                    owner,
                    data: &data,
                };
                if !evaluate_post_condition(
                    cond,
                    TrailerSnapshot::U64(snapshots.get_u64(idx)),
                    post,
                    &mut hash3,
                ) {
                    return Err(fail());
                }
            }
            PostCondition::TokenAuthorityUnchanged { .. } => {
                let owner = acct.owner().as_array();
                if !is_spl_token_owner(owner) {
                    return Err(fail());
                }
                let data = acct.try_borrow().map_err(|_| fail())?;
                let post = AccountSnapshotInput {
                    lamports: 0,
                    owner,
                    data: &data,
                };
                if !evaluate_post_condition(
                    cond,
                    TrailerSnapshot::Hash(snapshots.entries[idx]),
                    post,
                    &mut hash3,
                ) {
                    return Err(fail());
                }
            }
            PostCondition::AccountOwnerIs { .. } => {
                let post = AccountSnapshotInput {
                    lamports: 0,
                    owner: acct.owner().as_array(),
                    data: &[],
                };
                if !evaluate_post_condition(cond, TrailerSnapshot::None, post, &mut hash3) {
                    return Err(fail());
                }
            }
            PostCondition::AccountDataEq { .. } => {
                let data = acct.try_borrow()?;
                let post = AccountSnapshotInput {
                    lamports: 0,
                    owner: acct.owner().as_array(),
                    data: &data,
                };
                if !evaluate_post_condition(cond, TrailerSnapshot::None, post, &mut hash3) {
                    return Err(fail());
                }
            }
        }
    }
    Ok(())
}

#[inline(always)]
fn read_token_amount(acct: &AccountView) -> Option<u64> {
    let owner = acct.owner().as_array();
    if !is_spl_token_owner(owner) {
        return None;
    }
    let data = acct.try_borrow().ok()?;
    read_spl_token_amount(owner, &data)
}

/// Hashes `owner(32..64) || delegate+state(72..109) || delegated_amount+close_authority(121..165)`.
#[inline(always)]
fn hash_token_authority_with<F>(acct: &AccountView, hash3: &mut F) -> Option<[u8; 32]>
where
    F: FnMut(&[u8], &[u8], &[u8]) -> [u8; 32],
{
    let owner = acct.owner().as_array();
    if !is_spl_token_owner(owner) {
        return None;
    }
    let data = acct.try_borrow().ok()?;
    let (a, b, c) = token_authority_slices(owner, &data)?;
    Some(hash3(a, b, c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballista_common::template::{
        encode_post_conditions, POST_CONDITION_FRAMING_CONTEXT, TOKEN_2022_PROGRAM_ADDRESS,
        TOKEN_PROGRAM_ADDRESS,
    };
    use crate::processor::execute::tests_support::TestAccount;

    fn token_bytes(owner: [u8; 32], amount: u64, delegate_tag: u32, close_tag: u32) -> [u8; 165] {
        let mut d = [0u8; 165];
        d[32..64].copy_from_slice(&owner);
        d[64..72].copy_from_slice(&amount.to_le_bytes());
        d[72..76].copy_from_slice(&delegate_tag.to_le_bytes());
        d[108] = 1; // initialized
        d[129..133].copy_from_slice(&close_tag.to_le_bytes());
        d
    }

    #[test]
    fn enforces_all_seven_post_conditions_with_exact_indices() {
        let owner = [0xAA; 32];
        let expected_owner = [0xBB; 32];
        let expected_data = [0xDE, 0xAD, 0xBE, 0xEF];

        let mut a0 = TestAccount::new([1; 32], SYSTEM_PROGRAM_ADDRESS, false, true, 1_000, &[]);
        let mut a1 = TestAccount::new([2; 32], SYSTEM_PROGRAM_ADDRESS, false, true, 5_000, &[]);
        // Empty system account that becomes an ATA during execution (TokenMinDelta).
        let mut a2 = TestAccount::new([3; 32], SYSTEM_PROGRAM_ADDRESS, false, true, 0, &[]);
        let mut a3 = TestAccount::new(
            [4; 32],
            TOKEN_PROGRAM_ADDRESS,
            false,
            true,
            0,
            &token_bytes(owner, 500, 0, 0),
        );
        let mut a4 = TestAccount::new(
            [5; 32],
            TOKEN_2022_PROGRAM_ADDRESS,
            false,
            true,
            0,
            &token_bytes(owner, 200, 0, 0),
        );
        let mut a5 = TestAccount::new([6; 32], expected_owner, false, false, 0, &[]);
        let mut a6 = TestAccount::new([7; 32], expected_owner, false, false, 0, &[0, 0, 0xDE, 0xAD, 0xBE, 0xEF]);

        let conds = [
            PostCondition::SolMinDelta {
                account_index: 0,
                min_delta: 250,
            },
            PostCondition::SolMaxDebit {
                account_index: 1,
                max_debit: 300,
            },
            PostCondition::TokenMinDelta {
                account_index: 2,
                min_delta: 100,
            },
            PostCondition::TokenMaxDebit {
                account_index: 3,
                max_debit: 50,
            },
            PostCondition::TokenAuthorityUnchanged { account_index: 4 },
            PostCondition::AccountOwnerIs {
                account_index: 5,
                expected_owner: &expected_owner,
            },
            PostCondition::AccountDataEq {
                account_index: 6,
                offset: 2,
                expected: &expected_data,
            },
        ];
        let bytes = encode_post_conditions(&conds).unwrap();

        let pre_views = [
            a0.view(),
            a1.view(),
            a2.view(),
            a3.view(),
            a4.view(),
            a5.view(),
            a6.view(),
        ];
        let (trailer, snapshots) = parse_and_snapshot(&bytes, &pre_views).unwrap();

        // Simulate post-execution state transitions.
        let mut a0_post = TestAccount::new([1; 32], SYSTEM_PROGRAM_ADDRESS, false, true, 1_250, &[]);
        let mut a1_post = TestAccount::new([2; 32], SYSTEM_PROGRAM_ADDRESS, false, true, 4_700, &[]);
        let mut a2_post = TestAccount::new(
            [3; 32],
            TOKEN_PROGRAM_ADDRESS,
            false,
            true,
            0,
            &token_bytes(owner, 100, 0, 0),
        );
        let mut a3_post = TestAccount::new(
            [4; 32],
            TOKEN_PROGRAM_ADDRESS,
            false,
            true,
            0,
            &token_bytes(owner, 450, 0, 0),
        );
        // Amount changed (200 -> 999), authorities unchanged -> MUST pass!
        let mut a4_post = TestAccount::new(
            [5; 32],
            TOKEN_2022_PROGRAM_ADDRESS,
            false,
            true,
            0,
            &token_bytes(owner, 999, 0, 0),
        );
        let post_views = [
            a0_post.view(),
            a1_post.view(),
            a2_post.view(),
            a3_post.view(),
            a4_post.view(),
            a5.view(),
            a6.view(),
        ];
        assert_eq!(verify_post_conditions(&trailer, &snapshots, &post_views), Ok(()));

        // Mutate delegate tag on account 4 -> fails at index 4!
        let mut a4_bad = TestAccount::new(
            [5; 32],
            TOKEN_2022_PROGRAM_ADDRESS,
            false,
            true,
            0,
            &token_bytes(owner, 999, 1, 0),
        );
        let bad_views = [
            a0_post.view(),
            a1_post.view(),
            a2_post.view(),
            a3_post.view(),
            a4_bad.view(),
            a5.view(),
            a6.view(),
        ];
        assert_eq!(
            verify_post_conditions(&trailer, &snapshots, &bad_views),
            Err(RunError::VmAt(BallistaError::PostConditionFailed, 4))
        );

        // Empty trailer fails with 0xFFFF framing context.
        assert_eq!(
            parse_and_snapshot(&[], &pre_views).err(),
            Some(RunError::VmAt(
                BallistaError::InvalidPostCondition,
                POST_CONDITION_FRAMING_CONTEXT
            ))
        );
    }
}
