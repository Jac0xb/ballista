//! `OP_GUARD_SIGNER_GROUP` anti-drain scanner for forwarded account groups.
//!
//! Scans every writable member of a runtime account group against a declared signer slot,
//! rejecting SOL debits (`member == signer`), SPL Token / Token-2022 account authorities
//! (`owner`, `delegate`, `close_authority`), and SPL Mint authorities (`mint_authority`,
//! `freeze_authority`), unless the member's address matches an account permitted by
//! `allowed_mask`. Optionally enforces strict lexicographical ordering (`members[k] < members[k+1]`).

use ballista_common::template::{
    GUARD_FLAGS_MASK, GUARD_FLAG_ALLOW_SIGNER_WRITABLE, GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
    TOKEN_2022_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS,
};
use pinocchio::AccountView;

use super::execute::RunResult;
use crate::{error::BallistaError, utils::hash::pubkey_eq};

/// Inputs to [`guard_signer_group`], packed into a single reference for SBF register efficiency.
pub struct GuardContext<'a> {
    pub accounts: &'a [AccountView],
    pub group_start: usize,
    pub group_len: usize,
    pub signer: &'a AccountView,
    pub flags: u8,
    pub allowed_mask: u64,
    pub fixed_count: usize,
    pub batch_stride: usize,
    pub row_base: Option<usize>,
}

/// Runs `OP_GUARD_SIGNER_GROUP`.
#[inline(never)]
pub fn guard_signer_group(ctx: &GuardContext<'_>) -> RunResult<()> {
    if (ctx.flags & !GUARD_FLAGS_MASK) != 0 {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let end = ctx
        .group_start
        .checked_add(ctx.group_len)
        .ok_or(BallistaError::InvalidRuntimeAccount)?;
    let members = ctx
        .accounts
        .get(ctx.group_start..end)
        .ok_or(BallistaError::InvalidRuntimeAccount)?;

    if (ctx.flags & GUARD_FLAG_REQUIRE_SORTED_UNIQUE) != 0 {
        for pair in members.windows(2) {
            if pair[0].address().as_ref() >= pair[1].address().as_ref() {
                return Err(BallistaError::SignerGroupViolation.into());
            }
        }
    }

    let allow_signer_writable = (ctx.flags & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) != 0;
    let signer_key = ctx.signer.address().as_array();

    for member in members {
        if !member.is_writable() {
            continue;
        }
        let member_key = member.address().as_array();
        if is_allowed_in_mask(
            member_key,
            ctx.allowed_mask,
            ctx.accounts,
            ctx.fixed_count,
            ctx.batch_stride,
            ctx.row_base,
        ) {
            continue;
        }

        if !allow_signer_writable && pubkey_eq(member_key, signer_key) {
            return Err(BallistaError::SignerGroupViolation.into());
        }

        let owner = member.owner().as_array();
        let is_token = pubkey_eq(owner, &TOKEN_PROGRAM_ADDRESS);
        let is_token_2022 = !is_token && pubkey_eq(owner, &TOKEN_2022_PROGRAM_ADDRESS);
        if is_token || is_token_2022 {
            let data = member.try_borrow()?;
            if data.len() == 82 || (is_token_2022 && data.len() > 165 && data[165] == 1) {
                // SPL Mint (82B) or Token-2022 Mint with extensions (`AccountType::Mint == 1`).
                if has_coption_key(&data, 0, signer_key) || has_coption_key(&data, 46, signer_key) {
                    return Err(BallistaError::SignerGroupViolation.into());
                }
            } else if data.len() >= 165 {
                // SPL Token / Token-2022 Account (`owner` at 32..64, `delegate` at 72..108,
                // `close_authority` at 129..165).
                if slice_eq_32(&data[32..64], signer_key)
                    || has_coption_key(&data, 72, signer_key)
                    || has_coption_key(&data, 129, signer_key)
                {
                    return Err(BallistaError::SignerGroupViolation.into());
                }
            }
        }
    }

    Ok(())
}

#[inline(always)]
fn is_allowed_in_mask(
    member_key: &[u8; 32],
    mut mask: u64,
    accounts: &[AccountView],
    fixed_count: usize,
    batch_stride: usize,
    row_base: Option<usize>,
) -> bool {
    while mask != 0 {
        let bit = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let runtime_idx = if bit < fixed_count {
            bit
        } else if let Some(base) = row_base {
            let off = bit - fixed_count;
            if off < batch_stride {
                base + off
            } else {
                continue;
            }
        } else {
            continue;
        };
        if let Some(allowed) = accounts.get(runtime_idx) {
            if pubkey_eq(member_key, allowed.address().as_array()) {
                return true;
            }
        }
    }
    false
}

/// Checks an SPL `COption<Pubkey>` at `offset..offset+36`: tag (`u32` LE) != 0 and key == `target`.
#[inline(always)]
fn has_coption_key(data: &[u8], offset: usize, target: &[u8; 32]) -> bool {
    let tag = u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]);
    tag != 0 && slice_eq_32(&data[offset + 4..offset + 36], target)
}

