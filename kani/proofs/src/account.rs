//! `TemplateAccountHeader` v3 (128 B), `GrantAccountHeader` v1 (200 B + `0..=128 B` state), and
//! `FeeConfigHeader` v1 (88 B) zero-copy parsing and invariant Kani harnesses.

use ballista_common::template::*;

use crate::cover;
use crate::sym::{any, any_address, any_range, eq_bytes32};

const TEMPLATE_ACCT_BOUND: usize = TEMPLATE_ACCOUNT_HEADER_LEN + 16;
const GRANT_ACCT_BOUND: usize = GRANT_ACCOUNT_HEADER_LEN + 16;
const FEE_CONFIG_ACCT_BOUND: usize = 96;

/// Proves `TemplateAccount::parse`, `split_template_account_mut`, and
/// `TemplateAccount::finalized_unchecked` never panic, enforce 128-byte v3 invariants, and NEVER
/// allow an uploading template to reach `finalized_unchecked` or `finalized_program`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(34))]
pub fn proof_template_account_parse_and_fast_path() {
    #[inline(always)]
    fn check_template_slice(data: &mut [u8]) {
        let len = data.len();
        let full = TemplateAccount::parse(data);
        let fast = TemplateAccount::finalized_unchecked(data);

        if let Ok(account) = full {
            let h = account.header();
            assert_eq!(h.discriminator(), TEMPLATE_ACCOUNT_DISCRIMINATOR);
            assert_eq!(h.version(), TEMPLATE_ACCOUNT_VERSION);
            assert_eq!(h.flags() & !TEMPLATE_FLAGS_MASK, 0);
            assert_eq!(account.payload().len(), h.payload_len());
            assert!(h.written_len() <= h.payload_len());
            assert_eq!(TEMPLATE_ACCOUNT_HEADER_LEN + account.payload().len(), len);
            if h.is_finalized() {
                assert_eq!(h.written_len(), h.payload_len());
                assert_eq!(h.manifest().cap_flags() & !CAP_FLAGS_MASK, 0);
                assert_eq!((h.manifest().cap_flags() & CAP_IMMUTABLE) != 0, h.is_immutable());
                assert!(h.manifest().worst_case_vm_cu() <= MAX_WORST_CASE_VM_CU);
            } else {
                assert!(fast.is_none());
                assert_eq!(account.finalized_program().err(), Some(TemplateAccountError::NotFinalized));
                cover!(true, "uploading template rejected by finalized fast path");
            }
        }

        if len > 2 && data[2] != TEMPLATE_STATE_FINALIZED {
            assert!(fast.is_none());
        }

        if let Ok((header, payload)) = split_template_account_mut(data) {
            assert_eq!(header.discriminator(), TEMPLATE_ACCOUNT_DISCRIMINATOR);
            assert_eq!(header.version(), TEMPLATE_ACCOUNT_VERSION);
            assert_eq!(payload.len(), header.payload_len());
            assert_eq!(TEMPLATE_ACCOUNT_HEADER_LEN + payload.len(), len);
        }
    }

    if any::<bool>() {
        // Part A: Representative slice-length classes spanning short (`0`, `127`), exact
        // header (`128`), and payload (`129`, `136`, `144`) over 100% unconstrained symbolic bytes
        // in a single `check_template_slice` call (avoids 6× duplicate symex inlining).
        let mut bytes: [u8; TEMPLATE_ACCT_BOUND] = any();
        let data: &mut [u8] = match any_range(0, 5) {
            0 => &mut bytes[..0],
            1 => &mut bytes[..TEMPLATE_ACCOUNT_HEADER_LEN - 1],
            2 => &mut bytes[..TEMPLATE_ACCOUNT_HEADER_LEN],
            3 => &mut bytes[..TEMPLATE_ACCOUNT_HEADER_LEN + 1],
            4 => &mut bytes[..TEMPLATE_ACCOUNT_HEADER_LEN + 8],
            _ => &mut bytes[..TEMPLATE_ACCOUNT_HEADER_LEN + 16],
        };
        check_template_slice(data);
        return;
    }

    // Part B: Concrete valid 52-byte `ProgramHeader + 1 word` payload attached to a 100% symbolic
    // 128-byte `TemplateAccountHeader`. Exercises `finalized_program()` <-> `finalized_unchecked()`
    // pointer agreement AND kills `VER-06` (`TEMPLATE_STATE_UPLOADING` in `finalized_unchecked`)
    // without triggering symbolic `% 12` / `% 6` division circuits in `ProgramView::parse`.
    const VALID_PROG_LEN: usize = PROGRAM_HEADER_LEN + 4;
    let prog_hdr = ProgramHeader::new(
        0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
    )
    .expect("minimal program header fits");
    let hdr_bytes: [u8; TEMPLATE_ACCOUNT_HEADER_LEN] = any();
    let code_word: [u8; 4] = any();
    let mut buf180 = [0u8; TEMPLATE_ACCOUNT_HEADER_LEN + VALID_PROG_LEN];
    buf180[..TEMPLATE_ACCOUNT_HEADER_LEN].copy_from_slice(&hdr_bytes);
    buf180[TEMPLATE_ACCOUNT_HEADER_LEN..TEMPLATE_ACCOUNT_HEADER_LEN + PROGRAM_HEADER_LEN]
        .copy_from_slice(prog_hdr.as_bytes());
    buf180[TEMPLATE_ACCOUNT_HEADER_LEN + PROGRAM_HEADER_LEN..].copy_from_slice(&code_word);

    let full180 = TemplateAccount::parse(&buf180);
    let fast180 = TemplateAccount::finalized_unchecked(&buf180);

    // If byte 2 (state) is not `TEMPLATE_STATE_FINALIZED`, `finalized_unchecked` ALWAYS returns None.
    if buf180[2] != TEMPLATE_STATE_FINALIZED {
        assert!(fast180.is_none());
    }

    if let Ok(account) = full180 {
        let h = account.header();
        if !h.is_finalized() {
            assert!(fast180.is_none());
            assert_eq!(account.finalized_program().err(), Some(TemplateAccountError::NotFinalized));
        } else if let Ok(prog) = account.finalized_program() {
            let (fast_h, fast_p) = fast180.expect("fast path agrees on valid finalized template");
            assert!(core::ptr::eq(fast_h, h));
            assert!(core::ptr::eq(fast_p.header, prog.header));
            cover!(true, "finalized fast path agrees with full parse");
        }
    }
}

