//! `BVM2` step helpers: transfers, associated token accounts, PDA assertions, hardened Ed25519
//! signature binding, and zero-rent stateless Merkle allowlists (`OP_SHA256` + `OP_VERIFY_MERKLE`).
//! Each builds the exact same steps as `clients/js/src/helpers.ts`, compiling to identical bytes.

use solana_program::pubkey::Pubkey;

use super::builders::{data, step};
use super::expr::{self, var};
use super::model::*;

const SYSTEM_PROGRAM: [u8; 32] = [0; 32];
const TOKEN_PROGRAM: Pubkey = crate::TOKEN_PROGRAM_ID;
const ASSOCIATED_TOKEN_PROGRAM: Pubkey = crate::ASSOCIATED_TOKEN_PROGRAM_ID;

/// A System program transfer of `lamports`, a `u64`, from `from` (a writable signer) to `to`.
pub fn system_transfer(
    system_program: impl Into<AccountRef>,
    from: impl Into<AccountRef>,
    to: impl Into<AccountRef>,
    lamports: impl Into<Expr>,
) -> Invoke {
    step::invoke(system_program)
        .program_address(Pubkey::new_from_array(SYSTEM_PROGRAM))
        .writable_signer(from)
        .writable(to)
        .data(data::literal([2, 0, 0, 0]))
        .data(data::u64(lamports))
}

/// An SPL Token transfer of `amount`, a `u64`, from `source` to `destination`, signed by
/// `authority`.
pub fn token_transfer(
    token_program: impl Into<AccountRef>,
    source: impl Into<AccountRef>,
    destination: impl Into<AccountRef>,
    authority: impl Into<AccountRef>,
    amount: impl Into<Expr>,
) -> Invoke {
    step::invoke(token_program)
        .program_address(TOKEN_PROGRAM)
        .writable(source)
        .writable(destination)
        .signer(authority)
        .data(data::literal([3]))
        .data(data::u64(amount))
}

/// A vault-signed System program transfer of `lamports` (`u64`) via `OP_INVOKE_VAULT_SIGNED`.
/// `from` must declare `.vault_signer().writable()`.
pub fn vault_system_transfer(
    system_program: impl Into<AccountRef>,
    from: impl Into<AccountRef>,
    to: impl Into<AccountRef>,
    lamports: impl Into<Expr>,
) -> Invoke {
    step::invoke_vault_signed(system_program)
        .program_address(Pubkey::new_from_array(SYSTEM_PROGRAM))
        .writable_vault_signer(from)
        .writable(to)
        .data(data::literal([2, 0, 0, 0]))
        .data(data::u64(lamports))
}

/// A vault-signed SPL Token transfer of `amount` (`u64`) via `OP_INVOKE_VAULT_SIGNED`.
/// `authority` must declare `.vault_signer()`.
pub fn vault_token_transfer(
    token_program: impl Into<AccountRef>,
    source: impl Into<AccountRef>,
    destination: impl Into<AccountRef>,
    authority: impl Into<AccountRef>,
    amount: impl Into<Expr>,
) -> Invoke {
    step::invoke_vault_signed(token_program)
        .program_address(TOKEN_PROGRAM)
        .writable(source)
        .writable(destination)
        .vault_signer(authority)
        .data(data::literal([3]))
        .data(data::u64(amount))
}

/// Rolling window duration accepted by [`GrantDailyLimit::window_seconds`]: a constant seconds
/// count (`i64` / `u64` / `i32` / `u32`, converted to `expr::i64`) or any `i64` [`Expr`] (such as
/// `expr::read_bound_param(16, ReadType::I64)`).
#[derive(Clone, Debug)]
pub struct WindowSeconds(pub(crate) Expr);

impl From<i64> for WindowSeconds {
    fn from(seconds: i64) -> Self {
        Self(expr::i64(seconds))
    }
}

impl From<i32> for WindowSeconds {
    fn from(seconds: i32) -> Self {
        Self(expr::i64(i64::from(seconds)))
    }
}

impl From<u64> for WindowSeconds {
    fn from(seconds: u64) -> Self {
        match i64::try_from(seconds) {
            Ok(v) => Self(expr::i64(v)),
            Err(_) => Self(Expr::invalid(format!(
                "windowSeconds {seconds} exceeds i64::MAX"
            ))),
        }
    }
}

