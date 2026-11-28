//! Caller-attached Lighthouse v2 post-condition trailer wire format and zero-copy parser.

use alloc::vec::Vec;
use core::fmt;

use super::{MAX_POST_CONDITIONS, MAX_TRAILER_BYTES};

/// Maximum byte length for [`PC_ACCOUNT_DATA_EQ`] expected slices.
pub const MAX_POST_CONDITION_DATA_EQ_LEN: usize = 64;

pub const PC_SOL_MIN_DELTA: u8 = 1;
pub const PC_SOL_MAX_DEBIT: u8 = 2;
pub const PC_TOKEN_MIN_DELTA: u8 = 3;
pub const PC_TOKEN_MAX_DEBIT: u8 = 4;
pub const PC_TOKEN_AUTHORITY_UNCHANGED: u8 = 5;
pub const PC_ACCOUNT_OWNER_IS: u8 = 6;
pub const PC_ACCOUNT_DATA_EQ: u8 = 7;

/// Sentinel context value for trailer framing errors (not attributable to a single condition).
pub const POST_CONDITION_FRAMING_CONTEXT: u16 = 0xFFFF;

/// One decoded Lighthouse v2 post-condition borrowing directly from the instruction data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PostCondition<'data> {
    SolMinDelta {
        account_index: u8,
        min_delta: i64,
    },
    SolMaxDebit {
        account_index: u8,
        max_debit: u64,
    },
    TokenMinDelta {
        account_index: u8,
        min_delta: i64,
    },
    TokenMaxDebit {
        account_index: u8,
        max_debit: u64,
    },
    TokenAuthorityUnchanged {
        account_index: u8,
    },
    AccountOwnerIs {
        account_index: u8,
        expected_owner: &'data [u8; 32],
    },
    AccountDataEq {
        account_index: u8,
        offset: u16,
        expected: &'data [u8],
    },
}

impl<'data> PostCondition<'data> {
    /// Returns the runtime account index referenced by this post-condition.
    pub const fn account_index(&self) -> u8 {
        match *self {
            Self::SolMinDelta { account_index, .. }
            | Self::SolMaxDebit { account_index, .. }
            | Self::TokenMinDelta { account_index, .. }
            | Self::TokenMaxDebit { account_index, .. }
            | Self::TokenAuthorityUnchanged { account_index }
            | Self::AccountOwnerIs { account_index, .. }
            | Self::AccountDataEq { account_index, .. } => account_index,
        }
    }

    /// Returns the 1-byte wire kind tag (`1..=7`).
    pub const fn kind(&self) -> u8 {
        match *self {
            Self::SolMinDelta { .. } => PC_SOL_MIN_DELTA,
            Self::SolMaxDebit { .. } => PC_SOL_MAX_DEBIT,
            Self::TokenMinDelta { .. } => PC_TOKEN_MIN_DELTA,
            Self::TokenMaxDebit { .. } => PC_TOKEN_MAX_DEBIT,
            Self::TokenAuthorityUnchanged { .. } => PC_TOKEN_AUTHORITY_UNCHANGED,
            Self::AccountOwnerIs { .. } => PC_ACCOUNT_OWNER_IS,
            Self::AccountDataEq { .. } => PC_ACCOUNT_DATA_EQ,
        }
    }

    /// Encoded wire byte length of this record (including its 1-byte `kind`).
    pub const fn encoded_len(&self) -> usize {
        match *self {
            Self::SolMinDelta { .. }
            | Self::SolMaxDebit { .. }
            | Self::TokenMinDelta { .. }
            | Self::TokenMaxDebit { .. } => 10,
            Self::TokenAuthorityUnchanged { .. } => 2,
            Self::AccountOwnerIs { .. } => 34,
            Self::AccountDataEq { expected, .. } => 5 + expected.len(),
        }
    }
}

/// Validated zero-copy view over a caller-attached post-condition trailer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostConditionTrailer<'data> {
    count: u8,
    records: &'data [u8],
}

impl<'data> PostConditionTrailer<'data> {
    /// Parses and validates the trailer framing, record kinds, lengths, and exact EOF.
    /// Does not check `account_index` bounds against a runtime account slice; use
    /// [`Self::parse_for_accounts`] when runtime account count is known.
    pub fn parse(data: &'data [u8]) -> Result<Self, PostConditionError> {
        Self::parse_inner(data, None)
    }

    /// Parses and validates the trailer, additionally checking that every `account_index` is
    /// strictly below `runtime_account_count`.
    pub fn parse_for_accounts(
        data: &'data [u8],
        runtime_account_count: usize,
    ) -> Result<Self, PostConditionError> {
        Self::parse_inner(data, Some(runtime_account_count))
    }

