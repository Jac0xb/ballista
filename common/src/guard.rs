//! Pure `#![forbid(unsafe_code)]` anti-drain and sorted-unique predicates for
//! `OP_GUARD_SIGNER_GROUP` (`INV-VM-05`).
//!
//! Shared between the on-chain `ballista` executor (`processor/guard.rs`), Kani harnesses, and
//! Certora specifications.

#![forbid(unsafe_code)]

use crate::template::{TOKEN_2022_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS};

/// Reasons `OP_GUARD_SIGNER_GROUP` rejects a forwarded account group or member.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardError {
    InvalidFlags,
    NotSortedUnique,
    SignerWritableViolation,
    MintAuthorityViolation,
    TokenAuthorityViolation,
}

/// Fast 4×`u64` constant-size pubkey equality without `bcmp` calls or `unsafe`.
#[inline(always)]
fn pubkey_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let w0 = u64::from_ne_bytes([a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]])
        ^ u64::from_ne_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    let w1 = u64::from_ne_bytes([a[8], a[9], a[10], a[11], a[12], a[13], a[14], a[15]])
        ^ u64::from_ne_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]);
    let w2 = u64::from_ne_bytes([a[16], a[17], a[18], a[19], a[20], a[21], a[22], a[23]])
        ^ u64::from_ne_bytes([b[16], b[17], b[18], b[19], b[20], b[21], b[22], b[23]]);
    let w3 = u64::from_ne_bytes([a[24], a[25], a[26], a[27], a[28], a[29], a[30], a[31]])
        ^ u64::from_ne_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]]);
    (w0 | w1 | w2 | w3) == 0
}

