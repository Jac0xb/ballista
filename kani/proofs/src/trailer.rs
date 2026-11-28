//! Lighthouse v2 `PostConditionTrailer` zero-copy parser Kani harnesses (all 7 post-condition
//! kinds, exact EOF framing, account bounds, and `context()` error attribution).

use ballista_common::template::*;

use crate::cover;
use crate::sym::{any, any_range};

const TRAILER_BOUND: usize = 80;

/// Proves `PostConditionTrailer::parse` and `PostConditionTrailer::parse_for_accounts` never panic,
/// reject invalid counts (`0` or `> 16`), unknown kinds, truncated records, trailing bytes, and
/// out-of-range `account_index`es, and iterate over exactly `trailer.count()` records whose encoded
/// byte lengths sum to `data.len() - 1`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(18))]
pub fn proof_post_condition_trailer_parse_no_panic_and_exact_round_trip() {
    let bytes: [u8; TRAILER_BOUND] = any();
    let len = any_range(0, TRAILER_BOUND);
    let data = &bytes[..len];
    let runtime_accounts = any_range(0, MAX_RUNTIME_ACCOUNTS);

    let parsed = PostConditionTrailer::parse(data);
    let bounded = PostConditionTrailer::parse_for_accounts(data, runtime_accounts);

    match parsed {
        Ok(trailer) => {
            assert!((1..=MAX_POST_CONDITIONS).contains(&trailer.count()));
            assert!(!trailer.is_empty());

            let mut count = 0usize;
            let mut sum_bytes = 0usize;
            let mut all_in_bounds = true;
            for cond in trailer.iter() {
                count += 1;
                sum_bytes += cond.encoded_len();
                assert!((PC_SOL_MIN_DELTA..=PC_ACCOUNT_DATA_EQ).contains(&cond.kind()));
                if let PostCondition::AccountDataEq { expected, .. } = cond {
                    assert!((1..=MAX_POST_CONDITION_DATA_EQ_LEN).contains(&expected.len()));
                }
                if usize::from(cond.account_index()) >= runtime_accounts {
                    all_in_bounds = false;
                }
            }
            assert_eq!(count, trailer.count());
            assert_eq!(1 + sum_bytes, data.len());
            assert_eq!(bounded.is_ok(), all_in_bounds);
            if let Err(err) = bounded {
                assert!(matches!(err, PostConditionError::AccountOutOfRange { .. }));
                assert!((err.context() as usize) < trailer.count());
            }
            cover!(count >= 2, "multi-condition trailer parses and iterates cleanly");
        }
        Err(err) => {
            assert!(bounded.is_err());
            if data.is_empty() {
                assert_eq!(err, PostConditionError::Empty);
                assert_eq!(err.context(), POST_CONDITION_FRAMING_CONTEXT);
            } else if data[0] == 0 || usize::from(data[0]) > MAX_POST_CONDITIONS {
                assert_eq!(err, PostConditionError::InvalidCount(data[0]));
                assert_eq!(err.context(), POST_CONDITION_FRAMING_CONTEXT);
            }
            cover!(err == PostConditionError::TrailingBytes, "trailing bytes refused");
        }
    }

    // Over-cap trailer (`MAX_TRAILER_BYTES + 1`) is always refused with framing context.
    let over_cap = [1u8; MAX_TRAILER_BYTES + 1];
    let over_err = PostConditionTrailer::parse(&over_cap).unwrap_err();
    assert_eq!(over_err, PostConditionError::TooLong(MAX_TRAILER_BYTES + 1));
    assert_eq!(over_err.context(), POST_CONDITION_FRAMING_CONTEXT);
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

        for i in 0..2_000u64 {
            sym::seed(0xE001u64.wrapping_add(i));
            proof_post_condition_trailer_parse_no_panic_and_exact_round_trip();
        }
    }
}
