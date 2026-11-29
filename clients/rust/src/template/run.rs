//! Building `Run`, `RunChecked`, and `RunInline` instructions from a compiled `BVM2` template by
//! name, with narrow wire input encoding, `dynamic_writable` overrides, caller-attached
//! Lighthouse v2 post-condition trailers, and rich `BVM2` error explanation (`explain_run_error`).

use core::fmt;

use ballista_common::template::{
    DecodedError, ErrorSource, MAX_INLINE_PAYLOAD_LEN, MAX_INPUT_BYTES, MAX_RUNTIME_ACCOUNTS,
};
use solana_program::{
    instruction::{AccountMeta, Instruction},
    pubkey::Pubkey,
};

use crate::grant::{
    decode_missing_vault_capabilities, run_as_grant_for_program, GrantError, RunAsGrantParams,
};
use crate::logs::failed_invocation;
use crate::trailer::{
    encode_post_condition_specs, PostConditionBuilder, PostConditionSpec, TrailerError,
};

use super::compile::{CompiledTemplate, SourceMapEntry};
use super::model::{Account, Type};

/// Why a run could not be built: a missing or unknown name, a value of the wrong type, a row
/// count outside the template's range, an account that does not match its pinned address, or an
/// invalid post-condition trailer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunError {
    message: String,
}

impl RunError {
    fn new(message: impl Into<String>) -> Self {
        RunError {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for RunError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RunError {}

impl From<TrailerError> for RunError {
    fn from(err: TrailerError) -> Self {
        RunError::new(err.to_string())
    }
}

impl From<GrantError> for RunError {
    fn from(err: GrantError) -> Self {
        RunError::new(err.to_string())
    }
}

/// A run input's value: an integer, a `bool`, or bytes (a `pubkey` is its 32 bytes). Checked
/// against the declared type (including `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`) when
/// the run is built.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RunValue {
    Integer(Integer),
    Bool(bool),
    Bytes(Vec<u8>),
}

/// An integer of any Rust width, kept exactly until it is checked against the declared type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Integer {
    negative: bool,
    magnitude: u128,
}

macro_rules! unsigned {
    ($($ty:ty),*) => {$(
        impl From<$ty> for RunValue {
            fn from(value: $ty) -> Self {
                RunValue::Integer(Integer { negative: false, magnitude: value as u128 })
            }
        }
    )*};
}
macro_rules! signed {
    ($($ty:ty),*) => {$(
        impl From<$ty> for RunValue {
            fn from(value: $ty) -> Self {
                RunValue::Integer(Integer {
                    negative: value < 0,
                    magnitude: (value as i128).unsigned_abs(),
                })
            }
        }
    )*};
}
unsigned!(u8, u16, u32, u64, u128, usize);
signed!(i8, i16, i32, i64, i128, isize);

impl From<bool> for RunValue {
    fn from(value: bool) -> Self {
        RunValue::Bool(value)
    }
}

impl From<Pubkey> for RunValue {
    fn from(value: Pubkey) -> Self {
        RunValue::Bytes(value.to_bytes().to_vec())
    }
}

impl From<&Pubkey> for RunValue {
    fn from(value: &Pubkey) -> Self {
        RunValue::Bytes(value.to_bytes().to_vec())
    }
}

impl From<&[u8]> for RunValue {
    fn from(value: &[u8]) -> Self {
        RunValue::Bytes(value.to_vec())
    }
}

impl From<Vec<u8>> for RunValue {
    fn from(value: Vec<u8>) -> Self {
        RunValue::Bytes(value)
    }
}

impl From<&Vec<u8>> for RunValue {
    fn from(value: &Vec<u8>) -> Self {
        RunValue::Bytes(value.clone())
    }
}

impl<const N: usize> From<[u8; N]> for RunValue {
    fn from(value: [u8; N]) -> Self {
        RunValue::Bytes(value.to_vec())
    }
}

impl<const N: usize> From<&[u8; N]> for RunValue {
    fn from(value: &[u8; N]) -> Self {
        RunValue::Bytes(value.to_vec())
    }
}

#[derive(Clone, Debug)]
struct AccountBinding {
    name: String,
    address: Pubkey,
    writable: Option<bool>,
}

/// One batch row: its accounts and its row inputs, by name.
#[derive(Clone, Debug, Default)]
pub struct Row {
    accounts: Vec<AccountBinding>,
    inputs: Vec<(String, RunValue)>,
}

impl Row {
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the row's account `name` to `address`.
    pub fn account(mut self, name: impl Into<String>, address: Pubkey) -> Self {
        self.accounts.push(AccountBinding {
            name: name.into(),
            address,
            writable: None,
        });
        self
    }

    /// Binds a `dynamic_writable` row account `name` to `address` with runtime writability
    /// `writable`.
    pub fn account_writable(
        mut self,
        name: impl Into<String>,
        address: Pubkey,
        writable: bool,
    ) -> Self {
        self.accounts.push(AccountBinding {
            name: name.into(),
            address,
            writable: Some(writable),
        });
        self
    }

