//! The `BVM2` template tree: what [`Template`] holds before it compiles. It mirrors the TypeScript
//! SDK's `Template`, `TemplateModule`, `Expression`, `Step` and `DataPart` one to one, so the
//! compiler lowers it to byte-for-byte identical `BVM2` bytecode.

use solana_program::pubkey::Pubkey;

use super::modules::{InlineModuleOptions, TemplateModule};

/// The wire type of a run input or batch row input (`BVM2` narrow and wide wire types).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Type {
    Bool,
    U8,
    U16,
    U32,
    I32,
    U64,
    I64,
    U128,
    Pubkey,
    /// A byte string of at most this many bytes, from 1 to 1,024.
    Bytes(u16),
}

impl Type {
    pub(crate) fn value_type(self) -> ValueType {
        match self {
            Type::Bool => ValueType::Bool,
            Type::U8 | Type::U16 | Type::U32 | Type::U64 => ValueType::U64,
            Type::I32 | Type::I64 => ValueType::I64,
            Type::U128 => ValueType::U128,
            Type::Pubkey => ValueType::Pubkey,
            Type::Bytes(_) => ValueType::Bytes,
        }
    }

    pub(crate) fn max_length(self) -> usize {
        match self {
            Type::Bytes(length) => length as usize,
            _ => 0,
        }
    }

    /// The wire input type's name as the TypeScript SDK spells it.
    pub fn name(self) -> &'static str {
        match self {
            Type::Bool => "bool",
            Type::U8 => "u8",
            Type::U16 => "u16",
            Type::U32 => "u32",
            Type::I32 => "i32",
            Type::U64 => "u64",
            Type::I64 => "i64",
            Type::U128 => "u128",
            Type::Pubkey => "pubkey",
            Type::Bytes(_) => "bytes",
        }
    }
}

/// What a value is at run time across the four `BVM2` typed register banks (`w64`, `w128`, `pk`,
/// `bytes`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ValueType {
    Bool,
    U64,
    I64,
    U128,
    I128,
    Pubkey,
    Bytes,
}

impl ValueType {
    pub fn name(self) -> &'static str {
        match self {
            ValueType::Bool => "bool",
            ValueType::U64 => "u64",
            ValueType::I64 => "i64",
            ValueType::U128 => "u128",
            ValueType::I128 => "i128",
            ValueType::Pubkey => "pubkey",
            ValueType::Bytes => "bytes",
        }
    }
}

/// A scalar width read from account data, a `bytes` register, return data, or instruction data.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ReadType {
    Bool,
    U8,
    U16,
    U32,
    I32,
    U64,
    I64,
    U128,
    I128,
    Pubkey,
}

impl ReadType {
    /// Bytes the read covers.
    pub fn width(self) -> usize {
        match self {
            ReadType::Bool | ReadType::U8 => 1,
            ReadType::U16 => 2,
            ReadType::U32 | ReadType::I32 => 4,
            ReadType::U64 | ReadType::I64 => 8,
            ReadType::U128 | ReadType::I128 => 16,
            ReadType::Pubkey => 32,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ReadType::Bool => "bool",
            ReadType::U8 => "u8",
            ReadType::U16 => "u16",
            ReadType::U32 => "u32",
            ReadType::I32 => "i32",
            ReadType::U64 => "u64",
            ReadType::I64 => "i64",
            ReadType::U128 => "u128",
            ReadType::I128 => "i128",
            ReadType::Pubkey => "pubkey",
        }
    }
}

/// A constant value.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum Literal {
    Bool(bool),
    U64(u64),
    I64(i64),
    U128(u128),
    I128(i128),
    Pubkey([u8; 32]),
    Bytes(Vec<u8>),
}

/// A reference to a declared account: a fixed account by name, or an account of the current
/// batch row (valid inside `step::for_each` only).
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum AccountRef {
    Fixed(String),
    Iteration(String),
}

impl AccountRef {
    pub fn name(&self) -> &str {
        match self {
            AccountRef::Fixed(name) | AccountRef::Iteration(name) => name,
        }
    }
}

impl From<&str> for AccountRef {
    fn from(name: &str) -> Self {
        AccountRef::Fixed(name.to_string())
    }
}

impl From<String> for AccountRef {
    fn from(name: String) -> Self {
        AccountRef::Fixed(name)
    }
}

impl From<&String> for AccountRef {
    fn from(name: &String) -> Self {
        AccountRef::Fixed(name.clone())
    }
}

impl From<&AccountRef> for AccountRef {
    fn from(reference: &AccountRef) -> Self {
        reference.clone()
    }
}

