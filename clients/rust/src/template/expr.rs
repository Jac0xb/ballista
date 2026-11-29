//! Expressions: the TypeScript SDK's `expression.*` for `BVM2`, one function each.
//!
//! Names follow the TypeScript functions in snake case. Operators build the binary expressions:
//! `a + b` is `add(a, b)`, and likewise `-` (`subtract`), `*` (`multiply`), `/` (`divide`),
//! `%` (`remainder`), `&` (`bit_and`), `|` (`bit_or`), `^` (`bit_xor`), `<<` (`shift_left`),
//! `>>` (`shift_right`) and `!` (`not`). Comparisons and logic are methods: `.eq()`, `.ne()`,
//! `.lt()`, `.lte()`, `.gt()`, `.gte()`, `.and()`, `.or()`.

use core::ops;

use solana_program::pubkey::Pubkey;

use super::model::*;

fn boxed(value: impl Into<Expr>) -> Box<Expr> {
    Box::new(value.into())
}

fn binary(op: BinaryOp, left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    Expr(Node::Binary {
        op,
        left: boxed(left),
        right: boxed(right),
    })
}

// ------------------------------------------------------------------------------------- values

/// A run input, by its declared name.
pub fn input(name: impl Into<String>) -> Expr {
    Expr(Node::Input(name.into()))
}

/// An input of the current batch row; valid inside `step::for_each` only.
pub fn row_input(name: impl Into<String>) -> Expr {
    Expr(Node::RowInput(name.into()))
}

/// A variable bound by `step::let_` or `step::capture_return_data`.
pub fn variable(name: impl Into<String>) -> Expr {
    Expr(Node::Variable(name.into()))
}

/// Shorthand for [`variable`].
pub fn var(name: impl Into<String>) -> Expr {
    variable(name)
}

/// A value bound by `step::snapshot`; the same as [`variable`].
pub fn snapshot(name: impl Into<String>) -> Expr {
    variable(name)
}

pub fn bool(value: bool) -> Expr {
    Expr(Node::Literal(Literal::Bool(value)))
}

pub fn u64(value: u64) -> Expr {
    Expr(Node::Literal(Literal::U64(value)))
}

pub fn i64(value: i64) -> Expr {
    Expr(Node::Literal(Literal::I64(value)))
}

pub fn u128(value: u128) -> Expr {
    Expr(Node::Literal(Literal::U128(value)))
}

pub fn i128(value: i128) -> Expr {
    Expr(Node::Literal(Literal::I128(value)))
}

pub fn pubkey(value: impl Into<Pubkey>) -> Expr {
    Expr(Node::Literal(Literal::Pubkey(value.into().to_bytes())))
}

/// A constant byte string of at most 1,024 bytes.
pub fn bytes(value: impl AsRef<[u8]>) -> Expr {
    Expr(Node::Literal(Literal::Bytes(value.as_ref().to_vec())))
}

// ----------------------------------------------------------------------------------- accounts

/// A field of an account every account has.
pub fn account_field(account: impl Into<AccountRef>, field: AccountField) -> Expr {
    Expr(Node::AccountField(account.into(), field))
}

/// The account's address, a `pubkey`.
pub fn key(account: impl Into<AccountRef>) -> Expr {
    account_field(account, AccountField::Key)
}

/// The key of fixed account `name`; the TypeScript SDK's `expression.accountKey`.
pub fn account_key(name: impl Into<String>) -> Expr {
    key(AccountRef::Fixed(name.into()))
}

/// The program that owns the account, a `pubkey`.
pub fn owner(account: impl Into<AccountRef>) -> Expr {
    account_field(account, AccountField::Owner)
}

/// The account's balance, a `u64`.
pub fn lamports(account: impl Into<AccountRef>) -> Expr {
    account_field(account, AccountField::Lamports)
}

/// The length of the account's data, a `u64`.
pub fn data_length(account: impl Into<AccountRef>) -> Expr {
    account_field(account, AccountField::DataLength)
}

/// Whether the account holds no lamports and no data, a `bool`.
pub fn is_empty(account: impl Into<AccountRef>) -> Expr {
    account_field(account, AccountField::IsEmpty)
}