/// Proves `GrantAccount::parse` and `split_grant_account_mut` never panic across symbolic headers
/// (representative concrete lengths up to `216 B`) plus explicit `MAX_GRANT_STATE_LEN`
/// (`128`/`129 B`) boundaries, strictly enforcing all 7 `GrantAccountHeader` invariants.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(34))]
pub fn proof_grant_account_parse_enforces_all_7_invariants() {
    #[inline(always)]
    fn check_grant_slice(data: &mut [u8]) {
        let len = data.len();
        let parsed = GrantAccount::parse(data);
        let parsed_ok = parsed.is_ok();
        if let Ok(grant) = parsed {
            let h = grant.header();
            // Invariant 1: length >= 200, disc == 2, ver == 1.
            assert!(len >= GRANT_ACCOUNT_HEADER_LEN);
            assert_eq!(h.discriminator(), GRANT_ACCOUNT_DISCRIMINATOR);
            assert_eq!(h.version(), GRANT_ACCOUNT_VERSION);
            // Invariant 2: flags mask & reserved0 zeroed.
            assert_eq!(h.flags() & !GRANT_FLAGS_MASK, 0);
            assert!(
                data[10] == 0
                    && data[11] == 0
                    && data[12] == 0
                    && data[13] == 0
                    && data[14] == 0
                    && data[15] == 0
            );
            // Invariant 3: state_len <= 128 and exact account size `200 + state_len`.
            assert!(h.state_len() <= MAX_GRANT_STATE_LEN);
            assert_eq!(grant.state().len(), h.state_len());
            assert_eq!(len, GRANT_ACCOUNT_HEADER_LEN + h.state_len());
            // Invariant 4: expiry_ts >= 0.
            assert!(h.expiry_ts() >= 0);
            // Invariant 5: AUTO_CLOSE_ON_EXHAUST => max_runs > 0.
            assert!(!h.auto_close_on_exhaust() || h.max_runs() > 0);
            // Invariant 6: PUBLIC_DELEGATE <=> delegate == [0; 32].
            assert_eq!(h.is_public_delegate(), eq_bytes32(h.delegate(), &[0u8; 32]));
            // Invariant 7: max_runs > 0 => runs_used <= max_runs.
            assert!(h.max_runs() == 0 || h.runs_used() <= h.max_runs());
            cover!(h.is_public_delegate(), "public delegate grant parses");
            cover!(h.state_len() > 0, "grant with inline state parses");
        }

        let split = split_grant_account_mut(data);
        assert_eq!(parsed_ok, split.is_ok());
    }

    #[inline(always)]
    fn check_grant_round_trip(slice: &[u8], hdr: &GrantAccountHeader) {
        let reparsed = GrantAccount::parse(slice).expect("constructed header always parses");
        let rh = reparsed.header();
        assert_eq!(rh.discriminator(), hdr.discriminator());
        assert_eq!(rh.version(), hdr.version());
        assert_eq!(rh.bump(), hdr.bump());
        assert_eq!(rh.vault_bump(), hdr.vault_bump());
        assert_eq!(rh.flags(), hdr.flags());
        assert_eq!(rh.state_len(), hdr.state_len());
        assert_eq!(rh.salt(), hdr.salt());
        assert_eq!(rh.grant_id(), hdr.grant_id());
        assert!(eq_bytes32(rh.owner(), hdr.owner()));
        assert!(eq_bytes32(rh.policy_template(), hdr.policy_template()));
        assert!(eq_bytes32(rh.template_payload_hash(), hdr.template_payload_hash()));
        assert!(eq_bytes32(rh.delegate(), hdr.delegate()));
        assert!(eq_bytes32(rh.bound_params_hash(), hdr.bound_params_hash()));
        assert_eq!(rh.max_runs(), hdr.max_runs());
        assert_eq!(rh.runs_used(), hdr.runs_used());
        assert_eq!(rh.expiry_ts(), hdr.expiry_ts());
        assert_eq!(rh.ready_slot(), hdr.ready_slot());
        assert_eq!(reparsed.state().len(), hdr.state_len());
        cover!(hdr.auto_close_on_exhaust(), "constructed auto-close grant round-trips");
    }

    let mut bytes: [u8; GRANT_ACCT_BOUND] = any();
    match any_range(0, 5) {
        0 => check_grant_slice(&mut bytes[..0]),
        1 => check_grant_slice(&mut bytes[..GRANT_ACCOUNT_HEADER_LEN - 1]),
        2 => check_grant_slice(&mut bytes[..GRANT_ACCOUNT_HEADER_LEN]),
        3 => check_grant_slice(&mut bytes[..GRANT_ACCOUNT_HEADER_LEN + 1]),
        4 => check_grant_slice(&mut bytes[..GRANT_ACCOUNT_HEADER_LEN + 8]),
        _ => check_grant_slice(&mut bytes[..GRANT_ACCOUNT_HEADER_LEN + 16]),
    }

    // Round-trip constructor check across all symbolic `state_len: u8` (`0..=255`).
    let flags: u8 = any();
    let state_len: u8 = any();
    let max_runs: u32 = any();
    let expiry_ts: i64 = any();
    let delegate = any_address();
    let constructed = GrantAccountHeader::new(
        any(),
        any(),
        flags,
        state_len,
        any(),
        any(),
        any_address(),
        any_address(),
        any_address(),
        delegate,
        any_address(),
        max_runs,
        expiry_ts,
        any(),
    );
    let expected_ctor_ok = (flags & !GRANT_CREATE_FLAGS_MASK) == 0
        && (state_len as usize) <= MAX_GRANT_STATE_LEN
        && expiry_ts >= 0
        && ((flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) == 0 || max_runs > 0)
        && (((flags & GRANT_FLAG_PUBLIC_DELEGATE) != 0) == eq_bytes32(&delegate, &[0u8; 32]));
    assert_eq!(constructed.is_ok(), expected_ctor_ok);

    if let Ok(hdr) = constructed {
        let mut buf = [0u8; GRANT_ACCOUNT_HEADER_LEN + 16];
        buf[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(hdr.as_bytes());
        match hdr.state_len() {
            0 => check_grant_round_trip(&buf[..GRANT_ACCOUNT_HEADER_LEN], &hdr),
            1 => check_grant_round_trip(&buf[..GRANT_ACCOUNT_HEADER_LEN + 1], &hdr),
            8 => check_grant_round_trip(&buf[..GRANT_ACCOUNT_HEADER_LEN + 8], &hdr),
            16 => check_grant_round_trip(&buf[..GRANT_ACCOUNT_HEADER_LEN + 16], &hdr),
            _ => {}
        }
    }

    // Explicit `MAX_GRANT_STATE_LEN` boundary checks (`128` accepted, `129` rejected — kills VER-07).
    let max_hdr = GrantAccountHeader::new(
        254,
        253,
        GRANT_FLAG_PUBLIC_DELEGATE,
        MAX_GRANT_STATE_LEN as u8,
        0,
        1,
        [0x11; 32],
        [0x22; 32],
        [0x33; 32],
        [0u8; 32],
        EMPTY_BOUND_PARAMS_HASH,
        1,
        1_700_000_000,
        100,
    )
    .expect("128-byte state_len is valid");
    let mut boundary_buf = [0u8; GRANT_ACCOUNT_HEADER_LEN + MAX_GRANT_STATE_LEN + 1];
    boundary_buf[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(max_hdr.as_bytes());
    let ok_128 = GrantAccount::parse(&boundary_buf[..GRANT_ACCOUNT_HEADER_LEN + MAX_GRANT_STATE_LEN])
        .expect("exact MAX_GRANT_STATE_LEN parses");
    assert_eq!(ok_128.state().len(), MAX_GRANT_STATE_LEN);
    boundary_buf[5] = (MAX_GRANT_STATE_LEN + 1) as u8;
    assert_eq!(
        GrantAccount::parse(&boundary_buf).err(),
        Some(GrantAccountError::InvalidStateLength(MAX_GRANT_STATE_LEN + 1))
    );
}

/// Proves `FeeConfigAccount::parse` and `fee_config_header_mut` never panic across `0..=96 B`,
/// agree identically on acceptance and error variants, enforce all 7 `FeeConfigHeader` invariants,
/// and round-trip every header accepted by `FeeConfigHeader::new`.
#[cfg_attr(kani, kani::proof)]
pub fn proof_fee_config_account_parse_enforces_all_invariants() {
    let mut bytes: [u8; FEE_CONFIG_ACCT_BOUND] = any();
    let len = any_range(0, FEE_CONFIG_ACCT_BOUND);

    let parsed = FeeConfigAccount::parse(&bytes[..len]);
    let parsed_ok = parsed.is_ok();
    let parsed_err = parsed.err();

    let expected_ok = len == FEE_CONFIG_ACCOUNT_LEN
        && bytes[0] == FEE_CONFIG_ACCOUNT_DISCRIMINATOR
        && bytes[1] == FEE_CONFIG_ACCOUNT_VERSION
        && (bytes[3] & !FEE_CONFIG_FLAGS_MASK) == 0
        && bytes[4] == 0
        && bytes[5] == 0
        && bytes[6] == 0
        && bytes[7] == 0
        && bytes[40..72] != [0u8; 32]
        && u64::from_le_bytes([
            bytes[72], bytes[73], bytes[74], bytes[75], bytes[76], bytes[77], bytes[78], bytes[79],
        ]) <= MAX_TEMPLATE_FEE_LAMPORTS
        && u64::from_le_bytes([
            bytes[80], bytes[81], bytes[82], bytes[83], bytes[84], bytes[85], bytes[86], bytes[87],
        ]) <= MAX_GRANT_FEE_LAMPORTS;

    assert_eq!(parsed_ok, expected_ok);

    if let Ok(fc) = parsed {
        let h = fc.header();
        // Invariant 1: exact length 88.
        assert_eq!(len, FEE_CONFIG_ACCOUNT_LEN);
        // Invariant 2: disc == 3.
        assert_eq!(h.discriminator(), FEE_CONFIG_ACCOUNT_DISCRIMINATOR);
        // Invariant 3: version == 1.
        assert_eq!(h.version(), FEE_CONFIG_ACCOUNT_VERSION);
        // Invariant 4: flags == 0.
        assert_eq!(h.flags() & !FEE_CONFIG_FLAGS_MASK, 0);
        // Invariant 5: reserved0 == [0; 4].
        assert_eq!(&bytes[4..8], &[0u8; 4]);
        // Invariant 6: treasury != [0; 32].
        assert_ne!(h.treasury(), &[0u8; 32]);
        // Invariant 7: both fees within hard-coded protocol caps.
        assert!(h.template_fee_lamports() <= MAX_TEMPLATE_FEE_LAMPORTS);
        assert!(h.grant_fee_lamports() <= MAX_GRANT_FEE_LAMPORTS);
        assert_eq!(h.is_frozen(), h.authority() == &[0u8; 32]);
        cover!(h.is_frozen(), "frozen FeeConfigAccount parses");
        cover!(!h.is_frozen(), "mutable FeeConfigAccount parses");
    } else if len < FEE_CONFIG_ACCOUNT_LEN {
        assert_eq!(parsed_err, Some(FeeConfigAccountError::AccountTooShort(len)));
    } else if len > FEE_CONFIG_ACCOUNT_LEN {
        assert_eq!(
            parsed_err,
            Some(FeeConfigAccountError::AccountLengthMismatch {
                expected: FEE_CONFIG_ACCOUNT_LEN,
                actual: len,
            })
        );
    }

    let mut_parsed = fee_config_header_mut(&mut bytes[..len]);
    assert_eq!(parsed_ok, mut_parsed.is_ok());
    assert_eq!(parsed_err, mut_parsed.err());

    // Round-trip constructor check: any `FeeConfigHeader::new` accepted by the constructor MUST
    // parse cleanly via both `FeeConfigAccount::parse` and `fee_config_header_mut`.
    let bump: u8 = any();
    let authority = any_address();
    let treasury = any_address();
    let template_fee: u64 = any();
    let grant_fee: u64 = any();
    let constructed = FeeConfigHeader::new(bump, authority, treasury, template_fee, grant_fee);
    let expected_ctor_ok = treasury != [0u8; 32]
        && template_fee <= MAX_TEMPLATE_FEE_LAMPORTS
        && grant_fee <= MAX_GRANT_FEE_LAMPORTS;
    assert_eq!(constructed.is_ok(), expected_ctor_ok);

    if let Ok(hdr) = constructed {
        assert_eq!(hdr.discriminator(), FEE_CONFIG_ACCOUNT_DISCRIMINATOR);
        assert_eq!(hdr.version(), FEE_CONFIG_ACCOUNT_VERSION);
        assert_eq!(hdr.bump(), bump);
        assert_eq!(hdr.flags(), 0);
        assert_eq!(hdr.authority(), &authority);
        assert_eq!(hdr.is_frozen(), authority == [0u8; 32]);
        assert_eq!(hdr.treasury(), &treasury);
        assert_eq!(hdr.template_fee_lamports(), template_fee);
        assert_eq!(hdr.grant_fee_lamports(), grant_fee);

        let mut buf = [0u8; FEE_CONFIG_ACCOUNT_LEN];
        buf.copy_from_slice(hdr.as_bytes());
        let reparsed = FeeConfigAccount::parse(&buf).expect("constructed header always parses");
        assert_eq!(reparsed.header(), &hdr);
        let mut_hdr = fee_config_header_mut(&mut buf).expect("constructed header mut-parses");
        assert_eq!(&*mut_hdr, &hdr);
        cover!(hdr.is_frozen(), "constructed frozen FeeConfigHeader round-trips");
        cover!(!hdr.is_frozen(), "constructed mutable FeeConfigHeader round-trips");
    } else if treasury == [0u8; 32] {
        assert_eq!(constructed, Err(FeeConfigAccountError::InvalidTreasury));
    } else {
        assert_eq!(constructed, Err(FeeConfigAccountError::FeeExceedsCap));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sym;

    fn run_many(base_seed: u64, iters: u64, f: fn()) {
        for i in 0..iters {
            sym::seed(base_seed.wrapping_add(i));
            f();
        }
    }

    #[test]
    fn mirror_template_account_parse_and_fast_path() {
        let mut b = ProgramBuilder::new();
        let r0 = b.const_bool(true);
        b.require(r0);
        let payload = b.build().unwrap();
        let prog = ProgramView::parse(&payload).unwrap();
        let manifest = prog
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
            .unwrap();
        let hdr = TemplateAccountHeader::new_finalized(
            [0x11; 32],
            7,
            254,
            TEMPLATE_FLAG_IMMUTABLE,
            payload.len(),
            [0x22; 32],
            manifest,
        )
        .unwrap();
        let mut buf = Vec::with_capacity(TEMPLATE_ACCOUNT_HEADER_LEN + payload.len());
        buf.extend_from_slice(hdr.as_bytes());
        buf.extend_from_slice(&payload);
        let parsed = TemplateAccount::parse(&buf).unwrap();
        assert!(parsed.finalized_program().is_ok());
        assert!(TemplateAccount::finalized_unchecked(&buf).is_some());

        // Uploading template MUST be rejected by `finalized_unchecked` (kills VER-06).
        let mut uploading = buf.clone();
        uploading[2] = TEMPLATE_STATE_UPLOADING;
        assert!(TemplateAccount::finalized_unchecked(&uploading).is_none());

        run_many(0xD001, 2_000, proof_template_account_parse_and_fast_path);
    }

    #[test]
    fn mirror_grant_account_parse_enforces_all_7_invariants() {
        let hdr = GrantAccountHeader::new(
            254,
            253,
            GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
            16,
            0,
            1,
            [0x11; 32],
            [0x22; 32],
            [0x33; 32],
            [0u8; 32],
            EMPTY_BOUND_PARAMS_HASH,
            1,
            1_700_000_000,
            100,
        )
        .unwrap();
        let mut raw = vec![0u8; GRANT_ACCOUNT_HEADER_LEN + 16];
        raw[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(hdr.as_bytes());
        assert!(GrantAccount::parse(&raw).is_ok());

        // Violate each of the 7 invariants individually and assert rejection.
        // 1. Bad discriminator
        let mut bad = raw.clone();
        bad[0] = 1;
        assert_eq!(GrantAccount::parse(&bad).err(), Some(GrantAccountError::InvalidDiscriminator(1)));
        // 2. Nonzero reserved0
        let mut bad = raw.clone();
        bad[10] = 1;
        assert_eq!(GrantAccount::parse(&bad).err(), Some(GrantAccountError::InvalidReservedBytes));
        // 3. Mismatched state_len and state_len > MAX_GRANT_STATE_LEN (kills VER-07).
        assert!(GrantAccount::parse(&raw[..raw.len() - 1]).is_err());
        let mut over_state = vec![0u8; GRANT_ACCOUNT_HEADER_LEN + MAX_GRANT_STATE_LEN + 1];
        over_state[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(&raw[..GRANT_ACCOUNT_HEADER_LEN]);
        over_state[5] = (MAX_GRANT_STATE_LEN + 1) as u8;
        assert_eq!(
            GrantAccount::parse(&over_state).err(),
            Some(GrantAccountError::InvalidStateLength(MAX_GRANT_STATE_LEN + 1))
        );
        // 4. Negative expiry_ts
        let mut bad = raw.clone();
        bad[184..192].copy_from_slice(&(-1i64).to_le_bytes());
        assert_eq!(GrantAccount::parse(&bad).err(), Some(GrantAccountError::InvalidExpiryTs(-1)));
        // 5. AUTO_CLOSE with max_runs == 0
        let mut bad = raw.clone();
        bad[176..180].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(GrantAccount::parse(&bad).err(), Some(GrantAccountError::InvalidAutoClose));
        // 6. PUBLIC_DELEGATE with nonzero delegate
        let mut bad = raw.clone();
        bad[112] = 0xAA;
        assert_eq!(GrantAccount::parse(&bad).err(), Some(GrantAccountError::InvalidDelegateConfig));
        // 7. runs_used > max_runs
        let mut bad = raw.clone();
        bad[180..184].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            GrantAccount::parse(&bad).err(),
            Some(GrantAccountError::InvalidRunsUsed {
                runs_used: 2,
                max_runs: 1
            })
        );

        run_many(0xD002, 2_000, proof_grant_account_parse_enforces_all_7_invariants);
    }

    #[test]
    fn mirror_fee_config_account_parse_enforces_all_invariants() {
        let hdr = FeeConfigHeader::new(
            253,
            [0x11; 32],
            [0x22; 32],
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let raw = hdr.as_bytes().to_vec();
        assert_eq!(raw.len(), FEE_CONFIG_ACCOUNT_LEN);
        assert!(FeeConfigAccount::parse(&raw).is_ok());
        let mut raw_mut = raw.clone();
        assert!(fee_config_header_mut(&mut raw_mut).is_ok());

        let assert_both_err = |mut data: Vec<u8>, expected: FeeConfigAccountError| {
            assert_eq!(FeeConfigAccount::parse(&data), Err(expected));
            assert_eq!(fee_config_header_mut(&mut data), Err(expected));
        };

        // 1. Exact length == 88.
        assert_both_err(raw[..87].to_vec(), FeeConfigAccountError::AccountTooShort(87));
        let mut too_long = raw.clone();
        too_long.push(0);
        assert_both_err(
            too_long,
            FeeConfigAccountError::AccountLengthMismatch {
                expected: 88,
                actual: 89,
            },
        );
        // 2. Discriminator == 3.
        let mut bad = raw.clone();
        bad[0] = 2;
        assert_both_err(bad, FeeConfigAccountError::InvalidDiscriminator(2));
        // 3. Version == 1.
        let mut bad = raw.clone();
        bad[1] = 2;
        assert_both_err(bad, FeeConfigAccountError::UnsupportedVersion(2));
        // 4. Flags == 0.
        let mut bad = raw.clone();
        bad[3] = 1;
        assert_both_err(bad, FeeConfigAccountError::InvalidFlags(1));
        // 5. reserved0 == [0; 4].
        for off in 4..8 {
            let mut bad = raw.clone();
            bad[off] = 1;
            assert_both_err(bad, FeeConfigAccountError::InvalidReservedBytes);
        }
        // 6. treasury != [0; 32].
        let mut bad = raw.clone();
        bad[40..72].fill(0);
        assert_both_err(bad, FeeConfigAccountError::InvalidTreasury);
        // 7. Hard-coded caps on template_fee and grant_fee.
        let mut bad = raw.clone();
        bad[72..80].copy_from_slice(&(MAX_TEMPLATE_FEE_LAMPORTS + 1).to_le_bytes());
        assert_both_err(bad, FeeConfigAccountError::FeeExceedsCap);
        let mut bad = raw.clone();
        bad[80..88].copy_from_slice(&(MAX_GRANT_FEE_LAMPORTS + 1).to_le_bytes());
        assert_both_err(bad, FeeConfigAccountError::FeeExceedsCap);

        run_many(
            0xD003,
            2_000,
            proof_fee_config_account_parse_enforces_all_invariants,
        );
    }
}