    /// Sets the row's input `name`.
    pub fn input(mut self, name: impl Into<String>, value: impl Into<RunValue>) -> Self {
        self.inputs.push((name.into(), value.into()));
        self
    }
}

/// A run of a compiled `BVM2` template, built by name. Start one with [`CompiledTemplate::run`]
/// or [`CompiledTemplate::run_inline`].
#[derive(Clone, Debug)]
pub struct Run<'a> {
    compiled: &'a CompiledTemplate,
    template: Pubkey,
    program_id: Pubkey,
    inputs: Vec<(String, RunValue)>,
    accounts: Vec<AccountBinding>,
    rows: Vec<Row>,
    groups: Vec<(String, Vec<AccountMeta>)>,
    post_conditions: Vec<PostConditionSpec>,
}

impl CompiledTemplate {
    /// Starts a run of this template uploaded at `template`. Call `.instruction()` for `Run`,
    /// `.checked_instruction(required_cap_flags)` for `RunChecked`, or `.inline_instruction()`
    /// for `RunInline`.
    pub fn run(&self, template: Pubkey) -> Run<'_> {
        Run {
            compiled: self,
            template,
            program_id: crate::ID,
            inputs: Vec::new(),
            accounts: Vec::new(),
            rows: Vec::new(),
            groups: Vec::new(),
            post_conditions: Vec::new(),
        }
    }

    /// Starts an ephemeral `RunInline` builder (no on-chain template PDA required). Finish with
    /// [`Run::inline_instruction`].
    pub fn run_inline(&self) -> Run<'_> {
        self.run(Pubkey::default())
    }

    /// Starts a `RunAsGrant` (`IX_RUN_AS_GRANT = 12`) builder binding runtime accounts, inputs,
    /// authenticated `bound_params`, optional `rent_recipient` (for `AUTO_CLOSE_ON_EXHAUST`), and
    /// optional Lighthouse v2 post-conditions by name.
    pub fn run_as_grant(
        &self,
        template: Pubkey,
        grant: Pubkey,
        vault: Pubkey,
        caller: Pubkey,
    ) -> RunAsGrant<'_> {
        RunAsGrant {
            run: self.run(template),
            grant,
            vault,
            caller,
            public_delegate: false,
            caller_writable: false,
            vault_writable: None,
            rent_recipient: None,
            bound_params: Vec::new(),
        }
    }

    /// Starts a run only to encode its inputs with [`Run::encode_inputs`].
    pub fn run_inputs(&self) -> Run<'_> {
        self.run(Pubkey::default())
    }

    /// Explains a failed run's custom error code against this template without log filtering.
    /// For full attribution (including nested-run height checks via `logs`), use
    /// [`explain_run_error`].
    pub fn explain_error(&self, code: u32) -> Option<String> {
        explain_run_error(code, self, ExplainRunErrorOptions::<&str>::default()).map(|e| e.message)
    }
}

impl<'a> Run<'a> {
    /// Runs under the deployment at `program_id` instead of [`crate::ID`].
    pub fn program(mut self, program_id: Pubkey) -> Self {
        self.program_id = program_id;
        self
    }

    /// Sets input `name`.
    pub fn input(mut self, name: impl Into<String>, value: impl Into<RunValue>) -> Self {
        self.inputs.push((name.into(), value.into()));
        self
    }

    /// Binds fixed account `name` to `address`.
    pub fn account(mut self, name: impl Into<String>, address: Pubkey) -> Self {
        self.accounts.push(AccountBinding {
            name: name.into(),
            address,
            writable: None,
        });
        self
    }

    /// Binds a `dynamic_writable` fixed account `name` to `address` with runtime writability
    /// `writable`.
    pub fn account_writable(
        mut self,
        name: impl Into<String>,
        address: Pubkey,
        writable: bool,
    ) -> Self {
        self.accounts.push(AccountBinding {
            name: name.into(),
            address,
            writable: Some(writable),
        });
        self
    }

    /// Adds a batch row.
    pub fn row(mut self, row: Row) -> Self {
        self.rows.push(row);
        self
    }

    /// Adds batch rows, in order.
    pub fn rows(mut self, rows: impl IntoIterator<Item = Row>) -> Self {
        self.rows.extend(rows);
        self
    }

    /// Sets the members of account group `name`. A member keeps the writable flag its meta gives
    /// it, and is never a signer.
    pub fn group(
        mut self,
        name: impl Into<String>,
        members: impl IntoIterator<Item = AccountMeta>,
    ) -> Self {
        self.groups
            .push((name.into(), members.into_iter().collect()));
        self
    }

    /// Appends a single caller-attached Lighthouse v2 post-condition.
    pub fn post_condition(mut self, condition: PostConditionSpec) -> Self {
        self.post_conditions.push(condition);
        self
    }

    /// Appends caller-attached Lighthouse v2 post-conditions in order.
    pub fn post_conditions(
        mut self,
        conditions: impl IntoIterator<Item = PostConditionSpec>,
    ) -> Self {
        self.post_conditions.extend(conditions);
        self
    }