impl From<u32> for WindowSeconds {
    fn from(seconds: u32) -> Self {
        Self(expr::i64(i64::from(seconds)))
    }
}

impl From<Expr> for WindowSeconds {
    fn from(expr: Expr) -> Self {
        Self(expr)
    }
}

impl From<&Expr> for WindowSeconds {
    fn from(expr: &Expr) -> Self {
        Self(expr.clone())
    }
}

/// Branchless rolling-window spend limit stored in 16 bytes of `grant.state`:
/// `[window_start_ts: i64 (off..off+8), spent_in_window: u64 (off+8..off+16)]`.
///
/// Uses `OP_CLOCK(UNIX_TIMESTAMP)` + `OP_SELECT` + `OP_REQUIRE` + `OP_READ/WRITE_GRANT_STATE`
/// with zero clock-tainted control flow (`CAP_NO_CLOCK_BRANCH` & `CAP_VAULT_ELIGIBLE` preserved).
/// Converts directly into an iterator of [`Step`]s for `.steps(grant_daily_limit(...))`.
#[derive(Clone, Debug)]
pub struct GrantDailyLimit {
    spend_amount: Expr,
    daily_limit: Expr,
    window_seconds: Expr,
    state_offset: u16,
    name: String,
}

/// Creates a branchless rolling-window spend limit helper over 16 bytes of `grant.state`
/// (default `window_seconds = 86_400`, `state_offset = 0`, `name = "dailyLimit"`).
pub fn grant_daily_limit(
    spend_amount: impl Into<Expr>,
    daily_limit: impl Into<Expr>,
) -> GrantDailyLimit {
    GrantDailyLimit {
        spend_amount: spend_amount.into(),
        daily_limit: daily_limit.into(),
        window_seconds: expr::i64(86_400),
        state_offset: 0,
        name: "dailyLimit".into(),
    }
}

impl GrantDailyLimit {
    /// Overrides the rolling window duration in seconds (default `86_400` = 24 hours).
    pub fn window_seconds(mut self, window: impl Into<WindowSeconds>) -> Self {
        self.window_seconds = window.into().0;
        self
    }

    /// Overrides the byte offset in `grant.state` for the 16-byte `(windowStart: i64, spent: u64)`
    /// record (default `0`, must leave 16 bytes within `128`).
    pub fn state_offset(mut self, offset: u16) -> Self {
        self.state_offset = offset;
        self
    }

    /// Overrides the variable and step-label prefix (default `"dailyLimit"`).
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Expands the helper into the exact 9 steps emitted by TypeScript `grantDailyLimit`.
    pub fn steps(&self) -> Vec<Step> {
        let offset = usize::from(self.state_offset);
        if offset + 16 > ballista_common::template::MAX_GRANT_STATE_LEN {
            return vec![Step(StepNode::Invalid(format!(
                "grantDailyLimit stateOffset {offset} must leave 16 bytes within {}",
                ballista_common::template::MAX_GRANT_STATE_LEN
            )))];
        }
        let prefix = &self.name;
        let now_var = format!("{prefix}Now");
        let start_var = format!("{prefix}WindowStart");
        let spent_var = format!("{prefix}Spent");
        let new_window_var = format!("{prefix}IsNewWindow");
        let next_spent_var = format!("{prefix}NextSpent");
        let next_window_var = format!("{prefix}NextWindow");

        vec![
            step::let_(&now_var, expr::clock_unix_timestamp()).label(format!("{prefix}ReadClock")),
            step::let_(
                &start_var,
                expr::read_grant_state(self.state_offset, ReadType::I64),
            )
            .label(format!("{prefix}ReadWindowStart")),
            step::let_(
                &spent_var,
                expr::read_grant_state(self.state_offset + 8, ReadType::U64),
            )
            .label(format!("{prefix}ReadSpent")),
            step::let_(
                &new_window_var,
                (var(&now_var) - var(&start_var)).gte(self.window_seconds.clone()),
            )
            .label(format!("{prefix}CheckWindowRollover")),
            step::let_(
                &next_spent_var,
                expr::select(var(&new_window_var), expr::u64(0), var(&spent_var))
                    + self.spend_amount.clone(),
            )
            .label(format!("{prefix}ComputeNextSpent")),
            step::let_(
                &next_window_var,
                expr::select(var(&new_window_var), var(&now_var), var(&start_var)),
            )
            .label(format!("{prefix}ComputeNextWindow")),
            step::require(var(&next_spent_var).lte(self.daily_limit.clone()))
                .label(format!("{prefix}WithinCap")),
            step::write_grant_state(self.state_offset, ReadType::I64, var(&next_window_var))
                .label(format!("{prefix}WriteWindowStart")),
            step::write_grant_state(self.state_offset + 8, ReadType::U64, var(&next_spent_var))
                .label(format!("{prefix}WriteSpent")),
        ]
    }
}

