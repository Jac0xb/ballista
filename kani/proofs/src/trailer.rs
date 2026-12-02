//! Lighthouse v2 `PostConditionTrailer` zero-copy parser Kani harnesses (all 7 post-condition
//! kinds, exact EOF framing, account bounds, and `context()` error attribution).

use ballista_common::template::*;

use crate::cover;
use crate::sym::{any, any_range};

const TRAILER_BOUND: usize = 36;

/// Proves `PostConditionTrailer::parse` and `PostConditionTrailer::parse_for_accounts` never panic,
/// reject invalid counts (`0` or `> 16`), unknown kinds, truncated records, trailing bytes, and
/// out-of-range `account_index`es, and iterate over exactly `trailer.count()` records whose encoded
/// byte lengths sum to `data.len() - 1`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_post_condition_trailer_parse_no_panic_and_exact_round_trip() {
    #[inline(always)]
    fn check_trailer(data: &[u8], check_accounts: bool, runtime_accounts: usize) {
        let parsed = if check_accounts {
            PostConditionTrailer::parse_for_accounts(data, runtime_accounts)
        } else {
            PostConditionTrailer::parse(data)
        };

        match parsed {
            Ok(trailer) => {
                assert!((1..=MAX_POST_CONDITIONS).contains(&trailer.count()));
                assert!(!trailer.is_empty());

                let mut count = 0usize;
                let mut sum_bytes = 0usize;
                for cond in trailer.iter() {
                    count += 1;
                    sum_bytes += cond.encoded_len();
                    assert!((PC_SOL_MIN_DELTA..=PC_ACCOUNT_DATA_EQ).contains(&cond.kind()));
                    if let PostCondition::AccountDataEq { expected, .. } = cond {
                        assert!((1..=MAX_POST_CONDITION_DATA_EQ_LEN).contains(&expected.len()));
                    }
                    if check_accounts {
                        assert!(usize::from(cond.account_index()) < runtime_accounts);
                    }
                }
                assert_eq!(count, trailer.count());
                assert_eq!(1 + sum_bytes, data.len());
                cover!(count >= 2, "multi-condition trailer parses and iterates cleanly");
                cover!(check_accounts, "bounded parse_for_accounts succeeds cleanly");
            }
            Err(err) => {
                if data.is_empty() {
                    assert_eq!(err, PostConditionError::Empty);
                    assert_eq!(err.context(), POST_CONDITION_FRAMING_CONTEXT);
                } else if data[0] == 0 || usize::from(data[0]) > MAX_POST_CONDITIONS {
                    assert_eq!(err, PostConditionError::InvalidCount(data[0]));
                    assert_eq!(err.context(), POST_CONDITION_FRAMING_CONTEXT);
                } else if let PostConditionError::AccountOutOfRange { index, account } = err {
                    assert!(check_accounts);
                    assert!(usize::from(account) >= runtime_accounts);
                    assert!((index as usize) < MAX_POST_CONDITIONS);
                    assert_eq!(err.context(), index as u16);
                }
                cover!(err == PostConditionError::TrailingBytes, "trailing bytes refused");
                cover!(
                    matches!(err, PostConditionError::AccountOutOfRange { .. }),
                    "out-of-range account refused with exact index"
                );
            }
        }
    }

    let mut bytes: [u8; TRAILER_BOUND] = any();
    // Cover `count == 0`, multi-record `1..=3`, and all invalid `17..=255` counts while keeping
    // `parse_inner` / `iter` tightly bounded at `<= 3` iterations (`unwind(5)`).
    let count_mode = any_range(0, 4);
    bytes[0] = if count_mode <= 3 {
        count_mode as u8
    } else {
        any_range(MAX_POST_CONDITIONS + 1, u8::MAX as usize) as u8
    };
    let check_accounts: bool = any();
    let runtime_accounts = any_range(0, MAX_RUNTIME_ACCOUNTS);

    // Representative slice lengths exercising empty, invalid count, truncated, all 7
    // `PostCondition` kinds (including 34 B `AccountOwnerIs` and variable `AccountDataEq`),
    // multi-record trailers, and `TrailingBytes` over 100% unconstrained symbolic payload bytes,
    // passed to a single `check_trailer` call (avoids 11× duplicate symex inlining).
    let data: &[u8] = match any_range(0, 10) {
        0 => &bytes[..0],
        1 => &bytes[..1],
        2 => &bytes[..2],
        3 => &bytes[..3],
        4 => &bytes[..5],
        5 => &bytes[..10],
        6 => &bytes[..11],
        7 => &bytes[..12],
        8 => &bytes[..21],
        9 => &bytes[..35],
        _ => &bytes[..36],
    };
    check_trailer(data, check_accounts, runtime_accounts);

    // Over-cap trailer (`MAX_TRAILER_BYTES + 1`) is always refused with framing context.
    let over_cap = [1u8; MAX_TRAILER_BYTES + 1];
    let over_err = PostConditionTrailer::parse(&over_cap).unwrap_err();
    assert_eq!(over_err, PostConditionError::TooLong(MAX_TRAILER_BYTES + 1));
    assert_eq!(over_err.context(), POST_CONDITION_FRAMING_CONTEXT);
}