    /// Appends all post-conditions from a [`PostConditionBuilder`].
    pub fn trailer(mut self, builder: PostConditionBuilder) -> Self {
        self.post_conditions.extend(builder.as_slice().iter().cloned());
        self
    }

    /// The run's input bytes, without the instruction tag or trailer: group lengths, then fixed
    /// inputs in declaration order, then each row's inputs.
    pub fn encode_inputs(&self) -> Result<Vec<u8>, RunError> {
        let compiled = self.compiled;
        let mut bytes = Vec::new();
        for (name, _) in &self.groups {
            if !compiled.account_group_order.contains(name) {
                return Err(RunError::new(format!("Unknown account group: {name}")));
            }
        }
        for name in &compiled.account_group_order {
            let length = self
                .groups
                .iter()
                .find(|(group, _)| group == name)
                .map_or(0, |(_, members)| members.len());
            let length = u8::try_from(length).map_err(|_| {
                RunError::new(format!("Account group {name} has more than 255 members"))
            })?;
            bytes.push(length);
        }
        encode_values(
            &mut bytes,
            &compiled.input_order,
            &compiled.input_types,
            &self.inputs,
            "input",
        )?;
        if compiled.row_input_order.is_empty() {
            if self.rows.iter().any(|row| !row.inputs.is_empty()) {
                return Err(RunError::new("Template has no row inputs"));
            }
        } else {
            for (index, row) in self.rows.iter().enumerate() {
                encode_values(
                    &mut bytes,
                    &compiled.row_input_order,
                    &compiled.row_input_types,
                    &row.inputs,
                    &format!("row input in row {index}"),
                )?;
            }
        }
        if bytes.len() > MAX_INPUT_BYTES {
            return Err(RunError::new(format!(
                "Encoded run inputs exceed {MAX_INPUT_BYTES} bytes"
            )));
        }
        Ok(bytes)
    }

    fn collect_runtime_accounts(
        &self,
        max_runtime_accounts: usize,
        default_vault: Option<Pubkey>,
    ) -> Result<Vec<AccountMeta>, RunError> {
        let compiled = self.compiled;
        let definition = &compiled.template;
        let mut metas = Vec::new();

        for binding in &self.accounts {
            if !compiled.fixed_account_order.contains(&binding.name) {
                return Err(RunError::new(format!(
                    "Unknown account binding: {}",
                    binding.name
                )));
            }
        }
        for (name, declared) in &definition.accounts {
            let binding = match find_binding(&self.accounts, name) {
                Some(binding) => {
                    if declared.vault_signer {
                        if let Some(expected_vault) = default_vault {
                            if binding.address != expected_vault {
                                return Err(RunError::new(format!(
                                    "Vault signer account {name} does not match RunAsGrant vault address"
                                )));
                            }
                        }
                    }
                    binding.clone()
                }
                None if declared.vault_signer && default_vault.is_some() => AccountBinding {
                    name: name.clone(),
                    address: default_vault.unwrap(),
                    writable: None,
                },
                None => {
                    return Err(RunError::new(format!("Missing account binding: {name}")));
                }
            };
            metas.push(binding_to_meta(&binding, declared, name)?);
        }

        let (max_rows, min_rows, row_accounts) = match &definition.batch {
            Some(batch) => (
                batch.max_iterations as usize,
                batch.min_iterations as usize,
                &batch.row[..],
            ),
            None => (0, 0, &[][..]),
        };
        if definition.batch.is_none() && !self.rows.is_empty() {
            return Err(RunError::new("Template has no batch range"));
        }
        if self.rows.len() > max_rows {
            return Err(RunError::new(
                "Batch row count exceeds the template maximum",
            ));
        }
        if self.rows.len() < min_rows {
            return Err(RunError::new(
                "Batch row count is below the template minimum",
            ));
        }
        for (index, row) in self.rows.iter().enumerate() {
            for (name, declared) in row_accounts {
                let binding = find_binding(&row.accounts, name).ok_or_else(|| {
                    RunError::new(format!("Missing batch account {name} in row {index}"))
                })?;
                metas.push(binding_to_meta(binding, declared, name)?);
            }
            if let Some(binding) = row
                .accounts
                .iter()
                .find(|b| !compiled.batch_account_order.contains(&b.name))
            {
                return Err(RunError::new(format!(
                    "Unknown batch account {} in row {index}",
                    binding.name
                )));
            }
        }

        for name in &compiled.account_group_order {
            if let Some((_, members)) = self.groups.iter().find(|(group, _)| group == name) {
                for member in members {
                    if member.is_signer {
                        return Err(RunError::new(format!(
                            "A member of {name} is a signer; group members never are"
                        )));
                    }
                    metas.push(member.clone());
                }
            }
        }
        if metas.len() > max_runtime_accounts {
            return Err(RunError::new(format!(
                "Run uses more than {max_runtime_accounts} runtime account slots"
            )));
        }
        Ok(metas)
    }