/// Whether the account was passed writable at runtime, a `bool`.
pub fn is_writable(account: impl Into<AccountRef>) -> Expr {
    account_field(account, AccountField::IsWritable)
}

/// A typed read of the account's data. A fixed offset (an integer) raises the account's minimum
/// data length to cover the read; an expression offset is a `u64` read at run time. The account
/// must pin its owner(s) or its address.
pub fn account_data(
    account: impl Into<AccountRef>,
    offset: impl Into<Offset>,
    ty: ReadType,
) -> Expr {
    Expr(Node::AccountData {
        account: account.into(),
        offset: Box::new(offset.into()),
        ty,
    })
}

/// Reads `length` bytes (static `1..=1024` or dynamic `u64`) of a read-only, pinned account's
/// data from `offset` (static `u16` or dynamic `u64`). In templates with CPIs, requires
/// `strict_readonly()` on `account`.
pub fn account_data_bytes(
    account: impl Into<AccountRef>,
    offset: impl Into<Offset>,
    length: impl Into<Length>,
) -> Expr {
    Expr(Node::AccountDataBytes {
        account: account.into(),
        offset: Box::new(offset.into()),
        length: Box::new(length.into()),
    })
}

/// Reads a scalar of type `ty` from a `bytes` expression at `offset` (static `u16` or dynamic
/// `u64`) (`OP_READ_BYTES`).
pub fn read_bytes(value: impl Into<Expr>, offset: impl Into<Offset>, ty: ReadType) -> Expr {
    Expr(Node::ReadBytes {
        value: boxed(value),
        offset: Box::new(offset.into()),
        ty,
    })
}

/// Zero-copy sub-slice of a `bytes` expression (`OP_SLICE_BYTES`) with static or dynamic `offset`
/// and `length`.
pub fn slice_bytes(
    value: impl Into<Expr>,
    offset: impl Into<Offset>,
    length: impl Into<Length>,
) -> Expr {
    Expr(Node::SliceBytes {
        value: boxed(value),
        offset: Box::new(offset.into()),
        length: Box::new(length.into()),
    })
}

/// Shorthand that captures the last invoked program's return data and reads a scalar at offset 0.
pub fn return_data(ty: ReadType) -> Expr {
    return_data_at(ty, 0)
}

/// [`return_data`] read from byte `offset` (`u16`) of the return data.
pub fn return_data_at(ty: ReadType, offset: u32) -> Expr {
    Expr(Node::ReturnData {
        offset: offset.into(),
        ty,
    })
}

// ------------------------------------------------------------------------------- clock, loops

pub fn clock_slot() -> Expr {
    Expr(Node::ClockSlot)
}

pub fn clock_unix_timestamp() -> Expr {
    Expr(Node::ClockUnixTimestamp)
}

pub fn clock_epoch() -> Expr {
    Expr(Node::ClockEpoch)
}

/// The current pass of the enclosing loop, from 0.
pub fn loop_index() -> Expr {
    Expr(Node::LoopIndex)
}

/// How many members the caller supplied in account group `group`, a `u64`.
pub fn account_group_length(group: impl Into<String>) -> Expr {
    Expr(Node::AccountGroupLength(group.into()))
}

// ----------------------------------------------------------------------------- PDAs, hashing

/// The canonical program address of `seeds` (1 to 15, each at most 32 bytes) under `program`,
/// which must pin its address.
pub fn pda(program: impl Into<AccountRef>, seeds: impl IntoIterator<Item = Expr>) -> Expr {
    Expr(Node::Pda {
        program: program.into(),
        seeds: seeds.into_iter().collect(),
        bump: None,
    })
}

/// The program address of `seeds` and the `u64` `bump` under `program`.
pub fn pda_with_bump(
    program: impl Into<AccountRef>,
    seeds: impl IntoIterator<Item = Expr>,
    bump: impl Into<Expr>,
) -> Expr {
    Expr(Node::Pda {
        program: program.into(),
        seeds: seeds.into_iter().collect(),
        bump: Some(boxed(bump)),
    })
}