#[inline(always)]
fn slice_eq_32(slice: &[u8], expected: &[u8; 32]) -> bool {
    let Ok(arr): Result<&[u8; 32], _> = slice.try_into() else {
        return false;
    };
    pubkey_eq(arr, expected)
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

/// Returns `true` iff `prev < next` lexicographically (strictly ascending, rejecting duplicates).
#[inline(always)]
pub fn is_pair_strictly_ascending(prev: &[u8; 32], next: &[u8; 32]) -> bool {
    prev < next
}

/// Returns `true` iff `keys` is strictly sorted in ascending lexicographical order (no duplicates).
#[inline(always)]
pub fn is_strictly_sorted_unique(keys: &[&[u8; 32]]) -> bool {
    keys.windows(2)
        .all(|pair| is_pair_strictly_ascending(pair[0], pair[1]))
}

/// Returns `true` iff `owner` is SPL Token or SPL Token-2022.
#[inline(always)]
pub fn is_token_program_owner(owner: &[u8; 32]) -> bool {
    pubkey_eq(owner, &TOKEN_PROGRAM_ADDRESS) || pubkey_eq(owner, &TOKEN_2022_PROGRAM_ADDRESS)
}

/// Inspects an SPL Token or Token-2022 account or mint buffer against `signer_key`:
/// - SPL Mint (`data.len() == 82`) or Token-2022 Mint with extensions (`data.len() > 165 && data[165] == 1`):
///   rejects [`GuardError::MintAuthorityViolation`] if `mint_authority` (`0..36`) or
///   `freeze_authority` (`46..82`) is `Some(signer_key)`.
/// - SPL Token / Token-2022 Account (`data.len() >= 165`, not a Token-2022 Mint):
///   rejects [`GuardError::TokenAuthorityViolation`] if `owner` (`32..64`) `== signer_key`, or
///   `delegate` (`72..108`) or `close_authority` (`129..165`) is `Some(signer_key)`.
#[inline(always)]
pub fn check_token_member_data(
    is_token_2022: bool,
    data: &[u8],
    signer_key: &[u8; 32],
) -> Result<(), GuardError> {
    if data.len() == 82 || (is_token_2022 && data.len() > 165 && data[165] == 1) {
        if has_coption_key(data, 0, signer_key) || has_coption_key(data, 46, signer_key) {
            return Err(GuardError::MintAuthorityViolation);
        }
    } else if data.len() >= 165
        && (slice_eq_32(&data[32..64], signer_key)
            || has_coption_key(data, 72, signer_key)
            || has_coption_key(data, 129, signer_key))
    {
        return Err(GuardError::TokenAuthorityViolation);
    }
    Ok(())
}

/// Pure single-member authorization predicate for `OP_GUARD_SIGNER_GROUP`.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
pub fn check_signer_group_member(
    member_key: &[u8; 32],
    member_owner: &[u8; 32],
    is_writable: bool,
    is_allowed: bool,
    allow_signer_writable: bool,
    signer_key: &[u8; 32],
    data: Option<&[u8]>,
) -> Result<(), GuardError> {
    if !is_writable || is_allowed {
        return Ok(());
    }
    if !allow_signer_writable && pubkey_eq(member_key, signer_key) {
        return Err(GuardError::SignerWritableViolation);
    }
    let is_token = pubkey_eq(member_owner, &TOKEN_PROGRAM_ADDRESS);
    let is_token_2022 = !is_token && pubkey_eq(member_owner, &TOKEN_2022_PROGRAM_ADDRESS);
    if is_token || is_token_2022 {
        if let Some(bytes) = data {
            check_token_member_data(is_token_2022, bytes, signer_key)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::SYSTEM_PROGRAM_ADDRESS;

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
    fn sorted_unique_checks_strict_ordering() {
        let a = [1u8; 32];
        let b = [2u8; 32];
        let c = [3u8; 32];
        assert!(is_strictly_sorted_unique(&[]));
        assert!(is_strictly_sorted_unique(&[&a]));
        assert!(is_strictly_sorted_unique(&[&a, &b, &c]));
        assert!(!is_strictly_sorted_unique(&[&a, &a]));
        assert!(!is_strictly_sorted_unique(&[&b, &a]));
        assert!(!is_strictly_sorted_unique(&[&a, &c, &b]));
    }

    #[test]
    fn checks_sol_mint_token_and_token2022_extensions() {
        let signer = [0x11; 32];
        let other = [0x22; 32];
        let member = [0x33; 32];

        assert!(is_token_program_owner(&TOKEN_PROGRAM_ADDRESS));
        assert!(is_token_program_owner(&TOKEN_2022_PROGRAM_ADDRESS));
        assert!(!is_token_program_owner(&SYSTEM_PROGRAM_ADDRESS));

        // Writable signer rejected unless allow_signer_writable or is_allowed.
        assert_eq!(
            check_signer_group_member(
                &signer,
                &SYSTEM_PROGRAM_ADDRESS,
                true,
                false,
                false,
                &signer,
                None,
            ),
            Err(GuardError::SignerWritableViolation)
        );
        assert_eq!(
            check_signer_group_member(
                &signer,
                &SYSTEM_PROGRAM_ADDRESS,
                true,
                false,
                true,
                &signer,
                None,
            ),
            Ok(())
        );
        assert_eq!(
            check_signer_group_member(
                &signer,
                &SYSTEM_PROGRAM_ADDRESS,
                true,
                true,
                false,
                &signer,
                None,
            ),
            Ok(())
        );

        // SPL Token account: owner / delegate / close_authority rejected.
        for data in [
            make_token_account(signer, None, None),
            make_token_account(other, Some(signer), None),
            make_token_account(other, None, Some(signer)),
        ] {
            assert_eq!(
                check_signer_group_member(
                    &member,
                    &TOKEN_PROGRAM_ADDRESS,
                    true,
                    false,
                    false,
                    &signer,
                    Some(&data),
                ),
                Err(GuardError::TokenAuthorityViolation)
            );
            assert_eq!(
                check_signer_group_member(
                    &member,
                    &TOKEN_PROGRAM_ADDRESS,
                    false,
                    false,
                    false,
                    &signer,
                    Some(&data),
                ),
                Ok(())
            );
        }

        // SPL Mint (82B) & Token-2022 Mint with extensions (166B, data[165] == 1).
        for mint in [make_mint(Some(signer), None), make_mint(None, Some(signer))] {
            assert_eq!(
                check_token_member_data(false, &mint, &signer),
                Err(GuardError::MintAuthorityViolation)
            );
            let mut ext_mint = [0u8; 166];
            ext_mint[..82].copy_from_slice(&mint);
            ext_mint[165] = 1;
            assert_eq!(
                check_token_member_data(true, &ext_mint, &signer),
                Err(GuardError::MintAuthorityViolation)
            );
            // Same layout with data[165] == 2 (Account) checks token offsets, not mint offsets.
            ext_mint[165] = 2;
            assert_eq!(check_token_member_data(true, &ext_mint, &signer), Ok(()));
        }
    }
}