/// A 1..=8 byte discriminator pin checked on account data at `offset`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscriminatorPin {
    pub offset: u16,
    pub bytes: Vec<u8>,
}

/// The `BVM2` `AccountConstraint` v2 declaration for a fixed or batch-row account.
///
/// Supports up to two owner pins (`.owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID])`), 1..=8B
/// Anchor discriminator pins (`.discriminator(...)` / `.discriminator_at(...)`),
/// `.dynamic_writable()`, `.strict_readonly()`, and fixed-only `.vault_signer()`.
#[derive(Clone, Debug, Default)]
pub struct Account {
    pub(crate) signer: bool,
    pub(crate) vault_signer: bool,
    pub(crate) writable: bool,
    pub(crate) dynamic_writable: bool,
    pub(crate) strict_readonly: bool,
    pub(crate) executable: bool,
    pub(crate) address: Option<[u8; 32]>,
    pub(crate) owner: Option<[u8; 32]>,
    pub(crate) owners: Option<Vec<[u8; 32]>>,
    pub(crate) min_data_length: u32,
    pub(crate) discriminator: Option<DiscriminatorPin>,
    pub(crate) unsafe_unpinned: bool,
    /// A builder method used where it does not apply, reported when the template compiles.
    pub(crate) misuse: Option<String>,
}

impl Account {
    /// An account with no constraint: any account, read-only, not a signer.
    pub fn new() -> Self {
        Self::default()
    }

    /// The account must sign the run.
    pub fn signer(mut self) -> Self {
        self.signer = true;
        self
    }

    /// Fixed-only `PolicyVault` PDA authority slot (`ACCOUNT_VAULT_SIGNER = 1 << 5`), matched
    /// against the active `RunAsGrant`'s `vault_pda` and signed via `step::invoke_vault_signed`.
    /// Mutually exclusive with `.signer()` and `.executable()`.
    pub fn vault_signer(mut self) -> Self {
        self.vault_signer = true;
        self
    }

    /// The account must be passed writable.
    pub fn writable(mut self) -> Self {
        self.writable = true;
        self
    }

    /// The account may be passed either writable or read-only at runtime; CPIs marked
    /// `.dynamic_writable(...)` forward its actual runtime writability.
    pub fn dynamic_writable(mut self) -> Self {
        self.dynamic_writable = true;
        self
    }

    /// The account MUST be read-only at runtime (enforced before step 0, and required for
    /// zero-copy `account_data_bytes` reads in templates with CPIs).
    pub fn strict_readonly(mut self) -> Self {
        self.strict_readonly = true;
        self
    }

    /// The account must be an executable program.
    pub fn executable(mut self) -> Self {
        self.executable = true;
        self
    }

    /// The account must be exactly this address.
    pub fn address(mut self, address: impl Into<Pubkey>) -> Self {
        self.address = Some(address.into().to_bytes());
        self
    }

    /// The account must be owned by this program.
    pub fn owner(mut self, owner: impl Into<Pubkey>) -> Self {
        self.owner = Some(owner.into().to_bytes());
        self
    }

    /// The account must be owned by one of these 1 or 2 distinct programs (e.g.
    /// `[TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID]`).
    pub fn owners<P: Into<Pubkey>>(mut self, owners: impl IntoIterator<Item = P>) -> Self {
        self.owners = Some(owners.into_iter().map(|p| p.into().to_bytes()).collect());
        self
    }

    /// The account must hold at least this many bytes of data. The compiler raises it on its own
    /// to cover every fixed-offset read and discriminator pin.
    pub fn min_data_length(mut self, length: u32) -> Self {
        self.min_data_length = length;
        self
    }

    /// Pins a 1..=8 byte discriminator at offset 0 of the account's data (e.g.
    /// `anchor_account_discriminator("PriceUpdateV2")`).
    pub fn discriminator(mut self, bytes: impl AsRef<[u8]>) -> Self {
        self.discriminator = Some(DiscriminatorPin {
            offset: 0,
            bytes: bytes.as_ref().to_vec(),
        });
        self
    }

    /// Pins a 1..=8 byte discriminator at `offset` in the account's data.
    pub fn discriminator_at(mut self, offset: u16, bytes: impl AsRef<[u8]>) -> Self {
        self.discriminator = Some(DiscriminatorPin {
            offset,
            bytes: bytes.as_ref().to_vec(),
        });
        self
    }

    /// Opts the account out of the compiler's pin requirements: an invoked program or a PDA's
    /// program need not pin an address, and an account read as data need not pin an owner or an
    /// address. The template then trusts whatever account the caller passes here.
    pub fn unsafe_unpinned(mut self) -> Self {
        self.unsafe_unpinned = true;
        self
    }
}