/// Computes `sha256(parts...)` (`1..=32` parts, max 1,024 total encoded bytes) returning a 32-byte
/// `pubkey` (`OP_SHA256`).
pub fn sha256(parts: impl IntoIterator<Item = DataPart>) -> Expr {
    Expr(Node::Sha256(parts.into_iter().collect()))
}

/// Verifies a sorted-pair Merkle proof (`OP_VERIFY_MERKLE`) against `leaf` (`pubkey`), `root`
/// (`pubkey`), and `proof` (`bytes`), returning `bool`.
pub fn verify_merkle(
    leaf: impl Into<Expr>,
    root: impl Into<Expr>,
    proof: impl Into<Expr>,
) -> Expr {
    verify_merkle_with_mode(leaf, root, proof, MerkleMode::Sorted)
}

/// Verifies a positional Merkle proof (`33` bytes per level: `side: u8 || sibling: [u8; 32]`).
pub fn verify_merkle_positional(
    leaf: impl Into<Expr>,
    root: impl Into<Expr>,
    proof: impl Into<Expr>,
) -> Expr {
    verify_merkle_with_mode(leaf, root, proof, MerkleMode::Positional)
}

/// Verifies a Merkle proof with explicit [`MerkleMode`].
pub fn verify_merkle_with_mode(
    leaf: impl Into<Expr>,
    root: impl Into<Expr>,
    proof: impl Into<Expr>,
    mode: MerkleMode,
) -> Expr {
    Expr(Node::VerifyMerkle {
        leaf: boxed(leaf),
        root: boxed(root),
        proof: boxed(proof),
        mode,
    })
}

// ----------------------------------------------------------------------------------- arithmetic

pub fn add(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Add, left, right)
}

pub fn subtract(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Subtract, left, right)
}

pub fn multiply(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Multiply, left, right)
}

pub fn divide(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Divide, left, right)
}

pub fn min(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Min, left, right)
}

pub fn max(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Max, left, right)
}

pub fn remainder(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Remainder, left, right)
}

pub fn shift_left(value: impl Into<Expr>, amount: impl Into<Expr>) -> Expr {
    binary(BinaryOp::ShiftLeft, value, amount)
}

pub fn shift_right(value: impl Into<Expr>, amount: impl Into<Expr>) -> Expr {
    binary(BinaryOp::ShiftRight, value, amount)
}

pub fn bit_and(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::BitAnd, left, right)
}

pub fn bit_or(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::BitOr, left, right)
}

pub fn bit_xor(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::BitXor, left, right)
}

/// `left × right ÷ divisor` with the product computed exactly, rounded down.
pub fn multiply_divide(
    left: impl Into<Expr>,
    right: impl Into<Expr>,
    divisor: impl Into<Expr>,
) -> Expr {
    Expr(Node::MultiplyDivide {
        left: boxed(left),
        right: boxed(right),
        divisor: boxed(divisor),
        round_up: false,
    })
}

/// `left × right ÷ divisor` with the product computed exactly, rounded up.
pub fn multiply_divide_up(
    left: impl Into<Expr>,
    right: impl Into<Expr>,
    divisor: impl Into<Expr>,
) -> Expr {
    Expr(Node::MultiplyDivide {
        left: boxed(left),
        right: boxed(right),
        divisor: boxed(divisor),
        round_up: true,
    })
}

/// `10^exponent` as a `u128`, from a `u64` exponent (`0..=38`).
pub fn power_of_ten(exponent: impl Into<Expr>) -> Expr {
    Expr(Node::PowerOfTen {
        exponent: boxed(exponent),
        u64_out: false,
    })
}

/// `10^exponent` as a `u64`, from a `u64` exponent (`0..=19`).
pub fn power_of_ten_u64(exponent: impl Into<Expr>) -> Expr {
    Expr(Node::PowerOfTen {
        exponent: boxed(exponent),
        u64_out: true,
    })
}

/// Exact signed difference `after - before` (`OP_SIGNED_DELTA`), outputting `i128` by default
/// (valid for `(u64, u64)`, `(i64, i64)`, and `(u128, u128)`).
pub fn signed_delta(after: impl Into<Expr>, before: impl Into<Expr>) -> Expr {
    Expr(Node::SignedDelta {
        after: boxed(after),
        before: boxed(before),
        target: None,
    })
}

