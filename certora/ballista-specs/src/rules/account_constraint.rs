//! `AccountConstraint` v2 (16 B) CVLR rules (`ballista_common::kernel::check_account_constraint_ex`).
//!
//! Proves `ACCOUNT_VAULT_SIGNER` matching against `active_vault`, `SIGNER`/`WRITABLE`/`EXECUTABLE`,
//! pinned address, 2-owner (`owner_a_index || owner_b_index`), minimum data length, 1..=8B
//! discriminator pin, and `BVM2`'s SVM rule that `ACCOUNT_STRICT_READONLY` NEVER rejects a
//! transaction-wide writable account at constraint-check time (enforcement lives in CPI checks).

use ballista_common::kernel::check_account_constraint_ex;
use ballista_common::template::*;
use cvlr::prelude::*;

use super::util::{nondet_pubkey, pubkey_eq};

/// Proves `check_account_constraint_ex` enforces `ACCOUNT_VAULT_SIGNER`, `ACCOUNT_SIGNER`,
/// `ACCOUNT_WRITABLE`, `ACCOUNT_EXECUTABLE`, pinned address, dual owner pins (`owner_a` or
/// `owner_b`), minimum data length, and 4-byte discriminator match.
#[rule]
pub fn rule_account_constraint_enforces_flags_vault_owners_and_disc() {
    let flags: u8 = nondet();
    cvlr_assume!((flags & !ACCOUNT_FLAGS_MASK) == 0);
    let pin_addr: bool = nondet();
    let pin_owners: bool = nondet();
    let check_disc: bool = nondet();
    let min_len: u32 = nondet();
    cvlr_assume!(min_len <= 16);

    let constraint = AccountConstraint {
        flags,
        address_index: if pin_addr { 0 } else { NO_INDEX },
        owner_a_index: if pin_owners { 1 } else { NO_INDEX },
        owner_b_index: if pin_owners { 2 } else { NO_INDEX },
        min_data_len_le: min_len.to_le_bytes(),
        disc_offset_le: 0u16.to_le_bytes(),
        disc_blob_offset_le: 0u16.to_le_bytes(),
        disc_len: if check_disc { 4 } else { 0 },
        reserved: [0; 3],
    };

    let pk0 = PubkeyRecord { bytes: nondet_pubkey() };
    let pk1 = PubkeyRecord { bytes: nondet_pubkey() };
    let pk2 = PubkeyRecord { bytes: nondet_pubkey() };
    let pubkeys = [pk0, pk1, pk2];

    let blob: [u8; 4] = [nondet(), nondet(), nondet(), nondet()];
    let data_buf: [u8; 8] = [
        nondet(),
        nondet(),
        nondet(),
        nondet(),
        nondet(),
        nondet(),
        nondet(),
        nondet(),
    ];
    let data_len: usize = nondet();
    cvlr_assume!(data_len <= 8);
    let data = &data_buf[..data_len];

    let is_signer: bool = nondet();
    let is_writable: bool = nondet();
    let is_executable: bool = nondet();
    let address = nondet_pubkey();
    let owner = nondet_pubkey();
    let has_vault: bool = nondet();
    let active_vault = nondet_pubkey();
    let vault_opt = if has_vault { Some(&active_vault) } else { None };

    let accepted = check_account_constraint_ex(
        &constraint,
        is_signer,
        is_writable,
        is_executable,
        &address,
        &owner,
        data,
        &pubkeys,
        &blob,
        vault_opt,
    );

    if accepted {
        if (flags & ACCOUNT_VAULT_SIGNER) != 0 {
            cvlr_assert!(has_vault);
            cvlr_assert!(pubkey_eq(&address, &active_vault));
        }
        if (flags & ACCOUNT_SIGNER) != 0 {
            cvlr_assert!(is_signer);
        }
        if (flags & ACCOUNT_WRITABLE) != 0 {
            cvlr_assert!(is_writable);
        }
        if (flags & ACCOUNT_EXECUTABLE) != 0 {
            cvlr_assert!(is_executable);
        }
        if pin_addr {
            cvlr_assert!(pubkey_eq(&address, &pk0.bytes));
        }
        if pin_owners {
            cvlr_assert!(pubkey_eq(&owner, &pk1.bytes) || pubkey_eq(&owner, &pk2.bytes));
        }
        cvlr_assert!(data_len >= min_len as usize);
        if check_disc {
            cvlr_assert!(data_len >= 4);
            cvlr_assert!(data[0] == blob[0]);
            cvlr_assert!(data[1] == blob[1]);
            cvlr_assert!(data[2] == blob[2]);
            cvlr_assert!(data[3] == blob[3]);
        }
    }
}

