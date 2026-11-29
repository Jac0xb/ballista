//! Caller-attached Lighthouse v2 post-condition trailer builder and decoder.
//!
//! Post-conditions are appended after `run_inputs` in `Run`, `RunChecked`, and `RunInline`
//! instructions when [`ballista_common::instruction::RUN_FLAG_HAS_TRAILER`] is set. The on-chain
//! runtime snapshots each referenced account's pre-state before step 0 and verifies every
//! assertion after the last step (and before `OP_EMIT` / `BEV2`), rolling back the entire run on
//! failure with `PostConditionFailed` (`6032`).

use core::fmt;

use ballista_common::template::{
    encode_post_conditions, PostCondition, PostConditionError, PostConditionTrailer,
    MAX_RUNTIME_ACCOUNTS,
};
use solana_program::pubkey::Pubkey;

/// Identifies a runtime account in a caller-attached post-condition: either its numeric runtime
/// account index (`0..runtime_accounts.len()`) or a fixed account name in a compiled template.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PostConditionTarget {
    Index(u8),
    Account(String),
}

impl From<u8> for PostConditionTarget {
    fn from(index: u8) -> Self {
        Self::Index(index)
    }
}

impl From<&str> for PostConditionTarget {
    fn from(name: &str) -> Self {
        Self::Account(name.to_string())
    }
}

impl From<String> for PostConditionTarget {
    fn from(name: String) -> Self {
        Self::Account(name)
    }
}

impl From<&String> for PostConditionTarget {
    fn from(name: &String) -> Self {
        Self::Account(name.clone())
    }
}

/// One caller-attached Lighthouse v2 post-condition before resolution and wire encoding.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PostConditionSpec {
    SolMinDelta {
        account: PostConditionTarget,
        min_delta: i64,
    },
    SolMaxDebit {
        account: PostConditionTarget,
        max_debit: u64,
    },
    TokenMinDelta {
        account: PostConditionTarget,
        min_delta: i64,
    },
    TokenMaxDebit {
        account: PostConditionTarget,
        max_debit: u64,
    },
    TokenAuthorityUnchanged {
        account: PostConditionTarget,
    },
    AccountOwnerIs {
        account: PostConditionTarget,
        expected_owner: Pubkey,
    },
    AccountDataEq {
        account: PostConditionTarget,
        offset: u16,
        expected: Vec<u8>,
    },
}

impl PostConditionSpec {
    pub fn sol_min_delta(account: impl Into<PostConditionTarget>, min_delta: i64) -> Self {
        Self::SolMinDelta {
            account: account.into(),
            min_delta,
        }
    }

    pub fn sol_max_debit(account: impl Into<PostConditionTarget>, max_debit: u64) -> Self {
        Self::SolMaxDebit {
            account: account.into(),
            max_debit,
        }
    }

    pub fn token_min_delta(account: impl Into<PostConditionTarget>, min_delta: i64) -> Self {
        Self::TokenMinDelta {
            account: account.into(),
            min_delta,
        }
    }

    pub fn token_max_debit(account: impl Into<PostConditionTarget>, max_debit: u64) -> Self {
        Self::TokenMaxDebit {
            account: account.into(),
            max_debit,
        }
    }

    pub fn token_authority_unchanged(account: impl Into<PostConditionTarget>) -> Self {
        Self::TokenAuthorityUnchanged {
            account: account.into(),
        }
    }

    pub fn account_owner_is(
        account: impl Into<PostConditionTarget>,
        expected_owner: impl Into<Pubkey>,
    ) -> Self {
        Self::AccountOwnerIs {
            account: account.into(),
            expected_owner: expected_owner.into(),
        }
    }

    pub fn account_data_eq(
        account: impl Into<PostConditionTarget>,
        offset: u16,
        expected: impl AsRef<[u8]>,
    ) -> Self {
        Self::AccountDataEq {
            account: account.into(),
            offset,
            expected: expected.as_ref().to_vec(),
        }
    }

    fn target(&self) -> &PostConditionTarget {
        match self {
            Self::SolMinDelta { account, .. }
            | Self::SolMaxDebit { account, .. }
            | Self::TokenMinDelta { account, .. }
            | Self::TokenMaxDebit { account, .. }
            | Self::TokenAuthorityUnchanged { account }
            | Self::AccountOwnerIs { account, .. }
            | Self::AccountDataEq { account, .. } => account,
        }
    }
}

/// Fluent builder for encoding `1..=16` caller-attached Lighthouse v2 post-conditions into a
/// `<= 512`-byte trailer.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PostConditionBuilder {
    conditions: Vec<PostConditionSpec>,
}