impl IntoIterator for GrantDailyLimit {
    type Item = Step;
    type IntoIter = std::vec::IntoIter<Step>;

    fn into_iter(self) -> Self::IntoIter {
        self.steps().into_iter()
    }
}

impl IntoIterator for &GrantDailyLimit {
    type Item = Step;
    type IntoIter = std::vec::IntoIter<Step>;

    fn into_iter(self) -> Self::IntoIter {
        self.steps().into_iter()
    }
}

/// The accounts an associated token account's creation names.
#[derive(Clone, Debug)]
pub struct AtaAccounts {
    pub associated_token_program: AccountRef,
    pub payer: AccountRef,
    pub associated_token_account: AccountRef,
    pub owner: AccountRef,
    pub mint: AccountRef,
    pub system_program: AccountRef,
    pub token_program: AccountRef,
}

/// The Associated Token program's `Create`: fails if the account exists.
pub fn create_associated_token_account(accounts: AtaAccounts) -> Invoke {
    step::invoke(accounts.associated_token_program)
        .program_address(ASSOCIATED_TOKEN_PROGRAM)
        .writable_signer(accounts.payer)
        .writable(accounts.associated_token_account)
        .readonly(accounts.owner)
        .readonly(accounts.mint)
        .readonly(accounts.system_program)
        .readonly(accounts.token_program)
}

/// `Create`, guarded on the account being empty: an existing account is left alone.
pub fn ensure_associated_token_account(accounts: AtaAccounts) -> Invoke {
    let is_missing = expr::is_empty(accounts.associated_token_account.clone());
    create_associated_token_account(accounts).when(is_missing)
}

/// Requires that `account`'s key is the program address of `seeds` under `program`.
pub fn assert_pda(
    account: impl Into<AccountRef>,
    program: impl Into<AccountRef>,
    seeds: impl IntoIterator<Item = Expr>,
) -> AssertPda {
    AssertPda {
        account: account.into(),
        program: program.into(),
        seeds: seeds.into_iter().collect(),
        bump: None,
        label: None,
    }
}

/// Requires that `associated_token_account` is the associated token account of `owner` for
/// `mint` under `token_program`.
pub fn assert_ata(
    associated_token_account: impl Into<AccountRef>,
    owner: impl Into<AccountRef>,
    mint: impl Into<AccountRef>,
    token_program: impl Into<AccountRef>,
    associated_token_program: impl Into<AccountRef>,
) -> AssertPda {
    assert_pda(
        associated_token_account,
        associated_token_program,
        [expr::key(owner), expr::key(token_program), expr::key(mint)],
    )
}

/// Alias for [`assert_ata`].
pub fn assert_associated_token_account(
    associated_token_account: impl Into<AccountRef>,
    owner: impl Into<AccountRef>,
    mint: impl Into<AccountRef>,
    token_program: impl Into<AccountRef>,
    associated_token_program: impl Into<AccountRef>,
) -> AssertPda {
    assert_ata(
        associated_token_account,
        owner,
        mint,
        token_program,
        associated_token_program,
    )
}

/// A PDA assertion from [`assert_pda`] or [`assert_ata`]; converts into a [`Step`].
#[derive(Clone, Debug)]
pub struct AssertPda {
    account: AccountRef,
    program: AccountRef,
    seeds: Vec<Expr>,
    bump: Option<Expr>,
    label: Option<String>,
}

impl AssertPda {
    pub fn bump(mut self, bump: impl Into<Expr>) -> Self {
        self.bump = Some(bump.into());
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = non_empty(label.into());
        self
    }
}

