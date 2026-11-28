//! The `step`, `data` and `account` modules: the TypeScript SDK's `step.*`, `data.*` and
//! `account.*` for `BVM2`.

/// Steps: the TypeScript SDK's `step.*`. Every step takes a label with `.label(...)`.
pub mod step {
    use super::super::model::*;
    use super::super::modules::{InlineModuleOptions, TemplateModule};

    /// Fails the run unless `condition`, a `bool`, holds. `require(a.and(b))` checks `a` and `b`
    /// as two requirements, which costs no `and` instruction.
    pub fn require(condition: impl Into<Expr>) -> Step {
        Step(StepNode::Require {
            condition: condition.into(),
            label: None,
        })
    }

    /// Binds `name` to `value`, computed once, here.
    pub fn let_(name: impl Into<String>, value: impl Into<Expr>) -> Step {
        Step(StepNode::Let {
            name: name.into(),
            value: value.into(),
            label: None,
        })
    }

    /// Binds `name` to `value` before a later step changes it: the same as [`let_`].
    pub fn snapshot(name: impl Into<String>, value: impl Into<Expr>) -> Step {
        let_(name, value)
    }

    /// Reassigns a carried variable inside a loop or an outer variable inside an `if` / `else`
    /// branch.
    pub fn assign(name: impl Into<String>, value: impl Into<Expr>) -> Step {
        Step(StepNode::Assign {
            name: name.into(),
            value: value.into(),
            label: None,
        })
    }

    /// Structured conditional branch (`OP_IF` / `OP_ENDIF`) with no `else` arm. Max nesting depth 4.
    pub fn if_<S: Into<Step>>(
        condition: impl Into<Expr>,
        then_steps: impl IntoIterator<Item = S>,
    ) -> Step {
        Step(StepNode::If {
            condition: condition.into(),
            then_steps: then_steps.into_iter().map(Into::into).collect(),
            else_steps: None,
            label: None,
        })
    }

    /// Structured conditional branch (`OP_IF` / `OP_ELSE` / `OP_ENDIF`). Max nesting depth 4.
    pub fn if_else<S1: Into<Step>, S2: Into<Step>>(
        condition: impl Into<Expr>,
        then_steps: impl IntoIterator<Item = S1>,
        else_steps: impl IntoIterator<Item = S2>,
    ) -> Step {
        let else_vec: Vec<Step> = else_steps.into_iter().map(Into::into).collect();
        Step(StepNode::If {
            condition: condition.into(),
            then_steps: then_steps.into_iter().map(Into::into).collect(),
            else_steps: (!else_vec.is_empty()).then_some(else_vec),
            label: None,
        })
    }

    /// Fluent builder for an `if` / `else` branch.
    pub fn if_branch(condition: impl Into<Expr>) -> IfBranch {
        IfBranch {
            condition: condition.into(),
            then_steps: Vec::new(),
            else_steps: None,
            label: None,
        }
    }

    /// Early loop exit (`OP_BREAK_IF`): exits the enclosing `for_each` or `repeat` loop when
    /// `condition` (`bool`) is true.
    pub fn break_if(condition: impl Into<Expr>) -> Step {
        Step(StepNode::BreakIf {
            condition: condition.into(),
            label: None,
        })
    }

    /// Re-verifies `account`'s declared owner(s), minimum data length, and discriminator pin
    /// (`OP_REVALIDATE_ACCOUNT`), e.g., after a CPI creates or mutates an account.
    pub fn revalidate_account(account: impl Into<AccountRef>) -> Step {
        Step(StepNode::RevalidateAccount {
            account: account.into(),
            label: None,
        })
    }

    /// Captures the last invoked program's Solana return data into `bytes` variable `name`
    /// (`OP_CAPTURE_RETURN_DATA`). Requires a prior unconditional `invoke`.
    pub fn capture_return_data(name: impl Into<String>) -> Step {
        Step(StepNode::CaptureReturnData {
            name: name.into(),
            expected_program: None,
            label: None,
        })
    }

    /// Captures return data into `bytes` variable `name`, requiring that it was produced by the
    /// executable account `expected_program` (`OP_CAPTURE_RETURN_DATA`).
    pub fn capture_return_data_from(
        name: impl Into<String>,
        expected_program: impl Into<AccountRef>,
    ) -> Step {
        Step(StepNode::CaptureReturnData {
            name: name.into(),
            expected_program: Some(expected_program.into()),
            label: None,
        })
    }

    /// Guards forwarded account group `group` against draining `signer`'s SOL or SPL Token /
    /// Token-2022 accounts (`OP_GUARD_SIGNER_GROUP`). Chain `.allow(...)`, `.allowed(...)`,
    /// `.require_sorted_unique()`, `.allow_signer_writable()`, `.label(...)`.
    pub fn guard_signer_group(
        group: impl Into<String>,
        signer: impl Into<AccountRef>,
    ) -> GuardSignerGroup {
        GuardSignerGroup {
            group: group.into(),
            signer: signer.into(),
            allowed: Vec::new(),
            require_sorted_unique: false,
            allow_signer_writable: false,
            label: None,
        }
    }

    /// Invokes the program in account `program` (`OP_INVOKE`).
    pub fn invoke(program: impl Into<AccountRef>) -> Invoke {
        Invoke {
            program: program.into(),
            vault_signed: false,
            accounts: Vec::new(),
            data: Vec::new(),
            when: None,
            account_group: None,
            program_address: None,
            label: None,
        }
    }