    fn encode_trailer(&self, runtime_account_count: usize) -> Result<Option<Vec<u8>>, RunError> {
        if self.post_conditions.is_empty() {
            return Ok(None);
        }
        let trailer = encode_post_condition_specs(
            &self.post_conditions,
            &self.compiled.fixed_account_order,
            Some(runtime_account_count),
        )?;
        Ok(Some(trailer))
    }

    /// Builds a `Run` (`IX_RUN = 6`) instruction (with trailer if post-conditions were attached).
    pub fn instruction(&self) -> Result<Instruction, RunError> {
        let metas = self.collect_runtime_accounts(MAX_RUNTIME_ACCOUNTS - 1, None)?;
        let inputs = self.encode_inputs()?;
        match self.encode_trailer(metas.len())? {
            Some(trailer) => Ok(crate::run_instruction_with_trailer_for_program(
                self.template,
                metas,
                &inputs,
                &trailer,
                &self.program_id,
            )),
            None => Ok(crate::run_instruction_for_program(
                self.template,
                metas,
                &inputs,
                &self.program_id,
            )),
        }
    }

    /// Builds a `RunChecked` (`IX_RUN_CHECKED = 7`) instruction pinning `compiled.hash` and
    /// `required_cap_flags` (with trailer if post-conditions were attached).
    pub fn checked_instruction(&self, required_cap_flags: u32) -> Result<Instruction, RunError> {
        self.checked_instruction_with_hash(self.compiled.hash, required_cap_flags)
    }

    /// Builds a `RunChecked` instruction with an explicit `expected_payload_hash` and
    /// `required_cap_flags`.
    pub fn checked_instruction_with_hash(
        &self,
        expected_payload_hash: [u8; 32],
        required_cap_flags: u32,
    ) -> Result<Instruction, RunError> {
        let metas = self.collect_runtime_accounts(MAX_RUNTIME_ACCOUNTS - 1, None)?;
        let inputs = self.encode_inputs()?;
        match self.encode_trailer(metas.len())? {
            Some(trailer) => Ok(crate::run_checked_instruction_with_trailer_for_program(
                self.template,
                metas,
                expected_payload_hash,
                required_cap_flags,
                &inputs,
                &trailer,
                &self.program_id,
            )),
            None => Ok(crate::run_checked_instruction_for_program(
                self.template,
                metas,
                expected_payload_hash,
                required_cap_flags,
                &inputs,
                &self.program_id,
            )),
        }
    }

    /// Builds a `RunInline` (`IX_RUN_INLINE = 8`) instruction embedding `compiled.bytes` directly
    /// with 0 template account slots (up to 64 runtime accounts).
    pub fn inline_instruction(&self) -> Result<Instruction, RunError> {
        let payload = &self.compiled.bytes;
        if payload.is_empty() || payload.len() > MAX_INLINE_PAYLOAD_LEN {
            return Err(RunError::new(format!(
                "Inline program is {} bytes; must be 1 to {MAX_INLINE_PAYLOAD_LEN}",
                payload.len()
            )));
        }
        let metas = self.collect_runtime_accounts(MAX_RUNTIME_ACCOUNTS, None)?;
        let inputs = self.encode_inputs()?;
        match self.encode_trailer(metas.len())? {
            Some(trailer) => Ok(crate::run_inline_instruction_with_trailer_for_program(
                metas,
                payload,
                &inputs,
                &trailer,
                &self.program_id,
            )),
            None => Ok(crate::run_inline_instruction_for_program(
                metas,
                payload,
                &inputs,
                &self.program_id,
            )),
        }
    }
}

/// Fluent `RunAsGrant` (`IX_RUN_AS_GRANT = 12`) builder started from
/// [`CompiledTemplate::run_as_grant`].
#[derive(Clone, Debug)]
pub struct RunAsGrant<'a> {
    run: Run<'a>,
    grant: Pubkey,
    vault: Pubkey,
    caller: Pubkey,
    public_delegate: bool,
    caller_writable: bool,
    vault_writable: Option<bool>,
    rent_recipient: Option<Pubkey>,
    bound_params: Vec<u8>,
}

impl<'a> RunAsGrant<'a> {
    /// Runs under the deployment at `program_id` instead of [`crate::ID`].
    pub fn program(mut self, program_id: Pubkey) -> Self {
        self.run = self.run.program(program_id);
        self
    }

    /// Marks the grant as `GRANT_FLAG_PUBLIC_DELEGATE` so prefix slot 3 (`caller`) need not sign.
    pub fn public_delegate(mut self, public: bool) -> Self {
        self.public_delegate = public;
        self
    }

    /// Sets explicit writability on prefix slot 3 (`caller`).
    pub fn caller_writable(mut self, writable: bool) -> Self {
        self.caller_writable = writable;
        self
    }

    /// Overrides prefix slot 2 (`vault`) writability; otherwise auto-inferred from runtime accounts.
    pub fn vault_writable(mut self, writable: bool) -> Self {
        self.vault_writable = Some(writable);
        self
    }