/// A field of an account every account has, whatever its data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountField {
    Key,
    Owner,
    Lamports,
    DataLength,
    IsEmpty,
    IsWritable,
}

/// Where a data or byte-slice read starts: a fixed byte offset (`u16`), or a `u64` expression
/// evaluated at run time.
#[derive(Clone, Debug)]
pub enum Offset {
    Static(i64),
    Dynamic(Expr),
}

impl From<u16> for Offset {
    fn from(offset: u16) -> Self {
        Offset::Static(offset.into())
    }
}

impl From<u32> for Offset {
    fn from(offset: u32) -> Self {
        Offset::Static(offset.into())
    }
}

impl From<i32> for Offset {
    fn from(offset: i32) -> Self {
        Offset::Static(offset.into())
    }
}

impl From<u64> for Offset {
    fn from(offset: u64) -> Self {
        Offset::Static(i64::try_from(offset).unwrap_or(i64::MAX))
    }
}

impl From<usize> for Offset {
    fn from(offset: usize) -> Self {
        Offset::Static(i64::try_from(offset).unwrap_or(i64::MAX))
    }
}

impl From<Expr> for Offset {
    fn from(offset: Expr) -> Self {
        Offset::Dynamic(offset)
    }
}

impl From<&Expr> for Offset {
    fn from(offset: &Expr) -> Self {
        Offset::Dynamic(offset.clone())
    }
}

/// How many bytes a byte-slice read takes: a static byte count or a `u64` expression evaluated at
/// run time.
#[derive(Clone, Debug)]
pub enum Length {
    Static(i64),
    Dynamic(Expr),
}

impl From<u16> for Length {
    fn from(len: u16) -> Self {
        Length::Static(len.into())
    }
}

impl From<u32> for Length {
    fn from(len: u32) -> Self {
        Length::Static(len.into())
    }
}

impl From<i32> for Length {
    fn from(len: i32) -> Self {
        Length::Static(len.into())
    }
}

impl From<u64> for Length {
    fn from(len: u64) -> Self {
        Length::Static(i64::try_from(len).unwrap_or(i64::MAX))
    }
}

impl From<usize> for Length {
    fn from(len: usize) -> Self {
        Length::Static(i64::try_from(len).unwrap_or(i64::MAX))
    }
}

impl From<Expr> for Length {
    fn from(len: Expr) -> Self {
        Length::Dynamic(len)
    }
}

impl From<&Expr> for Length {
    fn from(len: &Expr) -> Self {
        Length::Dynamic(len.clone())
    }
}

/// Merkle hashing order for `OP_VERIFY_MERKLE`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MerkleMode {
    /// Sorted pair order: `sha256(min(a, b) || max(a, b))`, 32 bytes per proof level.
    #[default]
    Sorted,
    /// Positional order: 33 bytes per proof level (`side: u8` + 32-byte sibling).
    Positional,
}

/// Optional target signed width for `OP_SIGNED_DELTA`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignedDeltaTarget {
    I64,
    I128,
}

/// Target numeric type accepted by `expr::cast` / `Expr::cast`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CastTarget {
    Valid(CastType),
    Invalid(&'static str),
}

impl From<Type> for CastTarget {
    fn from(ty: Type) -> Self {
        match ty {
            Type::U64 => CastTarget::Valid(CastType::U64),
            Type::I64 => CastTarget::Valid(CastType::I64),
            Type::U128 => CastTarget::Valid(CastType::U128),
            other => CastTarget::Invalid(other.name()),
        }
    }
}