#[inline(always)]
fn slice_eq_32(slice: &[u8], expected: &[u8; 32]) -> bool {
    let Ok(arr): Result<&[u8; 32], _> = slice.try_into() else {
        return false;
    };
    pubkey_eq(arr, expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processor::execute::{tests_support::TestAccount, RunError};

    fn make_token_account(
        owner: [u8; 32],
        delegate: Option<[u8; 32]>,
        close_auth: Option<[u8; 32]>,
    ) -> [u8; 165] {
        let mut data = [0u8; 165];
        data[32..64].copy_from_slice(&owner);
        if let Some(d) = delegate {
            data[72..76].copy_from_slice(&1u32.to_le_bytes());
            data[76..108].copy_from_slice(&d);
        }
        if let Some(c) = close_auth {
            data[129..133].copy_from_slice(&1u32.to_le_bytes());
            data[133..165].copy_from_slice(&c);
        }
        data
    }

    fn make_mint(mint_auth: Option<[u8; 32]>, freeze_auth: Option<[u8; 32]>) -> [u8; 82] {
        let mut data = [0u8; 82];
        if let Some(m) = mint_auth {
            data[0..4].copy_from_slice(&1u32.to_le_bytes());
            data[4..36].copy_from_slice(&m);
        }
        if let Some(f) = freeze_auth {
            data[46..50].copy_from_slice(&1u32.to_le_bytes());
            data[50..82].copy_from_slice(&f);
        }
        data
    }

    #[test]
    fn rejects_sol_debit_token_owner_delegate_close_auth_and_mint_auth() {
        let signer_key = [0x11; 32];
        let other_key = [0x22; 32];

        // 1. Writable signer in group rejected unless ALLOW_SIGNER_WRITABLE or in allowed_mask.
        let mut signer = TestAccount::new(signer_key, [0; 32], true, true, 1000, &[]);
        let mut allowed_ata = TestAccount::new([0x33; 32], TOKEN_PROGRAM_ADDRESS, false, true, 0, &make_token_account(signer_key, None, None));
        let mut group_signer_copy = TestAccount::new(signer_key, [0; 32], false, true, 1000, &[]);
        let accounts = [signer.view(), allowed_ata.view(), group_signer_copy.view()];

        let res = guard_signer_group(&GuardContext {
            accounts: &accounts,
            group_start: 2,
            group_len: 1,
            signer: &accounts[0],
            flags: 0,
            allowed_mask: 0,
            fixed_count: 2,
            batch_stride: 0,
            row_base: None,
        });
        assert_eq!(res, Err(RunError::Vm(BallistaError::SignerGroupViolation)));

        // Allowed with ALLOW_SIGNER_WRITABLE flag.
        assert_eq!(
            guard_signer_group(&GuardContext {
                accounts: &accounts,
                group_start: 2,
                group_len: 1,
                signer: &accounts[0],
                flags: GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
                allowed_mask: 0,
                fixed_count: 2,
                batch_stride: 0,
                row_base: None,
            }),
            Ok(())
        );

        // Allowed via allowed_mask bit 0 (signer slot).
        assert_eq!(
            guard_signer_group(&GuardContext {
                accounts: &accounts,
                group_start: 2,
                group_len: 1,
                signer: &accounts[0],
                flags: 0,
                allowed_mask: 1 << 0,
                fixed_count: 2,
                batch_stride: 0,
                row_base: None,
            }),
            Ok(())
        );

        // 2. Token owner, delegate, close_authority all rejected unless allowed.
        for (idx, data) in [
            make_token_account(signer_key, None, None),
            make_token_account(other_key, Some(signer_key), None),
            make_token_account(other_key, None, Some(signer_key)),
        ]
        .iter()
        .enumerate()
        {
            let mut s = TestAccount::new(signer_key, [0; 32], true, false, 0, &[]);
            let mut tok = TestAccount::new([0x40 + idx as u8; 32], TOKEN_PROGRAM_ADDRESS, false, true, 0, data);
            let mut tok_ro = TestAccount::new([0x50 + idx as u8; 32], TOKEN_2022_PROGRAM_ADDRESS, false, false, 0, data);
            let accts = [s.view(), tok.view(), tok_ro.view()];

            // Writable token account rejected.
            assert_eq!(
                guard_signer_group(&GuardContext {
                    accounts: &accts,
                    group_start: 1,
                    group_len: 1,
                    signer: &accts[0],
                    flags: 0,
                    allowed_mask: 0,
                    fixed_count: 1,
                    batch_stride: 0,
                    row_base: None,
                }),
                Err(RunError::Vm(BallistaError::SignerGroupViolation)),
                "case {idx}"
            );
            // Read-only token account allowed!
            assert_eq!(
                guard_signer_group(&GuardContext {
                    accounts: &accts,
                    group_start: 2,
                    group_len: 1,
                    signer: &accts[0],
                    flags: 0,
                    allowed_mask: 0,
                    fixed_count: 1,
                    batch_stride: 0,
                    row_base: None,
                }),
                Ok(()),
                "ro case {idx}"
            );
        }

        // 3. Mint authority & freeze authority rejected on 82B mint.
        for data in [make_mint(Some(signer_key), None), make_mint(None, Some(signer_key))] {
            let mut s = TestAccount::new(signer_key, [0; 32], true, false, 0, &[]);
            let mut mint = TestAccount::new([0x60; 32], TOKEN_2022_PROGRAM_ADDRESS, false, true, 0, &data);
            let accts = [s.view(), mint.view()];
            assert_eq!(
                guard_signer_group(&GuardContext {
                    accounts: &accts,
                    group_start: 1,
                    group_len: 1,
                    signer: &accts[0],
                    flags: 0,
                    allowed_mask: 0,
                    fixed_count: 1,
                    batch_stride: 0,
                    row_base: None,
                }),
                Err(RunError::Vm(BallistaError::SignerGroupViolation))
            );
        }
    }

    #[test]
    fn sorted_unique_flag_rejects_unsorted_and_duplicate_members() {
        let mut s = TestAccount::new([0x99; 32], [0; 32], true, false, 0, &[]);
        let mut a = TestAccount::new([0x01; 32], [0; 32], false, false, 0, &[]);
        let mut b = TestAccount::new([0x02; 32], [0; 32], false, false, 0, &[]);
        let mut b_dup = TestAccount::new([0x02; 32], [0; 32], false, false, 0, &[]);

        // Strictly sorted -> OK.
        let sorted = [s.view(), a.view(), b.view()];
        assert_eq!(
            guard_signer_group(&GuardContext {
                accounts: &sorted,
                group_start: 1,
                group_len: 2,
                signer: &sorted[0],
                flags: GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
                allowed_mask: 0,
                fixed_count: 1,
                batch_stride: 0,
                row_base: None,
            }),
            Ok(())
        );

        // Duplicate -> violation.
        let dup = [s.view(), b.view(), b_dup.view()];
        assert_eq!(
            guard_signer_group(&GuardContext {
                accounts: &dup,
                group_start: 1,
                group_len: 2,
                signer: &dup[0],
                flags: GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
                allowed_mask: 0,
                fixed_count: 1,
                batch_stride: 0,
                row_base: None,
            }),
            Err(RunError::Vm(BallistaError::SignerGroupViolation))
        );

        // Reverse order -> violation.
        let rev = [s.view(), b.view(), a.view()];
        assert_eq!(
            guard_signer_group(&GuardContext {
                accounts: &rev,
                group_start: 1,
                group_len: 2,
                signer: &rev[0],
                flags: GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
                allowed_mask: 0,
                fixed_count: 1,
                batch_stride: 0,
                row_base: None,
            }),
            Err(RunError::Vm(BallistaError::SignerGroupViolation))
        );
    }

    #[test]
    fn guards_non_tx_signer_vault_pda_slot_against_sol_and_token_drain() {
        let vault_key = [0x77; 32];
        let mut vault_pda = TestAccount::new(vault_key, [0; 32], false, true, 10_000, &[]);
        let mut allowed_ata = TestAccount::new(
            [0x88; 32],
            TOKEN_PROGRAM_ADDRESS,
            false,
            true,
            0,
            &make_token_account(vault_key, None, None),
        );
        let mut rogue_ata = TestAccount::new(
            [0x89; 32],
            TOKEN_PROGRAM_ADDRESS,
            false,
            true,
            0,
            &make_token_account(vault_key, None, None),
        );
        let mut vault_dup = TestAccount::new(vault_key, [0; 32], false, true, 10_000, &[]);

        // Allowed ATA in group passes when bit 1 is whitelisted.
        let ok_accts = [vault_pda.view(), allowed_ata.view(), allowed_ata.view()];
        assert_eq!(
            guard_signer_group(&GuardContext {
                accounts: &ok_accts,
                group_start: 2,
                group_len: 1,
                signer: &ok_accts[0],
                flags: 0,
                allowed_mask: 1 << 1,
                fixed_count: 2,
                batch_stride: 0,
                row_base: None,
            }),
            Ok(())
        );

        // Rogue vault-owned writable ATA rejected even though vault_pda.is_signer() == false!
        let bad_ata = [vault_pda.view(), allowed_ata.view(), rogue_ata.view()];
        assert_eq!(
            guard_signer_group(&GuardContext {
                accounts: &bad_ata,
                group_start: 2,
                group_len: 1,
                signer: &bad_ata[0],
                flags: 0,
                allowed_mask: 1 << 1,
                fixed_count: 2,
                batch_stride: 0,
                row_base: None,
            }),
            Err(RunError::Vm(BallistaError::SignerGroupViolation))
        );

        // Writable vault_pda alias in group rejected (SOL debit protection).
        let bad_sol = [vault_pda.view(), allowed_ata.view(), vault_dup.view()];
        assert_eq!(
            guard_signer_group(&GuardContext {
                accounts: &bad_sol,
                group_start: 2,
                group_len: 1,
                signer: &bad_sol[0],
                flags: 0,
                allowed_mask: 1 << 1,
                fixed_count: 2,
                batch_stride: 0,
                row_base: None,
            }),
            Err(RunError::Vm(BallistaError::SignerGroupViolation))
        );
    }
}
