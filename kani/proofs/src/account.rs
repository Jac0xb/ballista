//! `TemplateAccountHeader` v3 (128 B) and `GrantAccountHeader` v1 (200 B + `0..=128 B` state)
//! zero-copy parsing and invariant Kani harnesses.

use ballista_common::template::*;

use crate::cover;
use crate::sym::{any, any_address, any_range};

const TEMPLATE_ACCT_BOUND: usize = TEMPLATE_ACCOUNT_HEADER_LEN + 64;
const GRANT_ACCT_BOUND: usize = GRANT_ACCOUNT_HEADER_LEN + MAX_GRANT_STATE_LEN + 8;

/// Proves `TemplateAccount::parse`, `split_template_account_mut`, and
/// `TemplateAccount::finalized_unchecked` never panic, enforce 128-byte v3 invariants, and NEVER
/// allow an uploading template to reach `finalized_unchecked` or `finalized_program`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_template_account_parse_and_fast_path() {
    let mut bytes: [u8; TEMPLATE_ACCT_BOUND] = any();
    let len = any_range(0, TEMPLATE_ACCT_BOUND);
    let data = &bytes[..len];

    let full = TemplateAccount::parse(data);
    let fast = TemplateAccount::finalized_unchecked(data);

    if let Ok(account) = full {
        let h = account.header();
        assert_eq!(h.discriminator(), TEMPLATE_ACCOUNT_DISCRIMINATOR);
        assert_eq!(h.version(), TEMPLATE_ACCOUNT_VERSION);
        assert_eq!(h.flags() & !TEMPLATE_FLAGS_MASK, 0);
        assert_eq!(account.payload().len(), h.payload_len());
        assert!(h.written_len() <= h.payload_len());
        assert_eq!(TEMPLATE_ACCOUNT_HEADER_LEN + account.payload().len(), data.len());
        if h.is_finalized() {
            assert_eq!(h.written_len(), h.payload_len());
            assert_eq!(h.manifest().cap_flags() & !CAP_FLAGS_MASK, 0);
            assert_eq!((h.manifest().cap_flags() & CAP_IMMUTABLE) != 0, h.is_immutable());
            assert!(h.manifest().worst_case_vm_cu() <= MAX_WORST_CASE_VM_CU);
        } else {
            // Uploading templates must NEVER pass `finalized_unchecked` or `finalized_program`.
            assert!(fast.is_none());
            assert_eq!(account.finalized_program().err(), Some(TemplateAccountError::NotFinalized));
            cover!(true, "uploading template rejected by finalized fast path");
        }
        // If `finalized_program()` succeeds, `finalized_unchecked` MUST also succeed.
        if let Ok(prog) = account.finalized_program() {
            let (fast_h, fast_p) = fast.expect("fast path agrees on valid finalized template");
            assert!(core::ptr::eq(fast_h, h));
            assert!(core::ptr::eq(fast_p.header, prog.header));
            cover!(true, "finalized fast path agrees with full parse");
        }
    }

    // If byte 2 (state) is not `TEMPLATE_STATE_FINALIZED`, `finalized_unchecked` ALWAYS returns None.
    if data.len() > 2 && data[2] != TEMPLATE_STATE_FINALIZED {
        assert!(fast.is_none());
    }

    if let Ok((header, payload)) = split_template_account_mut(&mut bytes[..len]) {
        assert_eq!(header.discriminator(), TEMPLATE_ACCOUNT_DISCRIMINATOR);
        assert_eq!(header.version(), TEMPLATE_ACCOUNT_VERSION);
        assert_eq!(payload.len(), header.payload_len());
        assert_eq!(TEMPLATE_ACCOUNT_HEADER_LEN + payload.len(), len);
    }
}

/// Proves `GrantAccount::parse` and `split_grant_account_mut` never panic across the full account
/// size range (`0..=336 B`) and strictly enforce all 7 Phase 2 `GrantAccountHeader` invariants.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_grant_account_parse_enforces_all_7_invariants() {
    let mut bytes: [u8; GRANT_ACCT_BOUND] = any();
    let len = any_range(0, GRANT_ACCT_BOUND);

    let parsed = GrantAccount::parse(&bytes[..len]);
    let parsed_ok = parsed.is_ok();
    if let Ok(grant) = parsed {
        let h = grant.header();
        // Invariant 1: length >= 200, disc == 2, ver == 1.
        assert!(len >= GRANT_ACCOUNT_HEADER_LEN);
        assert_eq!(h.discriminator(), GRANT_ACCOUNT_DISCRIMINATOR);
        assert_eq!(h.version(), GRANT_ACCOUNT_VERSION);
        // Invariant 2: flags mask & reserved0 zeroed.
        assert_eq!(h.flags() & !GRANT_FLAGS_MASK, 0);
        assert_eq!(&bytes[10..16], &[0u8; 6]);
        // Invariant 3: state_len <= 128 and exact account size `200 + state_len`.
        assert!(h.state_len() <= MAX_GRANT_STATE_LEN);
        assert_eq!(grant.state().len(), h.state_len());
        assert_eq!(len, GRANT_ACCOUNT_HEADER_LEN + h.state_len());
        // Invariant 4: expiry_ts >= 0.
        assert!(h.expiry_ts() >= 0);
        // Invariant 5: AUTO_CLOSE_ON_EXHAUST => max_runs > 0.
        assert!(!h.auto_close_on_exhaust() || h.max_runs() > 0);
        // Invariant 6: PUBLIC_DELEGATE <=> delegate == [0; 32].
        assert_eq!(h.is_public_delegate(), h.delegate() == &[0u8; 32]);
        // Invariant 7: max_runs > 0 => runs_used <= max_runs.
        assert!(h.max_runs() == 0 || h.runs_used() <= h.max_runs());
        cover!(h.is_public_delegate(), "public delegate grant parses");
        cover!(h.state_len() > 0, "grant with inline state parses");
    }

    let split = split_grant_account_mut(&mut bytes[..len]);
    assert_eq!(parsed_ok, split.is_ok());

    // Round-trip constructor check: any `GrantAccountHeader::new` accepted by the constructor MUST
    // parse cleanly via `GrantAccount::parse`.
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
        && (((flags & GRANT_FLAG_PUBLIC_DELEGATE) != 0) == (delegate == [0u8; 32]));
    assert_eq!(constructed.is_ok(), expected_ctor_ok);

    if let Ok(hdr) = constructed {
        let mut buf = [0u8; GRANT_ACCOUNT_HEADER_LEN + MAX_GRANT_STATE_LEN];
        buf[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(hdr.as_bytes());
        let total = GRANT_ACCOUNT_HEADER_LEN + hdr.state_len();
        let reparsed = GrantAccount::parse(&buf[..total]).expect("constructed header always parses");
        assert_eq!(reparsed.header(), &hdr);
        assert_eq!(reparsed.state().len(), hdr.state_len());
        cover!(hdr.auto_close_on_exhaust(), "constructed auto-close grant round-trips");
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
        // 3. Mismatched state_len
        assert!(GrantAccount::parse(&raw[..raw.len() - 1]).is_err());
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
}