impl From<ValueType> for CastTarget {
    fn from(ty: ValueType) -> Self {
        match ty {
            ValueType::U64 => CastTarget::Valid(CastType::U64),
            ValueType::I64 => CastTarget::Valid(CastType::I64),
            ValueType::U128 => CastTarget::Valid(CastType::U128),
            ValueType::I128 => CastTarget::Valid(CastType::I128),
            other => CastTarget::Invalid(other.name()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Min,
    Max,
    Equal,
    NotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
    And,
    Or,
    Remainder,
    ShiftLeft,
    ShiftRight,
    BitAnd,
    BitOr,
    BitXor,
}

impl BinaryOp {
    pub(crate) fn name(self) -> &'static str {
        match self {
            BinaryOp::Add => "add",
            BinaryOp::Subtract => "subtract",
            BinaryOp::Multiply => "multiply",
            BinaryOp::Divide => "divide",
            BinaryOp::Min => "min",
            BinaryOp::Max => "max",
            BinaryOp::Equal => "equal",
            BinaryOp::NotEqual => "notEqual",
            BinaryOp::LessThan => "lessThan",
            BinaryOp::LessThanOrEqual => "lessThanOrEqual",
            BinaryOp::GreaterThan => "greaterThan",
            BinaryOp::GreaterThanOrEqual => "greaterThanOrEqual",
            BinaryOp::And => "and",
            BinaryOp::Or => "or",
            BinaryOp::Remainder => "remainder",
            BinaryOp::ShiftLeft => "shiftLeft",
            BinaryOp::ShiftRight => "shiftRight",
            BinaryOp::BitAnd => "bitAnd",
            BinaryOp::BitOr => "bitOr",
            BinaryOp::BitXor => "bitXor",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InstructionField {
    Program,
    AccountCount,
    DataLength,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CastType {
    U64,
    I64,
    U128,
    I128,
}

/// A grant metadata field read via `OP_ACCOUNT_META(META_GRANT_*)` (`RunAsGrant` only).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrantMetaField {
    Owner,
    Delegate,
    Caller,
    ReadySlot,
    ExpiryTs,
    RunsUsed,
    MaxRuns,
}

/// The expression tree, mirroring the TypeScript SDK's `Expression` union one to one.
#[derive(Clone, Debug)]
pub(crate) enum Node {
    Input(String),
    RowInput(String),
    Variable(String),
    Literal(Literal),
    AccountField(AccountRef, AccountField),
    AccountData {
        account: AccountRef,
        offset: Box<Offset>,
        ty: ReadType,
    },
    ReadBytes {
        value: Box<Expr>,
        offset: Box<Offset>,
        ty: ReadType,
    },
    SliceBytes {
        value: Box<Expr>,
        offset: Box<Offset>,
        length: Box<Length>,
    },
    ReturnData {
        offset: i64,
        ty: ReadType,
    },
    ClockSlot,
    ClockUnixTimestamp,
    ClockEpoch,
    LoopIndex,
    AccountGroupLength(String),
    Pda {
        program: AccountRef,
        seeds: Vec<Expr>,
        bump: Option<Box<Expr>>,
    },
    Sha256(Vec<DataPart>),
    VerifyMerkle {
        leaf: Box<Expr>,
        root: Box<Expr>,
        proof: Box<Expr>,
        mode: MerkleMode,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    MultiplyDivide {
        left: Box<Expr>,
        right: Box<Expr>,
        divisor: Box<Expr>,
        round_up: bool,
    },
    PowerOfTen {
        exponent: Box<Expr>,
        u64_out: bool,
    },
    SignedDelta {
        after: Box<Expr>,
        before: Box<Expr>,
        target: Option<SignedDeltaTarget>,
    },
    Neg(Box<Expr>),
    Abs(Box<Expr>),
    Not(Box<Expr>),
    Select {
        condition: Box<Expr>,
        if_true: Box<Expr>,
        if_false: Box<Expr>,
    },
    Cast {
        to: CastType,
        value: Box<Expr>,
    },
    InstructionCount(AccountRef),
    CurrentInstructionIndex(AccountRef),
    Instruction {
        sysvar: AccountRef,
        index: Box<Expr>,
        field: InstructionField,
    },
    InstructionAccount {
        sysvar: AccountRef,
        index: Box<Expr>,
        position: Box<Expr>,
        flags: bool,
    },
    InstructionData {
        sysvar: AccountRef,
        index: Box<Expr>,
        offset: Box<Expr>,
        ty: ReadType,
    },
    InstructionDataBytes {
        sysvar: AccountRef,
        index: Box<Expr>,
        offset: Box<Expr>,
        length: Box<Length>,
    },
    AccountDataBytes {
        account: AccountRef,
        offset: Box<Offset>,
        length: Box<Length>,
    },
    BytesLength(Box<Expr>),
    GrantMeta(GrantMetaField),
    ReadBoundParam {
        offset: Box<Offset>,
        ty: ReadType,
    },
    ReadBoundParamBytes {
        offset: Box<Offset>,
        length: Box<Length>,
    },
    ReadGrantState {
        offset: i64,
        ty: ReadType,
    },
    DutchBounty {
        min: Box<Expr>,
        max: Box<Expr>,
        duration: Box<Expr>,
        ready_slot: Option<Box<Expr>>,
    },
    /// An expression a constructor refused; compiling it fails with this message.
    Invalid(String),
}

/// A value computed at run time: an input, a constant, an account's field or data, a variable, or
/// arithmetic and logic over other expressions.
#[derive(Clone, Debug)]
pub struct Expr(pub(crate) Node);

impl Expr {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Expr(Node::Invalid(message.into()))
    }
}

/// One piece of invocation data, SHA-256 input, an emitted log, or return data.
#[derive(Clone, Debug)]
pub struct DataPart(pub(crate) DataNode);

#[derive(Clone, Debug)]
pub(crate) enum DataNode {
    Literal(Vec<u8>),
    Encoded(Encoding, Expr),
}

/// How an expression's value is written into invocation data, `sha256`, `emit`, or `set_return_data`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encoding {
    U8,
    U16,
    U32,
    I32,
    U64,
    I64,
    U128,
    I128,
    Pubkey,
    Bool,
    Bytes,
}

impl Encoding {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Encoding::U8 => "u8",
            Encoding::U16 => "u16",
            Encoding::U32 => "u32",
            Encoding::I32 => "i32",
            Encoding::U64 => "u64",
            Encoding::I64 => "i64",
            Encoding::U128 => "u128",
            Encoding::I128 => "i128",
            Encoding::Pubkey => "pubkey",
            Encoding::Bool => "bool",
            Encoding::Bytes => "bytes",
        }
    }
}

/// An account an invocation passes, with the privileges it passes it with.
#[derive(Clone, Debug)]
pub(crate) struct InvokeAccount {
    pub account: AccountRef,
    pub signer: bool,
    pub vault_signer: bool,
    pub writable: bool,
    pub dynamic_writable: bool,
}

/// A cross-program invocation. Build one with [`step::invoke`](super::step::invoke),
/// [`step::invoke_vault_signed`](super::step::invoke_vault_signed), or a helper such as
/// [`system_transfer`](super::system_transfer) / [`vault_system_transfer`](super::vault_system_transfer);
/// it converts into a [`Step`].
#[derive(Clone, Debug)]
pub struct Invoke {
    pub(crate) program: AccountRef,
    pub(crate) vault_signed: bool,
    pub(crate) accounts: Vec<InvokeAccount>,
    pub(crate) data: Vec<DataPart>,
    pub(crate) when: Option<Expr>,
    pub(crate) account_group: Option<String>,
    pub(crate) program_address: Option<[u8; 32]>,
    pub(crate) label: Option<String>,
}

impl Invoke {
    /// Passes `account` read-only and unsigned.
    pub fn readonly(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, false, false, false, false)
    }

    /// Passes `account` writable, unsigned.
    pub fn writable(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, false, false, true, false)
    }