impl From<AssertPda> for Step {
    fn from(assertion: AssertPda) -> Self {
        let address = match assertion.bump {
            Some(bump) => expr::pda_with_bump(assertion.program, assertion.seeds, bump),
            None => expr::pda(assertion.program, assertion.seeds),
        };
        let step = step::require(expr::key(assertion.account).eq(address));
        match assertion.label {
            Some(label) => step.label(label),
            None => step,
        }
    }
}

// ----------------------------------------------------------------------------- provenance checks

fn offset_is_constant(offset: &Offset) -> bool {
    match offset {
        Offset::Static(_) => true,
        Offset::Dynamic(e) => is_template_constant(e),
    }
}

fn length_is_constant(length: &Length) -> bool {
    match length {
        Length::Static(_) => true,
        Length::Dynamic(e) => is_template_constant(e),
    }
}

fn offset_is_trusted_signer(offset: &Offset) -> bool {
    match offset {
        Offset::Static(_) => true,
        Offset::Dynamic(e) => is_trusted_signer_expression(e),
    }
}

fn length_is_trusted_signer(length: &Length) -> bool {
    match length {
        Length::Static(_) => true,
        Length::Dynamic(e) => is_trusted_signer_expression(e),
    }
}

/// Strict allow-list provenance check for template-constant expressions (e.g., Merkle roots).
/// Refuses inputs, row inputs, variables, account reads, introspection, clock, and loop index.
pub fn is_template_constant(value: &Expr) -> bool {
    match &value.0 {
        Node::Literal(_) => true,
        Node::Binary { left, right, .. } => {
            is_template_constant(left) && is_template_constant(right)
        }
        Node::MultiplyDivide {
            left,
            right,
            divisor,
            ..
        } => {
            is_template_constant(left)
                && is_template_constant(right)
                && is_template_constant(divisor)
        }
        Node::PowerOfTen { exponent, .. } => is_template_constant(exponent),
        Node::SignedDelta { after, before, .. } => {
            is_template_constant(after) && is_template_constant(before)
        }
        Node::Neg(v) | Node::Abs(v) | Node::Not(v) | Node::BytesLength(v) => {
            is_template_constant(v)
        }
        Node::Cast { value, .. } => is_template_constant(value),
        Node::Select {
            condition,
            if_true,
            if_false,
        } => {
            is_template_constant(condition)
                && is_template_constant(if_true)
                && is_template_constant(if_false)
        }
        Node::ReadBytes { value, offset, .. } => {
            is_template_constant(value) && offset_is_constant(offset)
        }
        Node::SliceBytes {
            value,
            offset,
            length,
        } => {
            is_template_constant(value)
                && offset_is_constant(offset)
                && length_is_constant(length)
        }
        Node::Sha256(parts) => parts.iter().all(|p| match &p.0 {
            DataNode::Literal(_) => true,
            DataNode::Encoded(_, v) => is_template_constant(v),
        }),
        _ => false,
    }
}

/// Strict allow-list provenance check for `ed25519_signature`'s `signer` expression, mirroring
/// `clients/js/src/helpers.ts:isTrustedSignerExpression`.
///
/// Allows only template constants, direct account keys (`AccountField::Key`), or PDAs / hashes /
/// selects derived exclusively from those trusted sources. Refuses `input`, `row_input`,
/// `variable`, `account_data`, `account_data_bytes`, `return_data`, `instruction_*` reads,
/// `clock_*`, and `loop_index`.
pub fn is_trusted_signer_expression(value: &Expr) -> bool {
    match &value.0 {
        Node::Literal(_) => true,
        Node::AccountField(_, AccountField::Key) => true,
        Node::Pda { seeds, bump, .. } => {
            seeds.iter().all(is_trusted_signer_expression)
                && bump
                    .as_ref()
                    .is_none_or(|b| is_trusted_signer_expression(b))
        }
        Node::Sha256(parts) => parts.iter().all(|p| match &p.0 {
            DataNode::Literal(_) => true,
            DataNode::Encoded(_, v) => is_trusted_signer_expression(v),
        }),
        Node::Binary { left, right, .. } => {
            is_trusted_signer_expression(left) && is_trusted_signer_expression(right)
        }
        Node::MultiplyDivide {
            left,
            right,
            divisor,
            ..
        } => {
            is_trusted_signer_expression(left)
                && is_trusted_signer_expression(right)
                && is_trusted_signer_expression(divisor)
        }
        Node::PowerOfTen { exponent, .. } => is_trusted_signer_expression(exponent),
        Node::SignedDelta { after, before, .. } => {
            is_trusted_signer_expression(after) && is_trusted_signer_expression(before)
        }
        Node::Neg(v) | Node::Abs(v) | Node::Not(v) | Node::BytesLength(v) => {
            is_trusted_signer_expression(v)
        }
        Node::Cast { value, .. } => is_trusted_signer_expression(value),
        Node::Select {
            condition,
            if_true,
            if_false,
        } => {
            is_trusted_signer_expression(condition)
                && is_trusted_signer_expression(if_true)
                && is_trusted_signer_expression(if_false)
        }
        Node::ReadBytes { value, offset, .. } => {
            is_trusted_signer_expression(value) && offset_is_trusted_signer(offset)
        }
        Node::SliceBytes {
            value,
            offset,
            length,
        } => {
            is_trusted_signer_expression(value)
                && offset_is_trusted_signer(offset)
                && length_is_trusted_signer(length)
        }
        _ => false,
    }
}