    /// Supplies prefix slot 4 (`rent_recipient`, writable) required by `GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST`.
    pub fn rent_recipient(mut self, recipient: Pubkey) -> Self {
        self.rent_recipient = Some(recipient);
        self
    }

    /// Supplies the authenticated `bound_params` bytes matching `grant.bound_params_hash`.
    pub fn bound_params(mut self, bound_params: impl AsRef<[u8]>) -> Self {
        self.bound_params = bound_params.as_ref().to_vec();
        self
    }

    /// Sets input `name`.
    pub fn input(mut self, name: impl Into<String>, value: impl Into<RunValue>) -> Self {
        self.run = self.run.input(name, value);
        self
    }

    /// Binds fixed account `name` to `address`.
    pub fn account(mut self, name: impl Into<String>, address: Pubkey) -> Self {
        self.run = self.run.account(name, address);
        self
    }

    /// Binds a `dynamic_writable` fixed account `name` to `address` with runtime writability
    /// `writable`.
    pub fn account_writable(
        mut self,
        name: impl Into<String>,
        address: Pubkey,
        writable: bool,
    ) -> Self {
        self.run = self.run.account_writable(name, address, writable);
        self
    }

    /// Adds a batch row.
    pub fn row(mut self, row: Row) -> Self {
        self.run = self.run.row(row);
        self
    }

    /// Adds batch rows, in order.
    pub fn rows(mut self, rows: impl IntoIterator<Item = Row>) -> Self {
        self.run = self.run.rows(rows);
        self
    }

    /// Sets the members of account group `name`.
    pub fn group(
        mut self,
        name: impl Into<String>,
        members: impl IntoIterator<Item = AccountMeta>,
    ) -> Self {
        self.run = self.run.group(name, members);
        self
    }

    /// Appends a single caller-attached Lighthouse v2 post-condition.
    pub fn post_condition(mut self, condition: PostConditionSpec) -> Self {
        self.run = self.run.post_condition(condition);
        self
    }

    /// Appends caller-attached Lighthouse v2 post-conditions in order.
    pub fn post_conditions(
        mut self,
        conditions: impl IntoIterator<Item = PostConditionSpec>,
    ) -> Self {
        self.run = self.run.post_conditions(conditions);
        self
    }

    /// Appends all post-conditions from a [`PostConditionBuilder`].
    pub fn trailer(mut self, builder: PostConditionBuilder) -> Self {
        self.run = self.run.trailer(builder);
        self
    }

    /// Encodes only the run's input bytes.
    pub fn encode_inputs(&self) -> Result<Vec<u8>, RunError> {
        self.run.encode_inputs()
    }

    /// Builds the `RunAsGrant` (`IX_RUN_AS_GRANT = 12`) instruction.
    pub fn instruction(&self) -> Result<Instruction, RunError> {
        let prefix_count = if self.rent_recipient.is_some() { 5 } else { 4 };
        let metas = self
            .run
            .collect_runtime_accounts(MAX_RUNTIME_ACCOUNTS - prefix_count, Some(self.vault))?;
        let input_bytes = self.run.encode_inputs()?;
        let trailer_bytes = self.run.encode_trailer(metas.len())?;
        let params = RunAsGrantParams {
            template: self.run.template,
            grant_pda: self.grant,
            vault_pda: self.vault,
            caller: self.caller,
            public_delegate: self.public_delegate,
            caller_writable: self.caller_writable,
            vault_writable: self.vault_writable,
            rent_recipient: self.rent_recipient,
            runtime_accounts: metas,
            bound_params: self.bound_params.clone(),
            input_bytes,
            trailer_bytes,
        };
        Ok(run_as_grant_for_program(&params, &self.run.program_id)?)
    }
}

fn find_binding<'a>(bindings: &'a [AccountBinding], name: &str) -> Option<&'a AccountBinding> {
    bindings.iter().find(|b| b.name == name)
}

fn binding_to_meta(
    binding: &AccountBinding,
    declared: &Account,
    name: &str,
) -> Result<AccountMeta, RunError> {
    if let Some(pinned) = declared.address {
        if binding.address.to_bytes() != pinned {
            return Err(RunError::new(format!(
                "Account {name} does not match its fixed address"
            )));
        }
    }
    let is_writable = if declared.dynamic_writable {
        binding.writable.unwrap_or(false)
    } else {
        declared.writable
    };
    Ok(AccountMeta {
        pubkey: binding.address,
        is_signer: declared.signer,
        is_writable,
    })
}

fn encode_values(
    bytes: &mut Vec<u8>,
    order: &[String],
    types: &[Type],
    values: &[(String, RunValue)],
    what: &str,
) -> Result<(), RunError> {
    if let Some((name, _)) = values.iter().find(|(name, _)| !order.contains(name)) {
        return Err(RunError::new(format!("Unknown {what}: {name}")));
    }
    for (name, ty) in order.iter().zip(types) {
        let value = values
            .iter()
            .find(|(other, _)| other == name)
            .map(|(_, value)| value)
            .ok_or_else(|| RunError::new(format!("Missing {what}: {name}")))?;
        encode(bytes, *ty, value, name)?;
    }
    Ok(())
}