    /// Passes `account` with its runtime writability (requires `Account::dynamic_writable()`).
    pub fn dynamic_writable(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, false, false, false, true)
    }

    /// Passes `account` as a read-only signer.
    pub fn signer(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, true, false, false, false)
    }

    /// Passes `account` as a writable signer.
    pub fn writable_signer(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, true, false, true, false)
    }

    /// Passes `account` as a signer with runtime writability (requires `Account::dynamic_writable()`).
    pub fn dynamic_writable_signer(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, true, false, false, true)
    }

    /// Passes `account` as a read-only `PolicyVault` PDA signer (`ACCOUNT_VAULT_SIGNER`, requires
    /// [`step::invoke_vault_signed`](super::step::invoke_vault_signed) and `.vault_signer()` on
    /// the account schema).
    pub fn vault_signer(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, false, true, false, false)
    }

    /// Passes `account` as a writable `PolicyVault` PDA signer (`ACCOUNT_VAULT_SIGNER |
    /// ACCOUNT_WRITABLE`, requires [`step::invoke_vault_signed`](super::step::invoke_vault_signed)
    /// and `.vault_signer().writable()` on the account schema).
    pub fn writable_vault_signer(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, false, true, true, false)
    }

    /// Passes `account` as a `PolicyVault` PDA signer with runtime writability (requires
    /// `Account::vault_signer().dynamic_writable()`).
    pub fn dynamic_writable_vault_signer(self, account: impl Into<AccountRef>) -> Self {
        self.account_with_vault_signer(account, false, true, false, true)
    }

    /// Passes `account` with the given static privileges. Each must also be declared on the account.
    pub fn account(self, account: impl Into<AccountRef>, signer: bool, writable: bool) -> Self {
        self.account_with_vault_signer(account, signer, false, writable, false)
    }

    /// Passes `account` with explicit signer, writable, and dynamic_writable flags.
    pub fn account_full(
        self,
        account: impl Into<AccountRef>,
        signer: bool,
        writable: bool,
        dynamic_writable: bool,
    ) -> Self {
        self.account_with_vault_signer(account, signer, false, writable, dynamic_writable)
    }

    /// Passes `account` with explicit signer, vault_signer, writable, and dynamic_writable flags.
    pub fn account_with_vault_signer(
        mut self,
        account: impl Into<AccountRef>,
        signer: bool,
        vault_signer: bool,
        writable: bool,
        dynamic_writable: bool,
    ) -> Self {
        self.accounts.push(InvokeAccount {
            account: account.into(),
            signer,
            vault_signer,
            writable,
            dynamic_writable,
        });
        self
    }

    /// Appends one part of the instruction data.
    pub fn data(mut self, part: DataPart) -> Self {
        self.data.push(part);
        self
    }

    /// Appends parts of the instruction data, in order.
    pub fn data_parts(mut self, parts: impl IntoIterator<Item = DataPart>) -> Self {
        self.data.extend(parts);
        self
    }

    /// Makes the invocation conditional: it runs only when `condition`, a `bool`, is true. A
    /// second guard is joined to the first with `and`, the first evaluated first.
    pub fn when(mut self, condition: impl Into<Expr>) -> Self {
        let condition = condition.into();
        self.when = Some(match self.when.take() {
            Some(existing) => super::expr::and(existing, condition),
            None => condition,
        });
        self
    }

    /// Forwards the members of a declared account group after the listed accounts.
    pub fn account_group(mut self, group: impl Into<String>) -> Self {
        self.account_group = Some(group.into());
        self
    }

    /// The program this invocation is written for. Compiling fails if the program account pins a
    /// different address.
    pub fn program_address(mut self, address: impl Into<Pubkey>) -> Self {
        self.program_address = Some(address.into().to_bytes());
        self
    }

    /// Names the step in the source map, so a failed run names it.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = non_empty(label.into());
        self
    }
}