    /// Invokes the program in account `program` signed by the active `RunAsGrant` `PolicyVault`
    /// PDA (`OP_INVOKE_VAULT_SIGNED`). Requires at least one CPI account passed via
    /// `.vault_signer(...)`, `.writable_vault_signer(...)`, or `.dynamic_writable_vault_signer(...)`.
    pub fn invoke_vault_signed(program: impl Into<AccountRef>) -> Invoke {
        Invoke {
            program: program.into(),
            vault_signed: true,
            accounts: Vec::new(),
            data: Vec::new(),
            when: None,
            account_group: None,
            program_address: None,
            label: None,
        }
    }

    /// Writes a scalar or pubkey expression to `grant.state` at byte `offset` (`0..128`)
    /// (`OP_WRITE_GRANT_STATE`, `RunAsGrant` only).
    pub fn write_grant_state(offset: u16, ty: ReadType, value: impl Into<Expr>) -> Step {
        Step(StepNode::WriteGrantState {
            offset: i64::from(offset),
            ty,
            value: value.into(),
            label: None,
        })
    }

    /// Logs the parts as a template-attributed 2-slice `OP_EMIT` (`[origin, payload]`). The first
    /// part must be a literal tag of at least 4 bytes that does not start with `BEV`.
    pub fn emit(parts: impl IntoIterator<Item = DataPart>) -> Step {
        Step(StepNode::Emit {
            parts: parts.into_iter().collect(),
            label: None,
        })
    }

    /// Sets the parts as the run's return data: once per execution path, outside every loop, after
    /// the last invocation.
    pub fn set_return_data(parts: impl IntoIterator<Item = DataPart>) -> Step {
        Step(StepNode::SetReturnData {
            parts: parts.into_iter().collect(),
            label: None,
        })
    }

    /// Runs the body once per batch row. Add the body with `.step(...)` and carried variables
    /// with `.carry(...)`.
    pub fn for_each() -> Loop {
        Loop {
            repeat: None,
            steps: Vec::new(),
            carry: None,
            label: None,
        }
    }

    /// Runs the body `count` times, a `u64` read once before the first pass. A run whose count is
    /// above `max` (1 to 255) fails.
    pub fn repeat(count: impl Into<Expr>, max: u8) -> Loop {
        Loop {
            repeat: Some((count.into(), max.into())),
            steps: Vec::new(),
            carry: None,
            label: None,
        }
    }

    /// Compile-time inlining of a reusable [`TemplateModule`] (expanded before bytecode emission,
    /// consuming 0 extra SVM CPI frames).
    pub fn inline(module: TemplateModule, options: InlineModuleOptions) -> Step {
        Step(StepNode::Inline {
            module,
            options,
            label: None,
        })
    }
}

/// Invocation data, `sha256` inputs, emitted logs, and return data: the TypeScript SDK's `data.*`.
pub mod data {
    use super::super::model::*;

    /// Literal bytes, such as an instruction discriminator.
    pub fn literal(bytes: impl AsRef<[u8]>) -> DataPart {
        DataPart(DataNode::Literal(bytes.as_ref().to_vec()))
    }

    /// `value` written with `encoding`.
    pub fn encode(encoding: Encoding, value: impl Into<Expr>) -> DataPart {
        DataPart(DataNode::Encoded(encoding, value.into()))
    }

    pub fn u8(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::U8, value)
    }

    pub fn u16(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::U16, value)
    }

    pub fn u32(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::U32, value)
    }

    pub fn i32(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::I32, value)
    }

    pub fn u64(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::U64, value)
    }

    pub fn i64(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::I64, value)
    }

    pub fn u128(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::U128, value)
    }

    pub fn i128(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::I128, value)
    }

    pub fn pubkey(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::Pubkey, value)
    }

    pub fn bool(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::Bool, value)
    }

    /// A `bytes` value, as many bytes as it holds.
    pub fn bytes(value: impl Into<Expr>) -> DataPart {
        encode(Encoding::Bytes, value)
    }
}

/// Account declarations and references: the TypeScript SDK's `account.*`.
pub mod account {
    use solana_program::pubkey::Pubkey;

    use super::super::model::*;

    /// A reference to fixed account `name`. A plain `&str` converts to the same thing.
    pub fn fixed(name: impl Into<String>) -> AccountRef {
        AccountRef::Fixed(name.into())
    }

    /// A reference to account `name` of the current batch row; valid inside `step::for_each`.
    pub fn iteration(name: impl Into<String>) -> AccountRef {
        AccountRef::Iteration(name.into())
    }

    /// Any account, read-only, not a signer: `{}`.
    pub fn readonly() -> Account {
        Account::new()
    }

    /// An account that signs: `{ signer: true }`.
    pub fn signer() -> Account {
        Account::new().signer()
    }

    /// A fixed `PolicyVault` PDA authority slot: `{ vaultSigner: true }`.
    pub fn vault_signer() -> Account {
        Account::new().vault_signer()
    }

    /// A writable account: `{ writable: true }`.
    pub fn writable() -> Account {
        Account::new().writable()
    }

    /// An account whose writability is caller-chosen at runtime: `{ dynamicWritable: true }`.
    pub fn dynamic_writable() -> Account {
        Account::new().dynamic_writable()
    }

    /// An account guaranteed read-only at runtime: `{ strictReadonly: true }`.
    pub fn strict_readonly() -> Account {
        Account::new().strict_readonly()
    }

    /// An executable account: `{ executable: true }`. Pin it with `.address(...)`, or opt out with
    /// `.unsafe_unpinned()`.
    pub fn executable() -> Account {
        Account::new().executable()
    }

    /// A program pinned to `address`: `{ executable: true, address }`.
    pub fn program(address: impl Into<Pubkey>) -> Account {
        Account::new().executable().address(address)
    }

    /// The System program, pinned.
    pub fn system_program() -> Account {
        program(Pubkey::new_from_array([0; 32]))
    }
}
