//! Declarative `BVM2` template authoring, compile-time module inlining, and typed run building:
//! mirrors the TypeScript SDK's `defineTemplate`, `defineModule`, `compileTemplate`, and
//! `buildRunInstruction` / `buildRunCheckedInstruction` / `buildRunInlineInstruction` one to one.
//!
//! A [`Template`] declares its inputs, accounts (with `AccountConstraint` v2 2-owner pins, 1..=8B
//! Anchor discriminator pins, `dynamic_writable`, and `strict_readonly`), optional batch rows,
//! account groups, and steps (including `step::if_else`, `step::break_if`,
//! `step::revalidate_account`, `step::capture_return_data`, `step::guard_signer_group`, and
//! compile-time `step::inline` modules). [`Template::compile`] lowers it to byte-for-byte
//! identical `BVM2` bytecode as the TypeScript SDK and verifies it through `ballista-common`,
//! returning its [`crate::CapabilityManifest`] and deterministic disassembly.
//!
//! ```
//! use ballista_sdk::template::prelude::*;
//!
//! let sweep = Template::new()
//!     .input("reserve", Type::U64)
//!     .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
//!     .account("vault", account::signer().writable())
//!     .account("destination", account::writable())
//!     .step(step::let_("balance", lamports("vault")))
//!     .step(step::require(var("balance").gt(input("reserve"))).label("aboveReserve"))
//!     .step(system_transfer(
//!         "systemProgram",
//!         "vault",
//!         "destination",
//!         var("balance") - input("reserve"),
//!     ));
//! let compiled = sweep.compile()?;
//! assert!(compiled.bytes.starts_with(b"BVM2"));
//! # Ok::<(), ballista_sdk::template::CompileError>(())
//! ```

mod builders;
mod compile;
pub mod expr;
mod helpers;
mod model;
mod modules;
mod run;
mod validate;

use core::fmt;

pub use builders::{account, data, step};
pub use compile::{CompileStats, CompiledTemplate, SourceMapEntry};
pub use helpers::{
    assert_associated_token_account, assert_ata, assert_pda, build_merkle_tree,
    create_associated_token_account, ed25519_signature, ensure_associated_token_account,
    hash_merkle_leaf, hash_merkle_leaf_with_domain, is_template_constant,
    is_trusted_signer_expression, merkle_allowlist, merkle_allowlist_leaf, merkle_allowlist_parts,
    merkle_hash_positional, merkle_hash_sorted_pair, system_transfer, token_transfer, AssertPda,
    AtaAccounts, Ed25519Signature, MerkleAllowlist, MerkleRoot, MerkleTree, MERKLE_LEAF_DOMAIN,
};
pub use model::{
    Account, AccountField, AccountRef, Batch, CastTarget, CastType, DataPart, DiscriminatorPin,
    Encoding, Expr, GuardSignerGroup, IfBranch, Invoke, Length, Loop, MerkleMode, Offset,
    ReadType, SignedDeltaTarget, Step, Template, Type, ValueType,
};
pub use modules::{
    expand_inline_modules, inline_module, jupiter_route_adapter, orca_position_adapter,
    pyth_price_adapter, InlineModuleOptions, InlinedModuleFragment, TemplateModule,
};
pub use run::{
    explain_run_error, AccountErrorInfo, ExplainRunErrorOptions, Integer, Row, Run, RunError,
    RunErrorExplanation, RunValue,
};

/// Everything a `BVM2` template definition and its run use: the types, `account`/`step`/`data`
/// modules, helpers, compile-time modules, every expression function, [`Row`],
/// [`crate::PostConditionBuilder`], `Pubkey` / `pubkey!`, and well-known program addresses.
pub mod prelude {
    pub use super::expr::*;
    pub use super::{
        account, assert_associated_token_account, assert_ata, assert_pda, build_merkle_tree,
        create_associated_token_account, data, ed25519_signature, ensure_associated_token_account,
        expand_inline_modules, explain_run_error, expr, hash_merkle_leaf,
        hash_merkle_leaf_with_domain, inline_module, jupiter_route_adapter, merkle_allowlist,
        merkle_allowlist_leaf, merkle_allowlist_parts, merkle_hash_positional,
        merkle_hash_sorted_pair, orca_position_adapter, pyth_price_adapter, step, system_transfer,
        token_transfer, Account, AccountErrorInfo, AccountField, AccountRef, AtaAccounts, Batch,
        CastTarget, CastType, CompileError, CompiledTemplate, DataPart, DiscriminatorPin, Encoding,
        ExplainRunErrorOptions, Expr, GuardSignerGroup, IfBranch, InlineModuleOptions,
        InlinedModuleFragment, Invoke, Length, Loop, MerkleAllowlist, MerkleMode, MerkleRoot,
        MerkleTree, Offset, ReadType, Row, RunError, RunErrorExplanation, SignedDeltaTarget, Step,
        Template, TemplateModule, Type, ValueType, MERKLE_LEAF_DOMAIN,
    };
    pub use crate::ballista_common::instruction::{IX_RUN, IX_RUN_CHECKED, IX_RUN_INLINE};
    pub use crate::{
        anchor_account_discriminator, anchor_discriminator, PostConditionBuilder,
        PostConditionSpec, PostConditionTarget, ASSOCIATED_TOKEN_PROGRAM_ID, ED25519_PROGRAM_ID,
        INSTRUCTIONS_SYSVAR_ID, SYSTEM_PROGRAM_ID, TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID,
    };
    pub use solana_program::pubkey;
    pub use solana_program::pubkey::Pubkey;
}

/// Why a template did not compile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompileError {
    message: String,
}

impl CompileError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        CompileError {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CompileError {}