fn expr_kind_name(expr: &Expr) -> &'static str {
    match &expr.0 {
        Node::Input(_) => "input",
        Node::RowInput(_) => "rowInput",
        Node::Variable(_) => "variable",
        Node::Literal(_) => "literal",
        Node::AccountField(_, _) => "accountField",
        Node::AccountData { .. } => "accountData",
        Node::AccountDataBytes { .. } => "accountDataBytes",
        Node::ReadBytes { .. } => "readBytes",
        Node::SliceBytes { .. } => "sliceBytes",
        Node::ReturnData { .. } => "returnData",
        Node::ClockSlot | Node::ClockUnixTimestamp | Node::ClockEpoch => "clock",
        Node::LoopIndex => "loopIndex",
        Node::AccountGroupLength(_) => "accountGroupLength",
        Node::Pda { .. } => "pda",
        Node::Sha256(_) => "sha256",
        Node::VerifyMerkle { .. } => "verifyMerkle",
        Node::Binary { .. } => "binary",
        Node::MultiplyDivide { .. } => "multiplyDivide",
        Node::PowerOfTen { .. } => "powerOfTen",
        Node::SignedDelta { .. } => "signedDelta",
        Node::Neg(_) => "neg",
        Node::Abs(_) => "abs",
        Node::Not(_) => "not",
        Node::Select { .. } => "select",
        Node::Cast { .. } => "cast",
        Node::InstructionCount(_) => "instructionCount",
        Node::CurrentInstructionIndex(_) => "currentInstructionIndex",
        Node::Instruction { .. } => "instruction",
        Node::InstructionAccount { .. } => "instructionAccount",
        Node::InstructionData { .. } => "instructionData",
        Node::InstructionDataBytes { .. } => "instructionDataBytes",
        Node::BytesLength(_) => "bytesLength",
        Node::GrantMeta(_) => "grantMeta",
        Node::ReadBoundParam { .. } => "readBoundParam",
        Node::ReadBoundParamBytes { .. } => "readBoundParamBytes",
        Node::ReadGrantState { .. } => "readGrantState",
        Node::DutchBounty { .. } => "dutchBounty",
        Node::Invalid(_) => "invalid",
    }
}

// ------------------------------------------------------------------------------------- Ed25519

const SIGNATURE_COUNT: usize = 0;
const SIGNATURE_INSTRUCTION_INDEX: usize = 4;
const PUBLIC_KEY_OFFSET: u64 = 6;
const PUBLIC_KEY_INSTRUCTION_INDEX: usize = 8;
const MESSAGE_DATA_OFFSET: u64 = 10;
const MESSAGE_DATA_SIZE: usize = 12;
const MESSAGE_INSTRUCTION_INDEX: usize = 14;
const THIS_INSTRUCTION: u128 = 0xffff;

/// Binds an Ed25519 signature verified by the transaction's Ed25519 precompile instruction to this
/// template. `signer` must satisfy [`is_trusted_signer_expression`].
pub fn ed25519_signature(
    sysvar: impl Into<AccountRef>,
    index: impl Into<Expr>,
    signer: impl Into<Expr>,
    message_length: u32,
) -> Ed25519Signature {
    Ed25519Signature {
        sysvar: sysvar.into(),
        index: index.into(),
        signer: signer.into(),
        message_length,
        name: "signature".into(),
    }
}