fn integer_to_i128(integer: Integer) -> Option<i128> {
    if integer.negative {
        if integer.magnitude == (i128::MAX as u128) + 1 {
            Some(i128::MIN)
        } else {
            i128::try_from(integer.magnitude).ok().map(|v| -v)
        }
    } else {
        i128::try_from(integer.magnitude).ok()
    }
}

fn encode(bytes: &mut Vec<u8>, ty: Type, value: &RunValue, name: &str) -> Result<(), RunError> {
    let mismatch = || RunError::new(format!("Expected {} input for {name}", ty.name()));
    let out_of_range = || RunError::new(format!("Input {name} is outside {} range", ty.name()));
    match (ty, value) {
        (Type::Bool, RunValue::Bool(value)) => bytes.push(u8::from(*value)),
        (Type::Pubkey, RunValue::Bytes(value)) if value.len() == 32 => {
            bytes.extend_from_slice(value)
        }
        (Type::Bytes(max), RunValue::Bytes(value)) => {
            if value.len() > usize::from(max) {
                return Err(RunError::new(format!(
                    "Expected at most {max} input bytes for {name}"
                )));
            }
            bytes.extend_from_slice(&(value.len() as u16).to_le_bytes());
            bytes.extend_from_slice(value);
        }
        (
            Type::U8 | Type::U16 | Type::U32 | Type::I32 | Type::U64 | Type::I64 | Type::U128,
            RunValue::Integer(integer),
        ) => match ty {
            Type::U8 if !integer.negative => {
                bytes.push(u8::try_from(integer.magnitude).map_err(|_| out_of_range())?)
            }
            Type::U16 if !integer.negative => bytes.extend_from_slice(
                &u16::try_from(integer.magnitude)
                    .map_err(|_| out_of_range())?
                    .to_le_bytes(),
            ),
            Type::U32 if !integer.negative => bytes.extend_from_slice(
                &u32::try_from(integer.magnitude)
                    .map_err(|_| out_of_range())?
                    .to_le_bytes(),
            ),
            Type::I32 => {
                let v = integer_to_i128(*integer).ok_or_else(out_of_range)?;
                let v = i32::try_from(v).map_err(|_| out_of_range())?;
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            Type::U64 if !integer.negative => bytes.extend_from_slice(
                &u64::try_from(integer.magnitude)
                    .map_err(|_| out_of_range())?
                    .to_le_bytes(),
            ),
            Type::I64 => {
                let v = integer_to_i128(*integer).ok_or_else(out_of_range)?;
                let v = i64::try_from(v).map_err(|_| out_of_range())?;
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            Type::U128 if !integer.negative => {
                bytes.extend_from_slice(&integer.magnitude.to_le_bytes())
            }
            _ => return Err(out_of_range()),
        },
        _ => return Err(mismatch()),
    }
    Ok(())
}

// ------------------------------------------------------------------------------- error explainer

/// Runtime account attribution for `AccountConstraintFailed` errors.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountErrorInfo {
    pub index: usize,
    pub name: String,
    pub row: Option<usize>,
}

/// Structured explanation of a failed Ballista `BVM2` run custom error code, mirroring
/// `clients/js/src/errors.ts:RunErrorExplanation`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunErrorExplanation {
    pub error: DecodedError,
    /// The authoring step that emitted the failing instruction, when `context` is a word PC.
    pub step: Option<SourceMapEntry>,
    /// The runtime account that failed validation, when `context` is an account index.
    pub account: Option<AccountErrorInfo>,
    /// The fixed or row input name that failed to decode.
    pub input: Option<String>,
    /// Batch row index when a row input failed to decode.
    pub row: Option<usize>,
    /// Post-condition index (`0..16`), when a caller-attached post-condition failed or was invalid.
    pub post_condition: Option<usize>,
    /// Human-readable missing capabilities when `error.name == "VaultPolicyNotEligible"` (`6138`).
    pub missing_capabilities: Option<Vec<String>>,
    /// Set when the failure originated in a deeper nested Ballista invocation (`height >
    /// expected_height`), preventing misattribution to the outer template's source map.
    pub nested_height: Option<usize>,
    pub message: String,
}

/// Options controlling log attribution in [`explain_run_error`].
#[derive(Clone, Debug)]
pub struct ExplainRunErrorOptions<'a, S: AsRef<str> = String> {
    /// Transaction logs. When present, `code` is explained only if `program_id` is the failing
    /// program, and deeper nested calls (`height > expected_height`) are flagged instead of
    /// misattributed.
    pub logs: Option<&'a [S]>,
    /// Expected Ballista deployment program ID (defaults to [`crate::ID`]).
    pub program_id: Pubkey,
    /// Expected invocation stack height for this template (default `1`).
    pub expected_height: usize,
}