/// A structured `OP_GUARD_SIGNER_GROUP` anti-drain check on a forwarded account group.
/// Converts into a [`Step`].
#[derive(Clone, Debug)]
pub struct GuardSignerGroup {
    pub(crate) group: String,
    pub(crate) signer: AccountRef,
    pub(crate) allowed: Vec<AccountRef>,
    pub(crate) require_sorted_unique: bool,
    pub(crate) allow_signer_writable: bool,
    pub(crate) label: Option<String>,
}

impl GuardSignerGroup {
    /// Allows `account` (a fixed or batch-row account) to appear writable in the guarded group
    /// even when owned by or authorized by `signer`.
    pub fn allow(mut self, account: impl Into<AccountRef>) -> Self {
        self.allowed.push(account.into());
        self
    }

    /// Allows multiple accounts to appear writable in the guarded group.
    pub fn allowed<A: Into<AccountRef>>(mut self, accounts: impl IntoIterator<Item = A>) -> Self {
        self.allowed.extend(accounts.into_iter().map(Into::into));
        self
    }

    /// Requires the group's account keys to be strictly ascending (duplicate-free).
    pub fn require_sorted_unique(mut self) -> Self {
        self.require_sorted_unique = true;
        self
    }

    /// Allows the signer account itself to appear writable in the group (disabled by default).
    pub fn allow_signer_writable(mut self) -> Self {
        self.allow_signer_writable = true;
        self
    }

    /// Names the step in the source map.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = non_empty(label.into());
        self
    }
}

/// Fluent builder for structured `if` / `else` blocks (`OP_IF` / `OP_ELSE` / `OP_ENDIF`).
/// Converts into a [`Step`].
#[derive(Clone, Debug)]
pub struct IfBranch {
    pub(crate) condition: Expr,
    pub(crate) then_steps: Vec<Step>,
    pub(crate) else_steps: Option<Vec<Step>>,
    pub(crate) label: Option<String>,
}

impl IfBranch {
    pub fn then_step(mut self, step: impl Into<Step>) -> Self {
        self.then_steps.push(step.into());
        self
    }

    pub fn then_steps<S: Into<Step>>(mut self, steps: impl IntoIterator<Item = S>) -> Self {
        self.then_steps.extend(steps.into_iter().map(Into::into));
        self
    }

    pub fn else_step(mut self, step: impl Into<Step>) -> Self {
        self.else_steps
            .get_or_insert_with(Vec::new)
            .push(step.into());
        self
    }

    pub fn else_steps<S: Into<Step>>(mut self, steps: impl IntoIterator<Item = S>) -> Self {
        self.else_steps
            .get_or_insert_with(Vec::new)
            .extend(steps.into_iter().map(Into::into));
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = non_empty(label.into());
        self
    }
}

/// A loop: [`step::for_each`](super::step::for_each) over the batch rows, or
/// [`step::repeat`](super::step::repeat) a counted number of times. It converts into a [`Step`].
#[derive(Clone, Debug)]
pub struct Loop {
    /// `Some((count, max))` for a `repeat`, `None` for a `forEach`.
    pub(crate) repeat: Option<(Expr, i64)>,
    pub(crate) steps: Vec<Step>,
    pub(crate) carry: Option<Vec<String>>,
    pub(crate) label: Option<String>,
}