/// See [`ed25519_signature`].
#[derive(Clone, Debug)]
pub struct Ed25519Signature {
    sysvar: AccountRef,
    index: Expr,
    signer: Expr,
    message_length: u32,
    name: String,
}

impl Ed25519Signature {
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    fn refusal(&self) -> Option<String> {
        if self.message_length < 1 || self.message_length > 0xffff {
            return Some("messageLength must be from 1 to 65535 bytes".into());
        }
        if !is_trusted_signer_expression(&self.signer) {
            return Some(format!(
                "signer must be a key the transaction's builder cannot choose (a literal pubkey, an account key, or a trusted derivation), not a {} expression",
                expr_kind_name(&self.signer)
            ));
        }
        None
    }

    fn offset_field(&self, offset: u64) -> Expr {
        expr::instruction_data(
            self.sysvar.clone(),
            var(format!("{}Instruction", self.name)),
            offset,
            ReadType::U16,
        )
    }

    /// The steps that bind the signature. Put them before any step that reads [`Self::field`].
    pub fn steps(&self) -> Vec<Step> {
        if let Some(message) = self.refusal() {
            return vec![Step(StepNode::Invalid(message))];
        }
        let name = &self.name;
        let instruction = var(format!("{name}Instruction"));
        let mut mask = 0u128;
        let mut expected = 0u128;
        for (offset, width, value) in [
            (SIGNATURE_COUNT, 1, 1),
            (SIGNATURE_INSTRUCTION_INDEX, 2, THIS_INSTRUCTION),
            (PUBLIC_KEY_INSTRUCTION_INDEX, 2, THIS_INSTRUCTION),
            (MESSAGE_DATA_SIZE, 2, u128::from(self.message_length)),
            (MESSAGE_INSTRUCTION_INDEX, 2, THIS_INSTRUCTION),
        ] {
            let shift = offset * 8;
            mask |= ((1u128 << (width * 8)) - 1) << shift;
            expected |= value << shift;
        }
        vec![
            step::let_(format!("{name}Instruction"), self.index.clone())
                .label(format!("{name}InstructionIndex")),
            step::require(
                expr::instruction_program(self.sysvar.clone(), instruction.clone())
                    .eq(expr::pubkey(crate::ED25519_PROGRAM_ID)),
            )
            .label(format!("{name}IsEd25519")),
            step::require(
                (expr::instruction_data(
                    self.sysvar.clone(),
                    instruction.clone(),
                    0,
                    ReadType::U128,
                ) & expr::u128(mask))
                .eq(expr::u128(expected)),
            )
            .label(format!("{name}IsOneSelfContainedSignature")),
            step::require(
                expr::instruction_data(
                    self.sysvar.clone(),
                    instruction,
                    self.offset_field(PUBLIC_KEY_OFFSET),
                    ReadType::Pubkey,
                )
                .eq(self.signer.clone()),
            )
            .label(format!("{name}IsBySigner")),
            step::let_(
                format!("{name}Message"),
                self.offset_field(MESSAGE_DATA_OFFSET),
            )
            .label(format!("{name}MessageOffset")),
        ]
    }

    /// The value at `offset` in the signed message. The whole read must lie inside the message.
    pub fn field(&self, offset: u32, ty: ReadType) -> Expr {
        if let Some(message) = self.refusal() {
            return Expr::invalid(message);
        }
        if offset as usize + ty.width() > self.message_length as usize {
            return Expr::invalid(format!(
                "{} at {offset} does not lie inside the {}-byte signed message",
                ty.name(),
                self.message_length
            ));
        }
        let message = var(format!("{}Message", self.name));
        let at = if offset == 0 {
            message
        } else {
            message + expr::u64(offset.into())
        };
        expr::instruction_data(
            self.sysvar.clone(),
            var(format!("{}Instruction", self.name)),
            at,
            ty,
        )
    }
}

// ------------------------------------------------------------------- stateless Merkle allowlists

/// Default 8-byte domain tag separating Merkle allowlist leaves from internal 64-byte nodes.
pub const MERKLE_LEAF_DOMAIN: &[u8] = b"BVM2LEAF";

/// Hashes `data` with the default [`MERKLE_LEAF_DOMAIN`] into a 32-byte Merkle leaf.
pub fn hash_merkle_leaf(data: &[u8]) -> [u8; 32] {
    hash_merkle_leaf_with_domain(data, MERKLE_LEAF_DOMAIN)
}