impl<'a, S: AsRef<str>> Default for ExplainRunErrorOptions<'a, S> {
    fn default() -> Self {
        Self {
            logs: None,
            program_id: crate::ID,
            expected_height: 1,
        }
    }
}

fn is_non_pc_runtime_error(name: &str) -> bool {
    matches!(
        name,
        "InvalidInstructionData"
            | "InvalidTemplateAccount"
            | "TemplateNotUploading"
            | "TemplateNotFinalized"
            | "TemplateImmutable"
            | "InvalidCreator"
            | "InvalidChunkOffset"
            | "HashMismatch"
            | "CapabilityMismatch"
            | "AccountNotWritable"
            | "InvalidGrantAccount"
            | "InvalidGrantOwner"
            | "InvalidGrantDelegate"
            | "GrantRevoked"
            | "GrantExpired"
            | "GrantNotReady"
            | "GrantExhausted"
            | "GrantNotExpired"
            | "InvalidRentRecipient"
            | "BoundParamsHashMismatch"
            | "TemplateNotVaultEligible"
            | "InvalidVaultAccount"
            | "SelfReentryForbidden"
            | "GrantTemplateMismatch"
            | "InvalidFeeConfig"
            | "FeeConfigAlreadyInitialized"
            | "InvalidFeeAuthority"
            | "FeeConfigFrozen"
            | "FeeExceedsCap"
            | "InvalidFeeTreasury"
    )
}