    fn parse_inner(
        data: &'data [u8],
        runtime_account_count: Option<usize>,
    ) -> Result<Self, PostConditionError> {
        if data.is_empty() {
            return Err(PostConditionError::Empty);
        }
        if data.len() > MAX_TRAILER_BYTES {
            return Err(PostConditionError::TooLong(data.len()));
        }
        let (&count, records) = data.split_first().ok_or(PostConditionError::Empty)?;
        if count == 0 || usize::from(count) > MAX_POST_CONDITIONS {
            return Err(PostConditionError::InvalidCount(count));
        }

        let mut cursor = records;
        for index in 0..count {
            let (cond, rest) = decode_one(cursor, index)?;
            if let Some(acct_count) = runtime_account_count {
                if usize::from(cond.account_index()) >= acct_count {
                    return Err(PostConditionError::AccountOutOfRange {
                        index,
                        account: cond.account_index(),
                    });
                }
            }
            cursor = rest;
        }
        if !cursor.is_empty() {
            return Err(PostConditionError::TrailingBytes);
        }

        Ok(Self { count, records })
    }

    pub const fn count(&self) -> usize {
        self.count as usize
    }

    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Raw record bytes after the leading `count` byte.
    pub const fn records_bytes(&self) -> &'data [u8] {
        self.records
    }

    /// Iterates over all validated post-conditions without allocating.
    pub const fn iter(&self) -> PostConditionIter<'data> {
        PostConditionIter {
            remaining: self.count,
            cursor: self.records,
        }
    }
}

impl<'data> IntoIterator for PostConditionTrailer<'data> {
    type Item = PostCondition<'data>;
    type IntoIter = PostConditionIter<'data>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Zero-copy iterator over validated [`PostCondition`] records.
#[derive(Clone, Debug)]
pub struct PostConditionIter<'data> {
    remaining: u8,
    cursor: &'data [u8],
}

impl<'data> Iterator for PostConditionIter<'data> {
    type Item = PostCondition<'data>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        let (cond, rest) = decode_one(self.cursor, 0).ok()?;
        self.cursor = rest;
        self.remaining -= 1;
        Some(cond)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.remaining as usize;
        (len, Some(len))
    }
}

impl ExactSizeIterator for PostConditionIter<'_> {}

fn decode_one<'data>(
    data: &'data [u8],
    index: u8,
) -> Result<(PostCondition<'data>, &'data [u8]), PostConditionError> {
    let (&kind, rest) = data
        .split_first()
        .ok_or(PostConditionError::Truncated(index))?;
    match kind {
        PC_SOL_MIN_DELTA => {
            let (&account_index, rest) = rest
                .split_first()
                .ok_or(PostConditionError::Truncated(index))?;
            let (raw, rest) = take_array::<8>(rest, index)?;
            Ok((
                PostCondition::SolMinDelta {
                    account_index,
                    min_delta: i64::from_le_bytes(*raw),
                },
                rest,
            ))
        }
        PC_SOL_MAX_DEBIT => {
            let (&account_index, rest) = rest
                .split_first()
                .ok_or(PostConditionError::Truncated(index))?;
            let (raw, rest) = take_array::<8>(rest, index)?;
            Ok((
                PostCondition::SolMaxDebit {
                    account_index,
                    max_debit: u64::from_le_bytes(*raw),
                },
                rest,
            ))
        }
        PC_TOKEN_MIN_DELTA => {
            let (&account_index, rest) = rest
                .split_first()
                .ok_or(PostConditionError::Truncated(index))?;
            let (raw, rest) = take_array::<8>(rest, index)?;
            Ok((
                PostCondition::TokenMinDelta {
                    account_index,
                    min_delta: i64::from_le_bytes(*raw),
                },
                rest,
            ))
        }
        PC_TOKEN_MAX_DEBIT => {
            let (&account_index, rest) = rest
                .split_first()
                .ok_or(PostConditionError::Truncated(index))?;
            let (raw, rest) = take_array::<8>(rest, index)?;
            Ok((
                PostCondition::TokenMaxDebit {
                    account_index,
                    max_debit: u64::from_le_bytes(*raw),
                },
                rest,
            ))
        }
        PC_TOKEN_AUTHORITY_UNCHANGED => {
            let (&account_index, rest) = rest
                .split_first()
                .ok_or(PostConditionError::Truncated(index))?;
            Ok((
                PostCondition::TokenAuthorityUnchanged { account_index },
                rest,
            ))
        }
        PC_ACCOUNT_OWNER_IS => {
            let (&account_index, rest) = rest
                .split_first()
                .ok_or(PostConditionError::Truncated(index))?;
            let (expected_owner, rest) = take_array::<32>(rest, index)?;
            Ok((
                PostCondition::AccountOwnerIs {
                    account_index,
                    expected_owner,
                },
                rest,
            ))
        }
        PC_ACCOUNT_DATA_EQ => {
            let (&account_index, rest) = rest
                .split_first()
                .ok_or(PostConditionError::Truncated(index))?;
            let (offset_raw, rest) = take_array::<2>(rest, index)?;
            let (&len, rest) = rest
                .split_first()
                .ok_or(PostConditionError::Truncated(index))?;
            if len == 0 || usize::from(len) > MAX_POST_CONDITION_DATA_EQ_LEN {
                return Err(PostConditionError::InvalidDataLen { index, len });
            }
            let (expected, rest) = rest
                .split_at_checked(usize::from(len))
                .ok_or(PostConditionError::Truncated(index))?;
            Ok((
                PostCondition::AccountDataEq {
                    account_index,
                    offset: u16::from_le_bytes(*offset_raw),
                    expected,
                },
                rest,
            ))
        }
        _ => Err(PostConditionError::UnknownKind { index, kind }),
    }
}