/// Hashes `data` with a custom domain prefix into a 32-byte Merkle leaf.
pub fn hash_merkle_leaf_with_domain(data: &[u8], domain: &[u8]) -> [u8; 32] {
    solana_sha256_hasher::hashv(&[domain, data]).to_bytes()
}

/// Hashes two 32-byte nodes in sorted-pair order (`min || max`), matching `OP_VERIFY_MERKLE(sorted)`.
pub fn merkle_hash_sorted_pair(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let (first, second) = if left <= right {
        (left, right)
    } else {
        (right, left)
    };
    solana_sha256_hasher::hashv(&[first, second]).to_bytes()
}

/// Hashes two 32-byte nodes in positional order (`left || right`), matching
/// `OP_VERIFY_MERKLE(positional)`.
pub fn merkle_hash_positional(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    solana_sha256_hasher::hashv(&[left, right]).to_bytes()
}

/// Binary Merkle tree built by [`build_merkle_tree`].
#[derive(Clone, Debug)]
pub struct MerkleTree {
    levels: Vec<Vec<[u8; 32]>>,
    mode: MerkleMode,
}

impl MerkleTree {
    pub fn root(&self) -> [u8; 32] {
        self.levels
            .last()
            .and_then(|top| top.first().copied())
            .expect("MerkleTree always has at least one leaf")
    }

    pub fn leaf_count(&self) -> usize {
        self.levels.first().map_or(0, Vec::len)
    }

    /// Generates the proof bytes for leaf `index`, formatted for `OP_VERIFY_MERKLE` in this tree's
    /// [`MerkleMode`].
    pub fn proof_for(&self, index: usize) -> Vec<u8> {
        assert!(index < self.leaf_count(), "Leaf index {index} out of range");
        let mut proof = Vec::new();
        let mut cursor = index;
        for level in &self.levels[..self.levels.len() - 1] {
            let is_right = (cursor & 1) == 1;
            let sib_idx = if is_right {
                cursor - 1
            } else {
                (cursor + 1).min(level.len() - 1)
            };
            let sibling = &level[sib_idx];
            match self.mode {
                MerkleMode::Sorted => proof.extend_from_slice(sibling),
                MerkleMode::Positional => {
                    // side=0 => sha256(sib || h) (current node is right)
                    // side=1 => sha256(h || sib) (current node is left)
                    proof.push(if is_right { 0 } else { 1 });
                    proof.extend_from_slice(sibling);
                }
            }
            cursor >>= 1;
        }
        proof
    }
}

/// Builds a binary Merkle tree over `leaves` (`>= 1` 32-byte hashes) in `mode`.
pub fn build_merkle_tree(leaves: &[[u8; 32]], mode: MerkleMode) -> Result<MerkleTree, String> {
    if leaves.is_empty() {
        return Err("Merkle tree requires at least one leaf".into());
    }
    let mut levels = vec![leaves.to_vec()];
    while levels.last().unwrap().len() > 1 {
        let prev = levels.last().unwrap();
        let mut next = Vec::with_capacity(prev.len().div_ceil(2));
        for pair in prev.chunks(2) {
            let left = &pair[0];
            let right = pair.get(1).unwrap_or(left);
            let parent = match mode {
                MerkleMode::Sorted => merkle_hash_sorted_pair(left, right),
                MerkleMode::Positional => merkle_hash_positional(left, right),
            };
            next.push(parent);
        }
        levels.push(next);
    }
    Ok(MerkleTree { levels, mode })
}

/// Pinned Merkle root input accepted by [`merkle_allowlist`]: a 32-byte array, a [`Pubkey`], or a
/// template-constant `pubkey` [`Expr`].
#[derive(Clone, Debug)]
pub struct MerkleRoot(pub(crate) Expr);

impl From<[u8; 32]> for MerkleRoot {
    fn from(root: [u8; 32]) -> Self {
        Self(expr::pubkey(Pubkey::new_from_array(root)))
    }
}

impl From<&[u8; 32]> for MerkleRoot {
    fn from(root: &[u8; 32]) -> Self {
        Self(expr::pubkey(Pubkey::new_from_array(*root)))
    }
}