/// Maps a failed run's custom error code back to `compiled`: the authoring step for VM word-PC
/// failures, the account for `AccountConstraintFailed`, the fixed or row input for
/// `InvalidRunInputs`, the CPI account total for `CpiAccountLimitExceeded`, the post-condition
/// index for trailer failures (`InvalidPostCondition` / `PostConditionFailed`), or the decoded
/// missing capabilities for `VaultPolicyNotEligible` (`6138`).
///
/// Mirrors `clients/js/src/errors.ts:explainRunError`, including nested-run height filtering.
pub fn explain_run_error<S: AsRef<str>>(
    code: u32,
    compiled: &CompiledTemplate,
    options: ExplainRunErrorOptions<'_, S>,
) -> Option<RunErrorExplanation> {
    let mut failed = None;
    if let Some(logs) = options.logs {
        let inv = failed_invocation(logs)?;
        if inv.program != options.program_id {
            return None;
        }
        failed = Some(inv);
    }

    let error = crate::decode_ballista_error(code)?;
    let context = usize::from(error.context);

    if let Some(inv) = failed {
        if inv.height > options.expected_height {
            return Some(RunErrorExplanation {
                error,
                step: None,
                account: None,
                input: None,
                row: None,
                post_condition: None,
                missing_capabilities: None,
                nested_height: Some(inv.height),
                message: format!(
                    "{} in nested Ballista invocation at height {} (context {})",
                    error.name, inv.height, error.context
                ),
            });
        }
    }

    if error.source == ErrorSource::Verifier {
        if error.name == "VaultPolicyNotEligible" {
            let missing = decode_missing_vault_capabilities(error.context);
            let message = if missing.is_empty() {
                format!("{} (verifier context 0)", error.name)
            } else {
                format!(
                    "{}: missing {} (mask 0x{:04x})",
                    error.name,
                    missing.join(", "),
                    error.context
                )
            };
            return Some(RunErrorExplanation {
                error,
                step: None,
                account: None,
                input: None,
                row: None,
                post_condition: None,
                missing_capabilities: Some(missing),
                nested_height: None,
                message,
            });
        }
        return Some(RunErrorExplanation {
            error,
            step: None,
            account: None,
            input: None,
            row: None,
            post_condition: None,
            missing_capabilities: None,
            nested_height: None,
            message: format!("{} (verifier context {})", error.name, error.context),
        });
    }

    match error.name {
        "InvalidRunInputs" => {
            if error.context == 0xffff {
                return Some(RunErrorExplanation {
                    error,
                    step: None,
                    account: None,
                    input: None,
                    row: None,
                    post_condition: None,
                    missing_capabilities: None,
                    nested_height: None,
                    message: format!(
                        "{}: malformed group prefix, trailing input bytes, or input overflow",
                        error.name
                    ),
                });
            }
            if let Some(input) = compiled.input_order.get(context) {
                return Some(RunErrorExplanation {
                    error,
                    step: None,
                    account: None,
                    input: Some(input.clone()),
                    row: None,
                    post_condition: None,
                    missing_capabilities: None,
                    nested_height: None,
                    message: format!("{}: input {input} could not be decoded", error.name),
                });
            }
            let row_count = compiled.row_input_order.len();
            if row_count > 0 {
                let offset = context - compiled.input_order.len();
                let row = offset / row_count;
                let input = compiled.row_input_order[offset % row_count].clone();
                return Some(RunErrorExplanation {
                    error,
                    step: None,
                    account: None,
                    input: Some(input.clone()),
                    row: Some(row),
                    post_condition: None,
                    missing_capabilities: None,
                    nested_height: None,
                    message: format!(
                        "{}: row input {input} in row {row} could not be decoded",
                        error.name
                    ),
                });
            }
            Some(RunErrorExplanation {
                error,
                step: None,
                account: None,
                input: None,
                row: None,
                post_condition: None,
                missing_capabilities: None,
                nested_height: None,
                message: format!("{}: unexpected trailing input bytes", error.name),
            })
        }
        "InvalidAccountRange" => Some(RunErrorExplanation {
            error,
            step: None,
            account: None,
            input: None,
            row: None,
            post_condition: None,
            missing_capabilities: None,
            nested_height: None,
            message: format!(
                "{}: {} runtime accounts or iterations were supplied",
                error.name, error.context
            ),
        }),
        "AccountConstraintFailed" => {
            let account = runtime_account_info(compiled, context);
            let where_str = match account.row {
                None => account.name.clone(),
                Some(row) => format!("{} in row {row}", account.name),
            };
            Some(RunErrorExplanation {
                error,
                step: None,
                account: Some(account),
                input: None,
                row: None,
                post_condition: None,
                missing_capabilities: None,
                nested_height: None,
                message: format!(
                    "{}: account {where_str} does not satisfy its constraint",
                    error.name
                ),
            })
        }
        "CpiAccountLimitExceeded" => Some(RunErrorExplanation {
            error,
            step: None,
            account: None,
            input: None,
            row: None,
            post_condition: None,
            missing_capabilities: None,
            nested_height: None,
            message: format!(
                "{}: CPI attempted to pass {} accounts (maximum is 64)",
                error.name, error.context
            ),
        }),
        "InvalidPostCondition" => {
            if error.context == 0xffff {
                Some(RunErrorExplanation {
                    error,
                    step: None,
                    account: None,
                    input: None,
                    row: None,
                    post_condition: None,
                    missing_capabilities: None,
                    nested_height: None,
                    message: format!("{}: malformed post-condition trailer", error.name),
                })
            } else {
                Some(RunErrorExplanation {
                    error,
                    step: None,
                    account: None,
                    input: None,
                    row: None,
                    post_condition: Some(context),
                    missing_capabilities: None,
                    nested_height: None,
                    message: format!("{}: post-condition #{context} is invalid", error.name),
                })
            }
        }
        "PostConditionFailed" => Some(RunErrorExplanation {
            error,
            step: None,
            account: None,
            input: None,
            row: None,
            post_condition: Some(context),
            missing_capabilities: None,
            nested_height: None,
            message: format!("{}: post-condition #{context} failed", error.name),
        }),
        "GrantRequired" => {
            if error.context == 0 {
                return Some(RunErrorExplanation {
                    error,
                    step: None,
                    account: None,
                    input: None,
                    row: None,
                    post_condition: None,
                    missing_capabilities: None,
                    nested_height: None,
                    message: format!(
                        "{}: vault or grant template requires RunAsGrant",
                        error.name
                    ),
                });
            }
            let step = compiled.source(context).cloned();
            let message = match &step {
                Some(s) => match &s.label {
                    Some(label) => format!("{} at {} ({label})", error.name, s.path),
                    None => format!("{} at {}", error.name, s.path),
                },
                None => format!("{} at instruction {}", error.name, error.context),
            };
            Some(RunErrorExplanation {
                error,
                step,
                account: None,
                input: None,
                row: None,
                post_condition: None,
                missing_capabilities: None,
                nested_height: None,
                message,
            })
        }
        _ => {
            if is_non_pc_runtime_error(error.name) {
                return Some(RunErrorExplanation {
                    error,
                    step: None,
                    account: None,
                    input: None,
                    row: None,
                    post_condition: None,
                    missing_capabilities: None,
                    nested_height: None,
                    message: error.name.to_string(),
                });
            }
            let step = compiled.source(context).cloned();
            let message = match &step {
                Some(s) => match &s.label {
                    Some(label) => format!("{} at {} ({label})", error.name, s.path),
                    None => format!("{} at {}", error.name, s.path),
                },
                None => format!("{} at instruction {}", error.name, error.context),
            };
            Some(RunErrorExplanation {
                error,
                step,
                account: None,
                input: None,
                row: None,
                post_condition: None,
                missing_capabilities: None,
                nested_height: None,
                message,
            })
        }
    }
}

fn runtime_account_info(compiled: &CompiledTemplate, index: usize) -> AccountErrorInfo {
    let fixed = &compiled.fixed_account_order;
    if index < fixed.len() {
        return AccountErrorInfo {
            index,
            name: fixed[index].clone(),
            row: None,
        };
    }
    let stride = compiled.batch_account_order.len();
    if stride == 0 {
        return AccountErrorInfo {
            index,
            name: format!("account[{index}]"),
            row: None,
        };
    }
    let offset = index - fixed.len();
    AccountErrorInfo {
        index,
        name: compiled.batch_account_order[offset % stride].clone(),
        row: Some(offset / stride),
    }
}