/// Signed difference `after - before` for `(u64, u64)` outputting `i64` (traps on overflow).
pub fn signed_delta_i64(after: impl Into<Expr>, before: impl Into<Expr>) -> Expr {
    Expr(Node::SignedDelta {
        after: boxed(after),
        before: boxed(before),
        target: Some(SignedDeltaTarget::I64),
    })
}

/// Exact signed difference `after - before` outputting `i128`.
pub fn signed_delta_i128(after: impl Into<Expr>, before: impl Into<Expr>) -> Expr {
    Expr(Node::SignedDelta {
        after: boxed(after),
        before: boxed(before),
        target: Some(SignedDeltaTarget::I128),
    })
}

/// Checked unary negation of an `i64` or `i128`.
pub fn neg(value: impl Into<Expr>) -> Expr {
    Expr(Node::Neg(boxed(value)))
}

/// Absolute value of an `i64` (returns `u64`) or `i128` (returns `u128`), trapping on `MIN`.
pub fn abs(value: impl Into<Expr>) -> Expr {
    Expr(Node::Abs(boxed(value)))
}

/// Converts a numeric value to `to` (`Type::U64`/`I64`/`U128` or `ValueType::U64`/`I64`/`U128`/`I128`).
/// A value that does not fit fails the run.
pub fn cast(to: impl Into<CastTarget>, value: impl Into<Expr>) -> Expr {
    match to.into() {
        CastTarget::Valid(to) => Expr(Node::Cast {
            to,
            value: boxed(value),
        }),
        CastTarget::Invalid(name) => {
            Expr::invalid(format!("cast converts to u64, i64, u128 or i128, not {name}"))
        }
    }
}

/// Shorthand for `cast(ValueType::I128, value)`.
pub fn cast_i128(value: impl Into<Expr>) -> Expr {
    cast(ValueType::I128, value)
}

// ---------------------------------------------------------------------------------------- logic

pub fn equal(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Equal, left, right)
}

pub fn not_equal(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::NotEqual, left, right)
}

pub fn less_than(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::LessThan, left, right)
}

pub fn less_than_or_equal(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::LessThanOrEqual, left, right)
}

pub fn greater_than(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::GreaterThan, left, right)
}

pub fn greater_than_or_equal(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::GreaterThanOrEqual, left, right)
}

pub fn and(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::And, left, right)
}

pub fn or(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    binary(BinaryOp::Or, left, right)
}

pub fn not(value: impl Into<Expr>) -> Expr {
    Expr(Node::Not(boxed(value)))
}

/// `if_true` when `condition` holds, else `if_false`. Both branches are evaluated.
pub fn select(
    condition: impl Into<Expr>,
    if_true: impl Into<Expr>,
    if_false: impl Into<Expr>,
) -> Expr {
    Expr(Node::Select {
        condition: boxed(condition),
        if_true: boxed(if_true),
        if_false: boxed(if_false),
    })
}

// ---------------------------------------------------------------------------- introspection

/// How many instructions the transaction holds. `sysvar` is a fixed account pinned to the
/// Instructions sysvar.
pub fn instruction_count(sysvar: impl Into<AccountRef>) -> Expr {
    Expr(Node::InstructionCount(sysvar.into()))
}

/// The index of the instruction running this template.
pub fn current_instruction_index(sysvar: impl Into<AccountRef>) -> Expr {
    Expr(Node::CurrentInstructionIndex(sysvar.into()))
}

fn instruction_field(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    field: InstructionField,
) -> Expr {
    Expr(Node::Instruction {
        sysvar: sysvar.into(),
        index: boxed(index),
        field,
    })
}

/// The program instruction `index` invokes.
pub fn instruction_program(sysvar: impl Into<AccountRef>, index: impl Into<Expr>) -> Expr {
    instruction_field(sysvar, index, InstructionField::Program)
}

pub fn instruction_account_count(sysvar: impl Into<AccountRef>, index: impl Into<Expr>) -> Expr {
    instruction_field(sysvar, index, InstructionField::AccountCount)
}