impl Loop {
    /// Appends one step to the loop body.
    pub fn step(mut self, step: impl Into<Step>) -> Self {
        self.steps.push(step.into());
        self
    }

    /// Appends steps to the loop body, in order.
    pub fn steps<S: Into<Step>>(mut self, steps: impl IntoIterator<Item = S>) -> Self {
        self.steps.extend(steps.into_iter().map(Into::into));
        self
    }

    /// Carries a variable defined before the loop across passes and out of it. The body may
    /// rewrite it with `step::assign`.
    pub fn carry(mut self, name: impl Into<String>) -> Self {
        self.carry.get_or_insert_with(Vec::new).push(name.into());
        self
    }

    /// Names the step in the source map.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = non_empty(label.into());
        self
    }
}

/// One step of a template, mirroring the TypeScript SDK's `Step` union.
#[derive(Clone, Debug)]
pub struct Step(pub(crate) StepNode);

#[derive(Clone, Debug)]
pub(crate) enum StepNode {
    Require {
        condition: Expr,
        label: Option<String>,
    },
    Let {
        name: String,
        value: Expr,
        label: Option<String>,
    },
    Assign {
        name: String,
        value: Expr,
        label: Option<String>,
    },
    If {
        condition: Expr,
        then_steps: Vec<Step>,
        else_steps: Option<Vec<Step>>,
        label: Option<String>,
    },
    BreakIf {
        condition: Expr,
        label: Option<String>,
    },
    RevalidateAccount {
        account: AccountRef,
        label: Option<String>,
    },
    CaptureReturnData {
        name: String,
        expected_program: Option<AccountRef>,
        label: Option<String>,
    },
    GuardSignerGroup(GuardSignerGroup),
    Invoke(Invoke),
    WriteGrantState {
        offset: i64,
        ty: ReadType,
        value: Expr,
        label: Option<String>,
    },
    Emit {
        parts: Vec<DataPart>,
        label: Option<String>,
    },
    SetReturnData {
        parts: Vec<DataPart>,
        label: Option<String>,
    },
    Loop(Loop),
    Inline {
        module: TemplateModule,
        options: InlineModuleOptions,
        label: Option<String>,
    },
    /// A step a helper refused; compiling it fails with this message.
    Invalid(String),
}

impl Step {
    /// Names the step in the source map, so a failed run names it: `RequirementFailed at steps[2]
    /// (withinBudget)`.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        let label = non_empty(label.into());
        match &mut self.0 {
            StepNode::Require { label: slot, .. }
            | StepNode::Let { label: slot, .. }
            | StepNode::Assign { label: slot, .. }
            | StepNode::If { label: slot, .. }
            | StepNode::BreakIf { label: slot, .. }
            | StepNode::RevalidateAccount { label: slot, .. }
            | StepNode::CaptureReturnData { label: slot, .. }
            | StepNode::WriteGrantState { label: slot, .. }
            | StepNode::Emit { label: slot, .. }
            | StepNode::SetReturnData { label: slot, .. }
            | StepNode::Inline { label: slot, .. } => *slot = label,
            StepNode::GuardSignerGroup(guard) => guard.label = label,
            StepNode::Invoke(invoke) => invoke.label = label,
            StepNode::Loop(body) => body.label = label,
            StepNode::Invalid(_) => {}
        }
        self
    }

    pub(crate) fn label_text(&self) -> Option<&str> {
        match &self.0 {
            StepNode::Require { label, .. }
            | StepNode::Let { label, .. }
            | StepNode::Assign { label, .. }
            | StepNode::If { label, .. }
            | StepNode::BreakIf { label, .. }
            | StepNode::RevalidateAccount { label, .. }
            | StepNode::CaptureReturnData { label, .. }
            | StepNode::WriteGrantState { label, .. }
            | StepNode::Emit { label, .. }
            | StepNode::SetReturnData { label, .. }
            | StepNode::Inline { label, .. } => label.as_deref(),
            StepNode::GuardSignerGroup(guard) => guard.label.as_deref(),
            StepNode::Invoke(invoke) => invoke.label.as_deref(),
            StepNode::Loop(body) => body.label.as_deref(),
            StepNode::Invalid(_) => None,
        }
    }
}

impl From<Invoke> for Step {
    fn from(invoke: Invoke) -> Self {
        Step(StepNode::Invoke(invoke))
    }
}

impl From<Loop> for Step {
    fn from(body: Loop) -> Self {
        Step(StepNode::Loop(body))
    }
}