/// Proves the exact `MAX_POST_CONDITIONS = 16` boundary (valid 16-condition trailer parses,
/// iterates 16 times, enforces `runtime_accounts`, and rejects trailing bytes and `count == 17`).
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(18))]
pub fn proof_post_condition_trailer_max_count_16_boundary() {
    let mut buf = [0u8; 1 + MAX_POST_CONDITIONS * 2 + 1];
    buf[0] = MAX_POST_CONDITIONS as u8;
    let mut max_acct = 0usize;
    for i in 0..MAX_POST_CONDITIONS {
        let acct = any_range(0, MAX_RUNTIME_ACCOUNTS) as u8;
        if usize::from(acct) > max_acct {
            max_acct = usize::from(acct);
        }
        buf[1 + i * 2] = PC_TOKEN_AUTHORITY_UNCHANGED;
        buf[2 + i * 2] = acct;
    }

    let valid_slice = &buf[..1 + MAX_POST_CONDITIONS * 2];
    let parsed = PostConditionTrailer::parse(valid_slice).expect("16-condition trailer parses");
    assert_eq!(parsed.count(), MAX_POST_CONDITIONS);
    let mut seen = 0usize;
    for cond in parsed.iter() {
        assert_eq!(cond.kind(), PC_TOKEN_AUTHORITY_UNCHANGED);
        seen += 1;
    }
    assert_eq!(seen, MAX_POST_CONDITIONS);

    let runtime_accounts = any_range(0, MAX_RUNTIME_ACCOUNTS);
    let bounded = PostConditionTrailer::parse_for_accounts(valid_slice, runtime_accounts);
    let bounded_ok = bounded.is_ok();
    assert_eq!(bounded_ok, max_acct < runtime_accounts);

    // Trailing byte after a valid 16-condition trailer MUST be refused.
    assert_eq!(
        PostConditionTrailer::parse(&buf).err(),
        Some(PostConditionError::TrailingBytes)
    );
    // `count == 17` MUST be refused as `InvalidCount(17)`.
    buf[0] = (MAX_POST_CONDITIONS + 1) as u8;
    assert_eq!(
        PostConditionTrailer::parse(&buf).err(),
        Some(PostConditionError::InvalidCount((MAX_POST_CONDITIONS + 1) as u8))
    );

    cover!(bounded_ok, "16-condition trailer accepted by parse_for_accounts");
    cover!(!bounded_ok, "16-condition trailer with OOB account rejected");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sym;

    #[test]
    fn mirror_post_condition_trailer_all_7_kinds_and_fuzz() {
        let owner = [0xAA; 32];
        let payload = [1u8, 2, 3, 4];
        let all = [
            PostCondition::SolMinDelta {
                account_index: 0,
                min_delta: -10,
            },
            PostCondition::SolMaxDebit {
                account_index: 1,
                max_debit: 500,
            },
            PostCondition::TokenMinDelta {
                account_index: 2,
                min_delta: 1_000,
            },
            PostCondition::TokenMaxDebit {
                account_index: 3,
                max_debit: 250,
            },
            PostCondition::TokenAuthorityUnchanged { account_index: 4 },
            PostCondition::AccountOwnerIs {
                account_index: 5,
                expected_owner: &owner,
            },
            PostCondition::AccountDataEq {
                account_index: 6,
                offset: 8,
                expected: &payload,
            },
        ];
        let encoded = encode_post_conditions(&all).unwrap();
        let trailer = PostConditionTrailer::parse_for_accounts(&encoded, 7).unwrap();
        assert_eq!(trailer.count(), 7);
        assert_eq!(trailer.iter().collect::<Vec<_>>(), all);
        assert!(matches!(
            PostConditionTrailer::parse_for_accounts(&encoded, 6),
            Err(PostConditionError::AccountOutOfRange {
                index: 6,
                account: 6
            })
        ));
        // Explicit trailing-bytes rejection (kills mutant TRL-01 deterministically).
        let mut with_trailing = encoded.clone();
        with_trailing.push(0xAA);
        assert_eq!(
            PostConditionTrailer::parse(&with_trailing),
            Err(PostConditionError::TrailingBytes)
        );
        assert_eq!(
            PostConditionTrailer::parse_for_accounts(&with_trailing, 7),
            Err(PostConditionError::TrailingBytes)
        );

        for i in 0..2_000u64 {
            sym::seed(0xE001u64.wrapping_add(i));
            proof_post_condition_trailer_parse_no_panic_and_exact_round_trip();
        }
        for i in 0..500u64 {
            sym::seed(0xE101u64.wrapping_add(i));
            proof_post_condition_trailer_max_count_16_boundary();
        }
    }
}