pub fn instruction_data_length(sysvar: impl Into<AccountRef>, index: impl Into<Expr>) -> Expr {
    instruction_field(sysvar, index, InstructionField::DataLength)
}

/// The key of account `position` of instruction `index`.
pub fn instruction_account(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    position: impl Into<Expr>,
) -> Expr {
    Expr(Node::InstructionAccount {
        sysvar: sysvar.into(),
        index: boxed(index),
        position: boxed(position),
        flags: false,
    })
}

/// The flags of account `position` of instruction `index`: bit 0 signer, bit 1 writable.
pub fn instruction_account_flags(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    position: impl Into<Expr>,
) -> Expr {
    Expr(Node::InstructionAccount {
        sysvar: sysvar.into(),
        index: boxed(index),
        position: boxed(position),
        flags: true,
    })
}

fn instruction_account_flag(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    position: impl Into<Expr>,
    bit: u64,
) -> Expr {
    not_equal(
        bit_and(instruction_account_flags(sysvar, index, position), u64(bit)),
        u64(0),
    )
}

/// Whether account `position` of instruction `index` signs it.
pub fn instruction_account_is_signer(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    position: impl Into<Expr>,
) -> Expr {
    instruction_account_flag(sysvar, index, position, 1)
}

/// Whether account `position` of instruction `index` is writable in it.
pub fn instruction_account_is_writable(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    position: impl Into<Expr>,
) -> Expr {
    instruction_account_flag(sysvar, index, position, 2)
}

/// A typed read of instruction `index`'s data at a `u64` offset.
pub fn instruction_data(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    offset: impl Into<Expr>,
    ty: ReadType,
) -> Expr {
    Expr(Node::InstructionData {
        sysvar: sysvar.into(),
        index: boxed(index),
        offset: boxed(offset),
        ty,
    })
}

/// Reads `length` bytes (static `1..=1024` or dynamic `u64`) of instruction `index`'s data from
/// a `u64` `offset`.
pub fn instruction_data_bytes(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    offset: impl Into<Expr>,
    length: impl Into<Length>,
) -> Expr {
    Expr(Node::InstructionDataBytes {
        sysvar: sysvar.into(),
        index: boxed(index),
        offset: boxed(offset),
        length: Box::new(length.into()),
    })
}

/// The length of a `bytes` value, a `u64`.
pub fn bytes_length(value: impl Into<Expr>) -> Expr {
    Expr(Node::BytesLength(boxed(value)))
}

// ---------------------------------------------------------------------- PolicyVault & Grant

/// Active grant's `owner` pubkey (`OP_ACCOUNT_META(META_GRANT_OWNER)`, `RunAsGrant` only).
pub fn grant_owner() -> Expr {
    Expr(Node::GrantMeta(GrantMetaField::Owner))
}

/// Active grant's `delegate` pubkey (`[0; 32]` if `PUBLIC_DELEGATE`)
/// (`OP_ACCOUNT_META(META_GRANT_DELEGATE)`, `RunAsGrant` only).
pub fn grant_delegate() -> Expr {
    Expr(Node::GrantMeta(GrantMetaField::Delegate))
}

/// Active `RunAsGrant` caller pubkey (`accounts[3]`)
/// (`OP_ACCOUNT_META(META_GRANT_CALLER)`, `RunAsGrant` only).
pub fn grant_caller() -> Expr {
    Expr(Node::GrantMeta(GrantMetaField::Caller))
}

/// Active grant's `ready_slot` (`u64`) (`OP_ACCOUNT_META(META_GRANT_READY_SLOT)`, `RunAsGrant`
/// only).
pub fn grant_ready_slot() -> Expr {
    Expr(Node::GrantMeta(GrantMetaField::ReadySlot))
}

/// Active grant's `expiry_ts` (`i64`) (`OP_ACCOUNT_META(META_GRANT_EXPIRY_TS)`, `RunAsGrant`
/// only).
pub fn grant_expiry_ts() -> Expr {
    Expr(Node::GrantMeta(GrantMetaField::ExpiryTs))
}