impl From<GuardSignerGroup> for Step {
    fn from(guard: GuardSignerGroup) -> Self {
        Step(StepNode::GuardSignerGroup(guard))
    }
}

impl From<IfBranch> for Step {
    fn from(branch: IfBranch) -> Self {
        let else_steps = branch.else_steps.filter(|steps| !steps.is_empty());
        Step(StepNode::If {
            condition: branch.condition,
            then_steps: branch.then_steps,
            else_steps,
            label: branch.label,
        })
    }
}

pub(crate) fn non_empty(label: String) -> Option<String> {
    (!label.is_empty()).then_some(label)
}

/// The batch a template runs `step::for_each` over: up to `max_iterations` (1..=64) rows of
/// accounts, and optionally of row inputs, supplied by the caller at run time.
#[derive(Clone, Debug)]
pub struct Batch {
    pub(crate) max_iterations: i64,
    pub(crate) min_iterations: i64,
    pub(crate) row: Vec<(String, Account)>,
    pub(crate) row_inputs: Vec<(String, Type)>,
}

impl Batch {
    /// A batch of at most `max_iterations` rows, from 1 to 64.
    pub fn new(max_iterations: u8) -> Self {
        Batch {
            max_iterations: max_iterations.into(),
            min_iterations: 0,
            row: Vec::new(),
            row_inputs: Vec::new(),
        }
    }

    /// Runs with fewer rows than this fail instead of succeeding vacuously.
    pub fn min_iterations(mut self, min_iterations: u8) -> Self {
        self.min_iterations = min_iterations.into();
        self
    }

    /// Declares an account each row supplies. Steps name it with `account::iteration(name)`.
    pub fn account(mut self, name: impl Into<String>, account: Account) -> Self {
        self.row.push((name.into(), account));
        self
    }

    /// Declares an input each row supplies, after the fixed inputs in the run data. Steps read it
    /// with `expr::row_input(name)`.
    pub fn input(mut self, name: impl Into<String>, ty: Type) -> Self {
        self.row_inputs.push((name.into(), ty));
        self
    }
}

/// A `BVM2` template definition, mirroring the TypeScript SDK's `defineTemplate` input: inputs,
/// accounts, an optional batch, account groups, and steps (including compile-time inlined
/// [`TemplateModule`]s). [`Template::compile`] lowers it to `BVM2` bytecode.
#[derive(Clone, Debug, Default)]
pub struct Template {
    pub(crate) inputs: Vec<(String, Type)>,
    pub(crate) accounts: Vec<(String, Account)>,
    pub(crate) batch: Option<Batch>,
    pub(crate) emit_event: bool,
    pub(crate) account_groups: Vec<String>,
    pub(crate) steps: Vec<Step>,
    /// Names declared twice, reported when the template compiles.
    pub(crate) duplicates: Vec<String>,
}

impl Template {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares a run input. Inputs are encoded in the run data in declaration order.
    pub fn input(mut self, name: impl Into<String>, ty: Type) -> Self {
        let name = name.into();
        if self.inputs.iter().any(|(other, _)| *other == name) {
            self.duplicates.push(format!("input {name}"));
        }
        self.inputs.push((name, ty));
        self
    }

    /// Declares a fixed account. Accounts are passed in declaration order.
    pub fn account(mut self, name: impl Into<String>, account: Account) -> Self {
        let name = name.into();
        if self.accounts.iter().any(|(other, _)| *other == name) {
            self.duplicates.push(format!("account {name}"));
        }
        self.accounts.push((name, account));
        self
    }

    /// Declares the batch rows `step::for_each` iterates.
    pub fn batch(mut self, batch: Batch) -> Self {
        self.batch = Some(batch);
        self
    }

    /// Declares a caller-sized group of accounts, supplied at run time after the batch rows.
    pub fn account_group(mut self, name: impl Into<String>) -> Self {
        self.account_groups.push(name.into());
        self
    }

    /// Emits a 48-byte `BEV2` data log after every successful run.
    pub fn emit_event(mut self) -> Self {
        self.emit_event = true;
        self
    }

    /// Appends one step.
    pub fn step(mut self, step: impl Into<Step>) -> Self {
        self.steps.push(step.into());
        self
    }

    /// Appends steps, in order.
    pub fn steps<S: Into<Step>>(mut self, steps: impl IntoIterator<Item = S>) -> Self {
        self.steps.extend(steps.into_iter().map(Into::into));
        self
    }

    /// Inlines a reusable [`TemplateModule`] at compile time (0 extra SVM CPI frames).
    pub fn inline_module(mut self, module: TemplateModule, options: InlineModuleOptions) -> Self {
        self.steps.push(super::builders::step::inline(module, options));
        self
    }
}