fn take_array<'data, const N: usize>(
    data: &'data [u8],
    index: u8,
) -> Result<(&'data [u8; N], &'data [u8]), PostConditionError> {
    let (head, rest) = data
        .split_at_checked(N)
        .ok_or(PostConditionError::Truncated(index))?;
    let array = head
        .try_into()
        .map_err(|_| PostConditionError::Truncated(index))?;
    Ok((array, rest))
}

/// Encodes a slice of post-conditions into the canonical trailer wire format.
pub fn encode_post_conditions(conditions: &[PostCondition<'_>]) -> Result<Vec<u8>, PostConditionError> {
    if conditions.is_empty() || conditions.len() > MAX_POST_CONDITIONS {
        return Err(PostConditionError::InvalidCount(
            u8::try_from(conditions.len()).unwrap_or(u8::MAX),
        ));
    }
    let mut out = Vec::with_capacity(1 + conditions.iter().map(|c| c.encoded_len()).sum::<usize>());
    out.push(conditions.len() as u8);
    for (idx, cond) in conditions.iter().enumerate() {
        let index = idx as u8;
        match *cond {
            PostCondition::SolMinDelta {
                account_index,
                min_delta,
            } => {
                out.push(PC_SOL_MIN_DELTA);
                out.push(account_index);
                out.extend_from_slice(&min_delta.to_le_bytes());
            }
            PostCondition::SolMaxDebit {
                account_index,
                max_debit,
            } => {
                out.push(PC_SOL_MAX_DEBIT);
                out.push(account_index);
                out.extend_from_slice(&max_debit.to_le_bytes());
            }
            PostCondition::TokenMinDelta {
                account_index,
                min_delta,
            } => {
                out.push(PC_TOKEN_MIN_DELTA);
                out.push(account_index);
                out.extend_from_slice(&min_delta.to_le_bytes());
            }
            PostCondition::TokenMaxDebit {
                account_index,
                max_debit,
            } => {
                out.push(PC_TOKEN_MAX_DEBIT);
                out.push(account_index);
                out.extend_from_slice(&max_debit.to_le_bytes());
            }
            PostCondition::TokenAuthorityUnchanged { account_index } => {
                out.push(PC_TOKEN_AUTHORITY_UNCHANGED);
                out.push(account_index);
            }
            PostCondition::AccountOwnerIs {
                account_index,
                expected_owner,
            } => {
                out.push(PC_ACCOUNT_OWNER_IS);
                out.push(account_index);
                out.extend_from_slice(expected_owner);
            }
            PostCondition::AccountDataEq {
                account_index,
                offset,
                expected,
            } => {
                if expected.is_empty() || expected.len() > MAX_POST_CONDITION_DATA_EQ_LEN {
                    return Err(PostConditionError::InvalidDataLen {
                        index,
                        len: u8::try_from(expected.len()).unwrap_or(u8::MAX),
                    });
                }
                out.push(PC_ACCOUNT_DATA_EQ);
                out.push(account_index);
                out.extend_from_slice(&offset.to_le_bytes());
                out.push(expected.len() as u8);
                out.extend_from_slice(expected);
            }
        }
    }
    if out.len() > MAX_TRAILER_BYTES {
        return Err(PostConditionError::TooLong(out.len()));
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PostConditionError {
    Empty,
    TooLong(usize),
    InvalidCount(u8),
    TrailingBytes,
    UnknownKind { index: u8, kind: u8 },
    Truncated(u8),
    InvalidDataLen { index: u8, len: u8 },
    AccountOutOfRange { index: u8, account: u8 },
}

impl PostConditionError {
    /// 16-bit error context for `BallistaError::InvalidPostCondition`:
    /// `0..=15` for a per-record error, `0xFFFF` for framing errors.
    pub const fn context(self) -> u16 {
        match self {
            Self::Empty | Self::TooLong(_) | Self::InvalidCount(_) | Self::TrailingBytes => {
                POST_CONDITION_FRAMING_CONTEXT
            }
            Self::UnknownKind { index, .. }
            | Self::Truncated(index)
            | Self::InvalidDataLen { index, .. }
            | Self::AccountOutOfRange { index, .. } => index as u16,
        }
    }
}

impl fmt::Display for PostConditionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl core::error::Error for PostConditionError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_parses_all_seven_post_conditions() {
        let owner = [0xAB; 32];
        let expected_data = [1, 2, 3, 4, 5];
        let conds = [
            PostCondition::SolMinDelta {
                account_index: 0,
                min_delta: -5_000,
            },
            PostCondition::SolMaxDebit {
                account_index: 1,
                max_debit: 100_000,
            },
            PostCondition::TokenMinDelta {
                account_index: 2,
                min_delta: 42,
            },
            PostCondition::TokenMaxDebit {
                account_index: 3,
                max_debit: 999,
            },
            PostCondition::TokenAuthorityUnchanged { account_index: 4 },
            PostCondition::AccountOwnerIs {
                account_index: 5,
                expected_owner: &owner,
            },
            PostCondition::AccountDataEq {
                account_index: 6,
                offset: 12,
                expected: &expected_data,
            },
        ];
        let bytes = encode_post_conditions(&conds).expect("encodes");
        assert_eq!(bytes.len(), 1 + 10 + 10 + 10 + 10 + 2 + 34 + 10);

        let trailer = PostConditionTrailer::parse_for_accounts(&bytes, 7).expect("parses");
        assert_eq!(trailer.count(), 7);
        let decoded: Vec<_> = trailer.iter().collect();
        assert_eq!(decoded, conds);

        // Out of account bounds fails with index 6.
        let err = PostConditionTrailer::parse_for_accounts(&bytes, 6).unwrap_err();
        assert_eq!(
            err,
            PostConditionError::AccountOutOfRange {
                index: 6,
                account: 6
            }
        );
        assert_eq!(err.context(), 6);
    }

    #[test]
    fn rejects_malformed_trailers_with_exact_context() {
        assert_eq!(
            PostConditionTrailer::parse(&[]).unwrap_err().context(),
            POST_CONDITION_FRAMING_CONTEXT
        );
        assert_eq!(
            PostConditionTrailer::parse(&[0]).unwrap_err(),
            PostConditionError::InvalidCount(0)
        );
        assert_eq!(
            PostConditionTrailer::parse(&[17]).unwrap_err(),
            PostConditionError::InvalidCount(17)
        );
        assert_eq!(
            PostConditionTrailer::parse(&[1, 99, 0]).unwrap_err(),
            PostConditionError::UnknownKind { index: 0, kind: 99 }
        );
        // Trailing byte after valid record.
        assert_eq!(
            PostConditionTrailer::parse(&[1, PC_TOKEN_AUTHORITY_UNCHANGED, 0, 0xFF]).unwrap_err(),
            PostConditionError::TrailingBytes
        );
        // Zero-length AccountDataEq.
        assert_eq!(
            PostConditionTrailer::parse(&[1, PC_ACCOUNT_DATA_EQ, 0, 0, 0, 0]).unwrap_err(),
            PostConditionError::InvalidDataLen { index: 0, len: 0 }
        );
        // Oversized AccountDataEq (> 64).
        let mut oversized = alloc::vec![1, PC_ACCOUNT_DATA_EQ, 0, 0, 0, 65];
        oversized.extend_from_slice(&[0u8; 65]);
        assert_eq!(
            PostConditionTrailer::parse(&oversized).unwrap_err(),
            PostConditionError::InvalidDataLen { index: 0, len: 65 }
        );
        // Over MAX_TRAILER_BYTES.
        let huge = alloc::vec![1u8; MAX_TRAILER_BYTES + 1];
        assert_eq!(
            PostConditionTrailer::parse(&huge).unwrap_err(),
            PostConditionError::TooLong(MAX_TRAILER_BYTES + 1)
        );
    }
}