/// Proves `ACCOUNT_STRICT_READONLY` NEVER rejects a transaction-wide writable account during
/// constraint validation (Solana unions writability across instructions in a transaction).
#[rule]
pub fn rule_account_constraint_strict_ro_allows_tx_writable() {
    let constraint = AccountConstraint {
        flags: ACCOUNT_STRICT_READONLY,
        address_index: NO_INDEX,
        owner_a_index: NO_INDEX,
        owner_b_index: NO_INDEX,
        min_data_len_le: [0; 4],
        disc_offset_le: [0; 2],
        disc_blob_offset_le: [0; 2],
        disc_len: 0,
        reserved: [0; 3],
    };
    let address = nondet_pubkey();
    let owner = nondet_pubkey();
    let ok = check_account_constraint_ex(
        &constraint,
        false,
        true,
        false,
        &address,
        &owner,
        &[],
        &[],
        &[],
        None,
    );
    cvlr_assert!(ok);
}

#[rule]
pub fn rule_account_constraint_reaches_vault_signer_acceptance() {
    let constraint = AccountConstraint {
        flags: ACCOUNT_VAULT_SIGNER,
        address_index: NO_INDEX,
        owner_a_index: NO_INDEX,
        owner_b_index: NO_INDEX,
        min_data_len_le: [0; 4],
        disc_offset_le: [0; 2],
        disc_blob_offset_le: [0; 2],
        disc_len: 0,
        reserved: [0; 3],
    };
    let address = nondet_pubkey();
    let owner = nondet_pubkey();
    let vault = nondet_pubkey();
    let ok = check_account_constraint_ex(
        &constraint,
        false,
        false,
        false,
        &address,
        &owner,
        &[],
        &[],
        &[],
        Some(&vault),
    );
    cvlr_satisfy!(ok);
}

/// Twin (MUST FAIL): claims `ACCOUNT_VAULT_SIGNER` accepts an account whose address differs from
/// `active_vault`.
#[rule]
pub fn rule_account_constraint_twin_accepts_wrong_vault() {
    let constraint = AccountConstraint {
        flags: ACCOUNT_VAULT_SIGNER,
        address_index: NO_INDEX,
        owner_a_index: NO_INDEX,
        owner_b_index: NO_INDEX,
        min_data_len_le: [0; 4],
        disc_offset_le: [0; 2],
        disc_blob_offset_le: [0; 2],
        disc_len: 0,
        reserved: [0; 3],
    };
    let address = nondet_pubkey();
    let owner = nondet_pubkey();
    let vault = nondet_pubkey();
    cvlr_assume!(!pubkey_eq(&address, &vault));
    let ok = check_account_constraint_ex(
        &constraint,
        false,
        false,
        false,
        &address,
        &owner,
        &[],
        &[],
        &[],
        Some(&vault),
    );
    cvlr_assert!(ok);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_constraint_v2_and_vault_signer_host_checks() {
        let vault = [0xAA; 32];
        let other = [0xBB; 32];
        let vc = AccountConstraint {
            flags: ACCOUNT_VAULT_SIGNER,
            address_index: NO_INDEX,
            owner_a_index: NO_INDEX,
            owner_b_index: NO_INDEX,
            min_data_len_le: [0; 4],
            disc_offset_le: [0; 2],
            disc_blob_offset_le: [0; 2],
            disc_len: 0,
            reserved: [0; 3],
        };
        assert!(check_account_constraint_ex(
            &vc,
            false,
            false,
            false,
            &vault,
            &[0; 32],
            &[],
            &[],
            &[],
            Some(&vault)
        ));
        assert!(!check_account_constraint_ex(
            &vc,
            false,
            false,
            false,
            &other,
            &[0; 32],
            &[],
            &[],
            &[],
            Some(&vault)
        ));
        assert!(!check_account_constraint_ex(
            &vc,
            false,
            false,
            false,
            &vault,
            &[0; 32],
            &[],
            &[],
            &[],
            None
        ));

        rule_account_constraint_enforces_flags_vault_owners_and_disc();
        rule_account_constraint_strict_ro_allows_tx_writable();
    }
}