impl PostConditionBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Asserts `post_lamports - pre_lamports >= min_delta` (signed `i64` delta).
    pub fn sol_min_delta(mut self, account: impl Into<PostConditionTarget>, min_delta: i64) -> Self {
        self.conditions
            .push(PostConditionSpec::sol_min_delta(account, min_delta));
        self
    }

    /// Asserts `pre_lamports - post_lamports <= max_debit` (equivalent to `min_delta = -max_debit`
    /// without `i64` overflow).
    pub fn sol_max_debit(mut self, account: impl Into<PostConditionTarget>, max_debit: u64) -> Self {
        self.conditions
            .push(PostConditionSpec::sol_max_debit(account, max_debit));
        self
    }

    /// Asserts `post_token_amount - pre_token_amount >= min_delta` for an SPL Token / Token-2022
    /// account (`>= 165` bytes).
    pub fn token_min_delta(
        mut self,
        account: impl Into<PostConditionTarget>,
        min_delta: i64,
    ) -> Self {
        self.conditions
            .push(PostConditionSpec::token_min_delta(account, min_delta));
        self
    }

    /// Asserts `pre_token_amount - post_token_amount <= max_debit` for an SPL Token / Token-2022
    /// account (`>= 165` bytes).
    pub fn token_max_debit(
        mut self,
        account: impl Into<PostConditionTarget>,
        max_debit: u64,
    ) -> Self {
        self.conditions
            .push(PostConditionSpec::token_max_debit(account, max_debit));
        self
    }

    /// Asserts that a token account's owner, authority (`data[32..64]`), delegate option + pubkey
    /// (`data[72..108]`), and close authority (`data[129..165]`) did not change during the run.
    pub fn token_authority_unchanged(mut self, account: impl Into<PostConditionTarget>) -> Self {
        self.conditions
            .push(PostConditionSpec::token_authority_unchanged(account));
        self
    }

    /// Asserts that the account's post-execution owner equals `expected_owner`.
    pub fn account_owner_is(
        mut self,
        account: impl Into<PostConditionTarget>,
        expected_owner: impl Into<Pubkey>,
    ) -> Self {
        self.conditions
            .push(PostConditionSpec::account_owner_is(account, expected_owner));
        self
    }

    /// Asserts that `account.data[offset..offset + expected.len()] == expected` (`1..=64` bytes).
    pub fn account_data_eq(
        mut self,
        account: impl Into<PostConditionTarget>,
        offset: u16,
        expected: impl AsRef<[u8]>,
    ) -> Self {
        self.conditions
            .push(PostConditionSpec::account_data_eq(account, offset, expected));
        self
    }

    /// Appends a pre-constructed [`PostConditionSpec`].
    pub fn condition(mut self, spec: PostConditionSpec) -> Self {
        self.conditions.push(spec);
        self
    }

    /// Appends multiple [`PostConditionSpec`] entries in order.
    pub fn conditions(mut self, specs: impl IntoIterator<Item = PostConditionSpec>) -> Self {
        self.conditions.extend(specs);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.conditions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.conditions.len()
    }

    pub fn as_slice(&self) -> &[PostConditionSpec] {
        &self.conditions
    }

    /// Encodes all added conditions into the canonical binary trailer format when every target is
    /// a numeric runtime account index.
    pub fn encode(&self, runtime_account_count: Option<usize>) -> Result<Vec<u8>, TrailerError> {
        encode_post_condition_specs(&self.conditions, &[], runtime_account_count)
    }

    /// Resolves named fixed accounts against `fixed_account_order` and encodes the canonical
    /// binary trailer.
    pub fn encode_for_template(
        &self,
        fixed_account_order: &[String],
        runtime_account_count: Option<usize>,
    ) -> Result<Vec<u8>, TrailerError> {
        encode_post_condition_specs(&self.conditions, fixed_account_order, runtime_account_count)
    }
}

/// Errors produced when resolving or encoding a caller-attached post-condition trailer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TrailerError {
    UnknownAccount(String),
    AccountOutOfRange {
        index: usize,
        account: u8,
        limit: usize,
    },
    InvalidTrailer(PostConditionError),
}

impl fmt::Display for TrailerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownAccount(name) => {
                write!(formatter, "Post-condition references unknown fixed account: {name}")
            }
            Self::AccountOutOfRange {
                index,
                account,
                limit,
            } => write!(
                formatter,
                "Post-condition #{index} account index {account} out of range (0..{limit})"
            ),
            Self::InvalidTrailer(err) => write!(formatter, "Invalid post-condition trailer: {err}"),
        }
    }
}

impl std::error::Error for TrailerError {}

impl From<PostConditionError> for TrailerError {
    fn from(err: PostConditionError) -> Self {
        Self::InvalidTrailer(err)
    }
}