/// Active grant's `runs_used` (`u64`) BEFORE this run's increment (`0` on the 1st run)
/// (`OP_ACCOUNT_META(META_GRANT_RUNS_USED)`, `RunAsGrant` only).
pub fn grant_runs_used() -> Expr {
    Expr(Node::GrantMeta(GrantMetaField::RunsUsed))
}

/// Active grant's `max_runs` (`u64`, `0` = unlimited)
/// (`OP_ACCOUNT_META(META_GRANT_MAX_RUNS)`, `RunAsGrant` only).
pub fn grant_max_runs() -> Expr {
    Expr(Node::GrantMeta(GrantMetaField::MaxRuns))
}

/// Reads a typed scalar or pubkey from authenticated `bound_params` at static or dynamic `offset`
/// (`OP_READ_BOUND_PARAM`, `RunAsGrant` only).
pub fn read_bound_param(offset: impl Into<Offset>, ty: ReadType) -> Expr {
    Expr(Node::ReadBoundParam {
        offset: Box::new(offset.into()),
        ty,
    })
}

/// Reads a zero-copy byte slice (`1..=1_024` bytes) from authenticated `bound_params` at static or
/// dynamic `offset` and `length` (`OP_READ_BOUND_PARAM(READ_BYTES)`, `RunAsGrant` only).
pub fn read_bound_param_bytes(offset: impl Into<Offset>, length: impl Into<Length>) -> Expr {
    Expr(Node::ReadBoundParamBytes {
        offset: Box::new(offset.into()),
        length: Box::new(length.into()),
    })
}

/// Reads a typed scalar or pubkey from inline `grant.state` (`0..128` bytes) at static byte
/// `offset` (`OP_READ_GRANT_STATE`, `RunAsGrant` only).
pub fn read_grant_state(offset: u16, ty: ReadType) -> Expr {
    Expr(Node::ReadGrantState {
        offset: i64::from(offset),
        ty,
    })
}

/// Deterministic linear Dutch-auction bounty (`u64`) ramping from `min` to `max` over `duration`
/// slots starting at `grant.ready_slot` (`OP_DUTCH_BOUNTY`, `flags = 0`, `RunAsGrant` only).
pub fn dutch_bounty(
    min: impl Into<Expr>,
    max: impl Into<Expr>,
    duration: impl Into<Expr>,
) -> Expr {
    Expr(Node::DutchBounty {
        min: boxed(min),
        max: boxed(max),
        duration: boxed(duration),
        ready_slot: None,
    })
}

/// Deterministic linear Dutch-auction bounty (`u64`) ramping from `min` to `max` over `duration`
/// slots starting at an explicit `ready_slot` (`u64`) (`OP_DUTCH_BOUNTY`,
/// `DUTCH_FLAG_EXPLICIT_READY_SLOT`).
pub fn dutch_bounty_with_ready_slot(
    min: impl Into<Expr>,
    max: impl Into<Expr>,
    duration: impl Into<Expr>,
    ready_slot: impl Into<Expr>,
) -> Expr {
    Expr(Node::DutchBounty {
        min: boxed(min),
        max: boxed(max),
        duration: boxed(duration),
        ready_slot: Some(boxed(ready_slot)),
    })
}

// ------------------------------------------------------------------------------ conversions

/// A bare integer is a `u64` constant, as the TypeScript SDK reads a number given for an index,
/// a position or an offset.
impl From<u64> for Expr {
    fn from(value: u64) -> Self {
        u64(value)
    }
}

impl From<u32> for Expr {
    fn from(value: u32) -> Self {
        u64(value.into())
    }
}

impl From<usize> for Expr {
    fn from(value: usize) -> Self {
        u64(value as u64)
    }
}

/// An unsuffixed integer literal is an `i32` to Rust; it still means a `u64` constant here.
impl From<i32> for Expr {
    fn from(value: i32) -> Self {
        match core::primitive::u64::try_from(value) {
            Ok(value) => u64(value),
            Err(_) => Expr::invalid(format!(
                "{value} is not a u64: write expr::i64({value}) for a signed constant"
            )),
        }
    }
}

impl From<&Expr> for Expr {
    fn from(value: &Expr) -> Self {
        value.clone()
    }
}