impl From<Pubkey> for MerkleRoot {
    fn from(root: Pubkey) -> Self {
        Self(expr::pubkey(root))
    }
}

impl From<Expr> for MerkleRoot {
    fn from(expr: Expr) -> Self {
        Self(expr)
    }
}

impl From<&Expr> for MerkleRoot {
    fn from(expr: &Expr) -> Self {
        Self(expr.clone())
    }
}

#[derive(Clone, Debug)]
enum MerkleSource {
    Member(Expr),
    Leaf(Expr),
    LeafParts(Vec<DataPart>),
}

/// Zero-rent stateless Merkle allowlist assertion (`OP_SHA256` + `OP_VERIFY_MERKLE`); converts
/// into a [`Step`].
#[derive(Clone, Debug)]
pub struct MerkleAllowlist {
    source: MerkleSource,
    domain: Vec<u8>,
    root: Expr,
    proof: Expr,
    mode: MerkleMode,
    label: Option<String>,
}

/// Checks that `member` (a `pubkey` expression, hashed with [`MERKLE_LEAF_DOMAIN`]) is in the
/// pinned Merkle `root` using caller-supplied `proof` (`bytes`).
pub fn merkle_allowlist(
    member: impl Into<Expr>,
    root: impl Into<MerkleRoot>,
    proof: impl Into<Expr>,
) -> MerkleAllowlist {
    MerkleAllowlist {
        source: MerkleSource::Member(member.into()),
        domain: MERKLE_LEAF_DOMAIN.to_vec(),
        root: root.into().0,
        proof: proof.into(),
        mode: MerkleMode::Sorted,
        label: None,
    }
}

/// Checks a pre-hashed 32-byte `leaf` (`pubkey`) against pinned Merkle `root` and `proof`.
pub fn merkle_allowlist_leaf(
    leaf: impl Into<Expr>,
    root: impl Into<MerkleRoot>,
    proof: impl Into<Expr>,
) -> MerkleAllowlist {
    MerkleAllowlist {
        source: MerkleSource::Leaf(leaf.into()),
        domain: MERKLE_LEAF_DOMAIN.to_vec(),
        root: root.into().0,
        proof: proof.into(),
        mode: MerkleMode::Sorted,
        label: None,
    }
}

/// Hashes custom `leaf_parts` via `OP_SHA256` and checks membership against pinned Merkle `root`.
pub fn merkle_allowlist_parts(
    leaf_parts: impl IntoIterator<Item = DataPart>,
    root: impl Into<MerkleRoot>,
    proof: impl Into<Expr>,
) -> MerkleAllowlist {
    MerkleAllowlist {
        source: MerkleSource::LeafParts(leaf_parts.into_iter().collect()),
        domain: MERKLE_LEAF_DOMAIN.to_vec(),
        root: root.into().0,
        proof: proof.into(),
        mode: MerkleMode::Sorted,
        label: None,
    }
}

impl MerkleAllowlist {
    /// Overrides the leaf domain tag (default [`MERKLE_LEAF_DOMAIN`] = `b"BVM2LEAF"`).
    pub fn domain(mut self, domain: impl AsRef<[u8]>) -> Self {
        self.domain = domain.as_ref().to_vec();
        self
    }

    /// Selects sorted-pair or positional proof verification. Default [`MerkleMode::Sorted`].
    pub fn mode(mut self, mode: MerkleMode) -> Self {
        self.mode = mode;
        self
    }

    /// Overrides the step label (default `"inAllowlist"`).
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = non_empty(label.into());
        self
    }
}

impl From<MerkleAllowlist> for Step {
    fn from(check: MerkleAllowlist) -> Self {
        if !is_template_constant(&check.root) {
            return Step(StepNode::Invalid(
                "merkleAllowlist root must be a pinned template constant, not a caller-supplied input or read".into(),
            ));
        }
        let leaf_expr = match check.source {
            MerkleSource::Leaf(leaf) => leaf,
            MerkleSource::LeafParts(parts) => expr::sha256(parts),
            MerkleSource::Member(member) => {
                expr::sha256([data::literal(check.domain), data::pubkey(member)])
            }
        };
        let label = check.label.unwrap_or_else(|| "inAllowlist".into());
        step::require(expr::verify_merkle_with_mode(
            leaf_expr,
            check.root,
            check.proof,
            check.mode,
        ))
        .label(label)
    }
}