/// Resolves and encodes a slice of [`PostConditionSpec`] entries into the canonical binary
/// Lighthouse v2 post-condition trailer.
pub fn encode_post_condition_specs(
    specs: &[PostConditionSpec],
    fixed_account_order: &[String],
    runtime_account_count: Option<usize>,
) -> Result<Vec<u8>, TrailerError> {
    let limit = runtime_account_count.unwrap_or(MAX_RUNTIME_ACCOUNTS);
    let mut resolved_indices = Vec::with_capacity(specs.len());
    let mut owners: Vec<[u8; 32]> = Vec::with_capacity(specs.len());

    for (idx, spec) in specs.iter().enumerate() {
        let account_index = match spec.target() {
            PostConditionTarget::Index(i) => *i,
            PostConditionTarget::Account(name) => {
                let pos = fixed_account_order
                    .iter()
                    .position(|n| n == name)
                    .ok_or_else(|| TrailerError::UnknownAccount(name.clone()))?;
                u8::try_from(pos).map_err(|_| TrailerError::AccountOutOfRange {
                    index: idx,
                    account: u8::MAX,
                    limit,
                })?
            }
        };
        if usize::from(account_index) >= limit {
            return Err(TrailerError::AccountOutOfRange {
                index: idx,
                account: account_index,
                limit,
            });
        }
        resolved_indices.push(account_index);
        if let PostConditionSpec::AccountOwnerIs { expected_owner, .. } = spec {
            owners.push(expected_owner.to_bytes());
        }
    }

    let mut wire = Vec::with_capacity(specs.len());
    let mut owner_cursor = 0usize;
    for (spec, &account_index) in specs.iter().zip(&resolved_indices) {
        let cond = match spec {
            PostConditionSpec::SolMinDelta { min_delta, .. } => PostCondition::SolMinDelta {
                account_index,
                min_delta: *min_delta,
            },
            PostConditionSpec::SolMaxDebit { max_debit, .. } => PostCondition::SolMaxDebit {
                account_index,
                max_debit: *max_debit,
            },
            PostConditionSpec::TokenMinDelta { min_delta, .. } => PostCondition::TokenMinDelta {
                account_index,
                min_delta: *min_delta,
            },
            PostConditionSpec::TokenMaxDebit { max_debit, .. } => PostCondition::TokenMaxDebit {
                account_index,
                max_debit: *max_debit,
            },
            PostConditionSpec::TokenAuthorityUnchanged { .. } => {
                PostCondition::TokenAuthorityUnchanged { account_index }
            }
            PostConditionSpec::AccountOwnerIs { .. } => {
                let owner_ref = &owners[owner_cursor];
                owner_cursor += 1;
                PostCondition::AccountOwnerIs {
                    account_index,
                    expected_owner: owner_ref,
                }
            }
            PostConditionSpec::AccountDataEq {
                offset, expected, ..
            } => PostCondition::AccountDataEq {
                account_index,
                offset: *offset,
                expected: expected.as_slice(),
            },
        };
        wire.push(cond);
    }

    Ok(encode_post_conditions(&wire)?)
}

/// Decodes and validates a binary caller-attached post-condition trailer with exact-EOF checks.
pub fn decode_post_condition_trailer(
    bytes: &[u8],
) -> Result<PostConditionTrailer<'_>, PostConditionError> {
    PostConditionTrailer::parse(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_encodes_all_seven_post_condition_kinds_and_round_trips() {
        let owner = Pubkey::new_from_array([0x42; 32]);
        let fixed = vec![
            "trader".to_string(),
            "sourceAta".to_string(),
            "destAta".to_string(),
            "vault".to_string(),
            "state".to_string(),
        ];
        let trailer_bytes = PostConditionBuilder::new()
            .sol_min_delta("trader", -10_000)
            .sol_max_debit(0u8, 50_000)
            .token_min_delta("destAta", 1_000_000)
            .token_max_debit("sourceAta", 500_000)
            .token_authority_unchanged("sourceAta")
            .account_owner_is("vault", owner)
            .account_data_eq("state", 8, [1, 2, 3, 4])
            .encode_for_template(&fixed, Some(5))
            .expect("encodes");

        let parsed = decode_post_condition_trailer(&trailer_bytes).expect("parses");
        assert_eq!(parsed.count(), 7);
        let decoded: Vec<_> = parsed.iter().collect();
        assert_eq!(
            decoded,
            vec![
                PostCondition::SolMinDelta {
                    account_index: 0,
                    min_delta: -10_000,
                },
                PostCondition::SolMaxDebit {
                    account_index: 0,
                    max_debit: 50_000,
                },
                PostCondition::TokenMinDelta {
                    account_index: 2,
                    min_delta: 1_000_000,
                },
                PostCondition::TokenMaxDebit {
                    account_index: 1,
                    max_debit: 500_000,
                },
                PostCondition::TokenAuthorityUnchanged { account_index: 1 },
                PostCondition::AccountOwnerIs {
                    account_index: 3,
                    expected_owner: &owner.to_bytes(),
                },
                PostCondition::AccountDataEq {
                    account_index: 4,
                    offset: 8,
                    expected: &[1, 2, 3, 4],
                },
            ]
        );
    }

    #[test]
    fn builder_rejects_unknown_account_and_out_of_range_index() {
        let err = PostConditionBuilder::new()
            .sol_max_debit("missing", 1)
            .encode_for_template(&["trader".to_string()], Some(1))
            .unwrap_err();
        assert_eq!(err, TrailerError::UnknownAccount("missing".to_string()));

        let err = PostConditionBuilder::new()
            .token_authority_unchanged(3u8)
            .encode(Some(3))
            .unwrap_err();
        assert_eq!(
            err,
            TrailerError::AccountOutOfRange {
                index: 0,
                account: 3,
                limit: 3,
            }
        );
    }
}