impl Expr {
    /// The `bool` is false. Prefer this to `!` before a method chain: `!a.or(b)` negates the
    /// whole `a.or(b)`.
    #[allow(clippy::should_implement_trait)]
    pub fn not(&self) -> Expr {
        not(self.clone())
    }

    /// `self == other`, a `bool`. Pubkeys, booleans and bytes compare too.
    #[allow(clippy::should_implement_trait)]
    pub fn eq(&self, other: impl Into<Expr>) -> Expr {
        equal(self.clone(), other)
    }

    /// `self != other`.
    #[allow(clippy::should_implement_trait)]
    pub fn ne(&self, other: impl Into<Expr>) -> Expr {
        not_equal(self.clone(), other)
    }

    /// `self < other`.
    pub fn lt(&self, other: impl Into<Expr>) -> Expr {
        less_than(self.clone(), other)
    }

    /// `self <= other`.
    pub fn lte(&self, other: impl Into<Expr>) -> Expr {
        less_than_or_equal(self.clone(), other)
    }

    /// `self > other`.
    pub fn gt(&self, other: impl Into<Expr>) -> Expr {
        greater_than(self.clone(), other)
    }

    /// `self >= other`.
    pub fn gte(&self, other: impl Into<Expr>) -> Expr {
        greater_than_or_equal(self.clone(), other)
    }

    /// Both `bool`s hold.
    pub fn and(&self, other: impl Into<Expr>) -> Expr {
        and(self.clone(), other)
    }

    /// Either `bool` holds.
    pub fn or(&self, other: impl Into<Expr>) -> Expr {
        or(self.clone(), other)
    }

    /// The smaller of the two.
    pub fn min(&self, other: impl Into<Expr>) -> Expr {
        min(self.clone(), other)
    }

    /// The larger of the two.
    pub fn max(&self, other: impl Into<Expr>) -> Expr {
        max(self.clone(), other)
    }

    /// `self × numerator ÷ denominator`, exact, rounded down.
    pub fn mul_div(&self, numerator: impl Into<Expr>, denominator: impl Into<Expr>) -> Expr {
        multiply_divide(self.clone(), numerator, denominator)
    }

    /// `self × numerator ÷ denominator`, exact, rounded up.
    pub fn mul_div_up(&self, numerator: impl Into<Expr>, denominator: impl Into<Expr>) -> Expr {
        multiply_divide_up(self.clone(), numerator, denominator)
    }

    /// Converts the value to `to`: see [`cast`].
    pub fn cast(&self, to: impl Into<CastTarget>) -> Expr {
        cast(to, self.clone())
    }

    /// Converts the value to `i128`.
    pub fn cast_i128(&self) -> Expr {
        cast_i128(self.clone())
    }

    /// Checked unary negation of an `i64` or `i128`.
    pub fn neg_val(&self) -> Expr {
        neg(self.clone())
    }

    /// Absolute value of an `i64` or `i128`.
    pub fn abs_val(&self) -> Expr {
        abs(self.clone())
    }
}

macro_rules! binary_operator {
    ($trait:ident, $method:ident, $function:ident) => {
        impl<R: Into<Expr>> ops::$trait<R> for Expr {
            type Output = Expr;

            fn $method(self, right: R) -> Expr {
                $function(self, right)
            }
        }

        impl<R: Into<Expr>> ops::$trait<R> for &Expr {
            type Output = Expr;

            fn $method(self, right: R) -> Expr {
                $function(self.clone(), right)
            }
        }
    };
}

binary_operator!(Add, add, add);
binary_operator!(Sub, sub, subtract);
binary_operator!(Mul, mul, multiply);
binary_operator!(Div, div, divide);
binary_operator!(Rem, rem, remainder);
binary_operator!(BitAnd, bitand, bit_and);
binary_operator!(BitOr, bitor, bit_or);
binary_operator!(BitXor, bitxor, bit_xor);
binary_operator!(Shl, shl, shift_left);
binary_operator!(Shr, shr, shift_right);

impl ops::Not for Expr {
    type Output = Expr;

    fn not(self) -> Expr {
        not(self)
    }
}

impl ops::Not for &Expr {
    type Output = Expr;

    fn not(self) -> Expr {
        not(self.clone())
    }
}
