#!/usr/bin/env python3
"""Formal-spec security mutation runner for Ballista BVM2 + Lighthouse v2.

Runs all 38 security mutants (Classes A-E from Phase 4 blueprint) inside a throwaway
`git worktree` so the primary checkout is never modified. Each mutant is validated for
exact single-occurrence matching, compiled with `--no-run` first so compile errors are
honestly classified as `BUILD_FAIL` (never falsely counted as `KILLED`), and executed
against the offline formal-spec suites (`kani/Cargo.toml` and
`certora/Cargo.toml --features rt`), with optional `--with-program-tests` and
`--with-kani` CBMC modes.
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any


@dataclasses.dataclass(frozen=True)
class Mutant:
    id: str
    inv_id: str
    file: str
    description: str
    old: str
    new: str
    kani_harnesses: tuple[str, ...] = ()


MUTANTS: tuple[Mutant, ...] = (
    # =========================================================================
    # Class A: Custody, Vault Signing & Grant Lifecycle (9 Mutants)
    # =========================================================================
    Mutant(
        id="CUST-01",
        inv_id="INV-CUSTODY-02",
        file="common/src/kernel.rs",
        description="Allow ACCOUNT_VAULT_SIGNER when !allow_vault_signer in authorize_cpi_account_flags_ex",
        old=(
            "    if (has_s && (constraint_flags & ACCOUNT_SIGNER) == 0)\n"
            "        || (has_vs && (!allow_vault_signer || (constraint_flags & ACCOUNT_VAULT_SIGNER) == 0))\n"
            "        || (has_w && (constraint_flags & ACCOUNT_WRITABLE) == 0)\n"
            "        || (has_dw && (constraint_flags & ACCOUNT_DYNAMIC_WRITABLE) == 0)"
        ),
        new=(
            "    if (has_s && (constraint_flags & ACCOUNT_SIGNER) == 0)\n"
            "        || (has_vs && ((!allow_vault_signer && false) || (constraint_flags & ACCOUNT_VAULT_SIGNER) == 0))\n"
            "        || (has_w && (constraint_flags & ACCOUNT_WRITABLE) == 0)\n"
            "        || (has_dw && (constraint_flags & ACCOUNT_DYNAMIC_WRITABLE) == 0)"
        ),
        kani_harnesses=("proof_vault_cpi_signer_only_active_vault",),
    ),
    Mutant(
        id="CUST-02",
        inv_id="INV-CUSTODY-02",
        file="common/src/kernel.rs",
        description="Skip meta_addr == vault check in authorize_vault_cpi_signer",
        old=(
            "        if !pubkey_eq(meta_addr, vault) {\n"
            "            return Err(CpiAuthError::PrivilegeEscalation);\n"
            "        }"
        ),
        new=(
            "        if false && !pubkey_eq(meta_addr, vault) {\n"
            "            return Err(CpiAuthError::PrivilegeEscalation);\n"
            "        }"
        ),
        kani_harnesses=("proof_vault_cpi_signer_only_active_vault",),
    ),
    Mutant(
        id="CUST-03",
        inv_id="INV-CUSTODY-03",
        file="common/src/kernel.rs",
        description="Drop target_program == self_program_id check in authorize_vault_owner_invoke",
        old=(
            "    if pubkey_eq(target_program, self_program_id) {\n"
            "        return Err(VaultInvokeError::SelfReentryForbidden);\n"
            "    }"
        ),
        new=(
            "    if false && pubkey_eq(target_program, self_program_id) {\n"
            "        return Err(VaultInvokeError::SelfReentryForbidden);\n"
            "    }"
        ),
        kani_harnesses=("proof_vault_owner_invoke_blocks_reentry_and_ballista_vault",),
    ),
    Mutant(
        id="CUST-04",
        inv_id="INV-CUSTODY-03",
        file="common/src/kernel.rs",
        description="Drop vault_owned_by_self rejection in authorize_vault_owner_invoke",
        old=(
            "    if vault_owned_by_self {\n"
            "        return Err(VaultInvokeError::InvalidVaultAccount);\n"
            "    }"
        ),
        new=(
            "    if false && vault_owned_by_self {\n"
            "        return Err(VaultInvokeError::InvalidVaultAccount);\n"
            "    }"
        ),
        kani_harnesses=("proof_vault_owner_invoke_blocks_reentry_and_ballista_vault",),
    ),
    Mutant(
        id="CUST-05",
        inv_id="INV-CUSTODY-05",
        file="common/src/kernel.rs",
        description="Drop GRANT_FLAG_REVOKED rejection in authorize_grant_run",
        old=(
            "    if (params.grant_flags & GRANT_FLAG_REVOKED) != 0 {\n"
            "        return Err(GrantRunError::GrantRevoked);\n"
            "    }"
        ),
        new=(
            "    if false && (params.grant_flags & GRANT_FLAG_REVOKED) != 0 {\n"
            "        return Err(GrantRunError::GrantRevoked);\n"
            "    }"
        ),
        kani_harnesses=("proof_grant_run_authorization",),
    ),
    Mutant(
        id="CUST-06",
        inv_id="INV-CUSTODY-05",
        file="common/src/kernel.rs",
        description="Drop CAP_VAULT_ELIGIBLE (is_vault_eligible) check in authorize_grant_run",
        old=(
            "    if !is_vault_eligible(params.template_cap_flags) {\n"
            "        return Err(GrantRunError::TemplateNotVaultEligible);\n"
            "    }"
        ),
        new=(
            "    if false && !is_vault_eligible(params.template_cap_flags) {\n"
            "        return Err(GrantRunError::TemplateNotVaultEligible);\n"
            "    }"
        ),
        kani_harnesses=("proof_grant_run_authorization",),
    ),
    Mutant(
        id="CUST-07",
        inv_id="INV-CUSTODY-06",
        file="common/src/kernel.rs",
        description="Drop rent_recipient == grant_addr self-alias rejection in authorize_grant_close",
        old=(
            "    if pubkey_eq(rent_recipient_addr, grant_addr) {\n"
            "        return Err(GrantCloseError::InvalidRentRecipient);\n"
            "    }"
        ),
        new=(
            "    if false && pubkey_eq(rent_recipient_addr, grant_addr) {\n"
            "        return Err(GrantCloseError::InvalidRentRecipient);\n"
            "    }"
        ),
        kani_harnesses=("proof_grant_close_never_steals_rent",),
    ),
    Mutant(
        id="CUST-08",
        inv_id="INV-CUSTODY-06",
        file="programs/ballista/src/processor/grant.rs",
        description="Skip header.revoke() in revoke_grant_checked",
        old=(
            "    verify_pda(&grant_addr, header)?;\n"
            "    header.revoke();\n"
            "    Ok(())"
        ),
        new=(
            "    verify_pda(&grant_addr, header)?;\n"
            "    if false {\n"
            "        header.revoke();\n"
            "    }\n"
            "    Ok(())"
        ),
    ),
    Mutant(
        id="CUST-09",
        inv_id="INV-CUSTODY-07",
        file="common/src/kernel.rs",
        description="Allow LifecycleOp::Close on TEMPLATE_FLAG_IMMUTABLE in authorize_lifecycle_transition",
        old=(
            "            if (flags & TEMPLATE_FLAG_IMMUTABLE) != 0 {\n"
            "                return Err(LifecycleError::Immutable);\n"
            "            }"
        ),
        new=(
            "            if false && (flags & TEMPLATE_FLAG_IMMUTABLE) != 0 {\n"
            "                return Err(LifecycleError::Immutable);\n"
            "            }"
        ),
        kani_harnesses=("proof_lifecycle_and_run_checked",),
    ),
    # =========================================================================
    # Class B: Protocol Creation Fees & FeeConfig Governance (9 Mutants)
    # =========================================================================
    Mutant(
        id="FEE-01",
        inv_id="INV-FEE-01",
        file="common/src/kernel.rs",
        description="Return lamports: 0 on FeeConfigAccountState::Initialized in authorize_creation_fee",
        old=(
            "        } => match kind {\n"
            "            FeeKind::Template => (treasury, template_fee_lamports, MAX_TEMPLATE_FEE_LAMPORTS),\n"
            "            FeeKind::Grant => (treasury, grant_fee_lamports, MAX_GRANT_FEE_LAMPORTS),\n"
            "        },"
        ),
        new=(
            "        } => match kind {\n"
            "            FeeKind::Template => (treasury, template_fee_lamports & 0, MAX_TEMPLATE_FEE_LAMPORTS),\n"
            "            FeeKind::Grant => (treasury, grant_fee_lamports & 0, MAX_GRANT_FEE_LAMPORTS),\n"
            "        },"
        ),
        kani_harnesses=("proof_creation_fee_zero_bypass_and_treasury_aliasing",),
    ),
    Mutant(
        id="FEE-02",
        inv_id="INV-FEE-02",
        file="common/src/kernel.rs",
        description="Treat corrupted FeeConfig data as FeeConfigAccountState::Uninitialized in resolve_fee_config_state",
        old=(
            "        let Ok(account) = FeeConfigAccount::parse(fee_config_data) else {\n"
            "            return Err(FeeConfigError::InvalidFeeConfig);\n"
            "        };"
        ),
        new=(
            "        let Ok(account) = FeeConfigAccount::parse(fee_config_data) else {\n"
            "            return Ok(FeeConfigAccountState::Uninitialized);\n"
            "        };"
        ),
        kani_harnesses=("proof_resolve_fee_config_state_fail_closed",),
    ),
    Mutant(
        id="FEE-03",
        inv_id="INV-FEE-03",
        file="common/src/kernel.rs",
        description="Relax template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS to > MAX_TEMPLATE_FEE_LAMPORTS + 1 in validate_fee_config_params",
        old=(
            "    if template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS\n"
            "        || grant_fee_lamports > MAX_GRANT_FEE_LAMPORTS\n"
            "    {\n"
            "        return Err(FeeConfigError::FeeExceedsCap);\n"
            "    }"
        ),
        new=(
            "    if template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS + 1\n"
            "        || grant_fee_lamports > MAX_GRANT_FEE_LAMPORTS\n"
            "    {\n"
            "        return Err(FeeConfigError::FeeExceedsCap);\n"
            "    }"
        ),
        kani_harnesses=(
            "proof_fee_config_init_requires_upgrade_authority_and_enforces_caps",
            "proof_fee_config_update_caps_authority_and_freeze_irreversibility",
        ),
    ),
    Mutant(
        id="FEE-04",
        inv_id="INV-FEE-03",
        file="common/src/kernel.rs",
        description="Relax grant_fee_lamports > MAX_GRANT_FEE_LAMPORTS cap in validate_fee_config_params",
        old=(
            "    if template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS\n"
            "        || grant_fee_lamports > MAX_GRANT_FEE_LAMPORTS\n"
            "    {\n"
            "        return Err(FeeConfigError::FeeExceedsCap);\n"
            "    }"
        ),
        new=(
            "    if template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS\n"
            "        || (false && grant_fee_lamports > MAX_GRANT_FEE_LAMPORTS)\n"
            "    {\n"
            "        return Err(FeeConfigError::FeeExceedsCap);\n"
            "    }"
        ),
        kani_harnesses=(
            "proof_fee_config_init_requires_upgrade_authority_and_enforces_caps",
            "proof_fee_config_update_caps_authority_and_freeze_irreversibility",
        ),
    ),
    Mutant(
        id="FEE-05",
        inv_id="INV-FEE-04",
        file="common/src/kernel.rs",
        description="Skip BPF Loader v3 program_data_owner check in authorize_program_upgrade_authority",
        old=(
            "    if !pubkey_eq(program_data_owner, &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS) {\n"
            "        return Err(FeeConfigError::InvalidFeeAuthority);\n"
            "    }"
        ),
        new=(
            "    if false && !pubkey_eq(program_data_owner, &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS) {\n"
            "        return Err(FeeConfigError::InvalidFeeAuthority);\n"
            "    }"
        ),
        kani_harnesses=("proof_fee_config_init_requires_upgrade_authority_and_enforces_caps",),
    ),
    Mutant(
        id="FEE-06",
        inv_id="INV-FEE-05",
        file="common/src/kernel.rs",
        description="Drop current_authority == [0u8; 32] (FeeConfigFrozen) check in authorize_update_fee_config",
        old=(
            "    if is_zero_pubkey(current_authority) {\n"
            "        return Err(FeeConfigError::FeeConfigFrozen);\n"
            "    }"
        ),
        new=(
            "    if false && is_zero_pubkey(current_authority) {\n"
            "        return Err(FeeConfigError::FeeConfigFrozen);\n"
            "    }"
        ),
        kani_harnesses=("proof_fee_config_update_caps_authority_and_freeze_irreversibility",),
    ),
    Mutant(
        id="FEE-07",
        inv_id="INV-FEE-06",
        file="common/src/kernel.rs",
        description="Drop forbidden_aliases check on treasury in authorize_creation_fee",
        old=(
            "    for &forbidden in forbidden_aliases {\n"
            "        if pubkey_eq(tr.addr, forbidden) {\n"
            "            return Err(FeeConfigError::InvalidFeeTreasury);\n"
            "        }\n"
            "    }"
        ),
        new=(
            "    for &forbidden in forbidden_aliases {\n"
            "        if false && pubkey_eq(tr.addr, forbidden) {\n"
            "            return Err(FeeConfigError::InvalidFeeTreasury);\n"
            "        }\n"
            "    }"
        ),
        kani_harnesses=("proof_creation_fee_zero_bypass_and_treasury_aliasing",),
    ),
    Mutant(
        id="FEE-08",
        inv_id="INV-FEE-04",
        file="programs/ballista/src/processor/fee.rs",
        description="Drop system_program.executable() check in validate_init_fee_config_checked",
        old=(
            "    if system_program.address() != &pinocchio_system::ID || !system_program.executable() {\n"
            "        return Err(ProgramError::IncorrectProgramId);\n"
            "    }"
        ),
        new=(
            "    if system_program.address() != &pinocchio_system::ID || (false && !system_program.executable()) {\n"
            "        return Err(ProgramError::IncorrectProgramId);\n"
            "    }"
        ),
    ),
    Mutant(
        id="FEE-09",
        inv_id="INV-FEE-05",
        file="programs/ballista/src/processor/fee.rs",
        description="Drop header.bump() != expected_bump check in update_fee_config_checked",
        old=(
            "    if header.bump() != expected_bump {\n"
            "        return Err(BallistaError::InvalidFeeConfig.into());\n"
            "    }"
        ),
        new=(
            "    if false && header.bump() != expected_bump {\n"
            "        return Err(BallistaError::InvalidFeeConfig.into());\n"
            "    }"
        ),
    ),
    # =========================================================================
    # Class C: Static Verifier & Parsers (8 Mutants)
    # =========================================================================
    Mutant(
        id="VER-01",
        inv_id="INV-VERIFY-02",
        file="common/src/template/verify.rs",
        description="Skip definite-initialization check on a register read in ProgramView::require_reg",
        old=(
            "    fn require_reg(\n"
            "        &self,\n"
            "        env: &Env,\n"
            "        bank: u8,\n"
            "        reg: u8,\n"
            "        expected: RegType,\n"
            "    ) -> Result<SlotInfo, TemplateError> {\n"
            "        let slot = self.require_any_in_bank(env, bank, reg)?;\n"
            "        if slot.reg_type != expected {\n"
            "            return Err(TemplateError::TypeMismatch);\n"
            "        }\n"
            "        Ok(slot)\n"
            "    }"
        ),
        new=(
            "    fn require_reg(\n"
            "        &self,\n"
            "        env: &Env,\n"
            "        bank: u8,\n"
            "        reg: u8,\n"
            "        expected: RegType,\n"
            "    ) -> Result<SlotInfo, TemplateError> {\n"
            "        let slot = match self.require_any_in_bank(env, bank, reg) {\n"
            "            Ok(slot) => slot,\n"
            "            Err(TemplateError::RegisterNotInitialized(_)) => SlotInfo {\n"
            "                reg_type: expected,\n"
            "                bytes_max_len: 0,\n"
            "                tainted: false,\n"
            "            },\n"
            "            Err(err) => return Err(err),\n"
            "        };\n"
            "        if slot.reg_type != expected {\n"
            "            return Err(TemplateError::TypeMismatch);\n"
            "        }\n"
            "        Ok(slot)\n"
            "    }"
        ),
        kani_harnesses=("proof_verify_straight_line_def_init_and_type_safety",),
    ),
    Mutant(
        id="VER-02",
        inv_id="INV-VERIFY-04",
        file="common/src/template/verify.rs",
        description="Replace IF/ELSE branch intersection with union on initialized register slots in Env::join",
        old=(
            "        for r in 0..header.regs_w64() {\n"
            "            let a = self.w64[r];\n"
            "            let b = other.w64[r];\n"
            "            let ta = a & TYPE_MASK_U8;\n"
            "            let tb = b & TYPE_MASK_U8;\n"
            "            if ta != W64_NONE && ta == tb {\n"
            "                self.w64[r] = ta | ((a | b) & TAINT_U8);\n"
            "            } else {\n"
            "                self.w64[r] = W64_NONE;\n"
            "            }\n"
            "        }\n"
            "        for r in 0..header.regs_w128() {\n"
            "            let a = self.w128[r];\n"
            "            let b = other.w128[r];\n"
            "            let ta = a & TYPE_MASK_U8;\n"
            "            let tb = b & TYPE_MASK_U8;\n"
            "            if ta != W128_NONE && ta == tb {\n"
            "                self.w128[r] = ta | ((a | b) & TAINT_U8);\n"
            "            } else {\n"
            "                self.w128[r] = W128_NONE;\n"
            "            }\n"
            "        }\n"
            "        for r in 0..header.regs_pk() {\n"
            "            let a = self.pk[r];\n"
            "            let b = other.pk[r];\n"
            "            if (a & TYPE_MASK_U8) == PK_INIT && (b & TYPE_MASK_U8) == PK_INIT {\n"
            "                self.pk[r] = PK_INIT | ((a | b) & TAINT_U8);\n"
            "            } else {\n"
            "                self.pk[r] = PK_NONE;\n"
            "            }\n"
            "        }\n"
            "        for r in 0..header.regs_bytes() {\n"
            "            let a = self.bytes[r];\n"
            "            let b = other.bytes[r];\n"
            "            if a != BYTES_NONE && b != BYTES_NONE {\n"
            "                let len = (a & BYTES_LEN_MASK_U16).max(b & BYTES_LEN_MASK_U16);\n"
            "                let taint = (a | b) & BYTES_TAINT_U16;\n"
            "                self.bytes[r] = len | taint;\n"
            "            } else {\n"
            "                self.bytes[r] = BYTES_NONE;\n"
            "            }\n"
            "        }"
        ),
        new=(
            "        for r in 0..header.regs_w64() {\n"
            "            let a = self.w64[r];\n"
            "            let b = other.w64[r];\n"
            "            let ta = a & TYPE_MASK_U8;\n"
            "            let tb = b & TYPE_MASK_U8;\n"
            "            if ta != W64_NONE && ta == tb {\n"
            "                self.w64[r] = ta | ((a | b) & TAINT_U8);\n"
            "            } else if ta != W64_NONE {\n"
            "                self.w64[r] = a;\n"
            "            } else if tb != W64_NONE {\n"
            "                self.w64[r] = b;\n"
            "            } else {\n"
            "                self.w64[r] = W64_NONE;\n"
            "            }\n"
            "        }\n"
            "        for r in 0..header.regs_w128() {\n"
            "            let a = self.w128[r];\n"
            "            let b = other.w128[r];\n"
            "            let ta = a & TYPE_MASK_U8;\n"
            "            let tb = b & TYPE_MASK_U8;\n"
            "            if ta != W128_NONE && ta == tb {\n"
            "                self.w128[r] = ta | ((a | b) & TAINT_U8);\n"
            "            } else if ta != W128_NONE {\n"
            "                self.w128[r] = a;\n"
            "            } else if tb != W128_NONE {\n"
            "                self.w128[r] = b;\n"
            "            } else {\n"
            "                self.w128[r] = W128_NONE;\n"
            "            }\n"
            "        }\n"
            "        for r in 0..header.regs_pk() {\n"
            "            let a = self.pk[r];\n"
            "            let b = other.pk[r];\n"
            "            if (a & TYPE_MASK_U8) == PK_INIT && (b & TYPE_MASK_U8) == PK_INIT {\n"
            "                self.pk[r] = PK_INIT | ((a | b) & TAINT_U8);\n"
            "            } else if (a & TYPE_MASK_U8) == PK_INIT {\n"
            "                self.pk[r] = a;\n"
            "            } else if (b & TYPE_MASK_U8) == PK_INIT {\n"
            "                self.pk[r] = b;\n"
            "            } else {\n"
            "                self.pk[r] = PK_NONE;\n"
            "            }\n"
            "        }\n"
            "        for r in 0..header.regs_bytes() {\n"
            "            let a = self.bytes[r];\n"
            "            let b = other.bytes[r];\n"
            "            if a != BYTES_NONE && b != BYTES_NONE {\n"
            "                let len = (a & BYTES_LEN_MASK_U16).max(b & BYTES_LEN_MASK_U16);\n"
            "                let taint = (a | b) & BYTES_TAINT_U16;\n"
            "                self.bytes[r] = len | taint;\n"
            "            } else if a != BYTES_NONE {\n"
            "                self.bytes[r] = a;\n"
            "            } else if b != BYTES_NONE {\n"
            "                self.bytes[r] = b;\n"
            "            } else {\n"
            "                self.bytes[r] = BYTES_NONE;\n"
            "            }\n"
            "        }"
        ),
        kani_harnesses=("proof_verify_if_else_merge_and_clock_taint_soundness",),
    ),
    Mutant(
        id="VER-03",
        inv_id="INV-VERIFY-06",
        file="common/src/template/verify.rs",
        description="Drop CAP_NO_CLOCK_BRANCH clearing when OP_IF condition is clock-tainted",
        old=(
            "                    let cond = self.require_reg(env, BANK_W64, f1, RegType::Bool)?;\n"
            "                    if cond.tainted {\n"
            "                        tracker.no_clock_branch = false;\n"
            "                    }"
        ),
        new=(
            "                    let cond = self.require_reg(env, BANK_W64, f1, RegType::Bool)?;\n"
            "                    if false && cond.tainted {\n"
            "                        tracker.no_clock_branch = false;\n"
            "                    }"
        ),
        kani_harnesses=("proof_verify_if_else_merge_and_clock_taint_soundness",),
    ),
    Mutant(
        id="VER-04",
        inv_id="INV-VERIFY-07",
        file="common/src/kernel.rs",
        description="Remove CAP_NO_UNSCANNED_GROUPS from check_strict_vault_gate requirements",
        old="    let missing = CAP_VAULT_ELIGIBLE_REQUIREMENTS & !cap_flags;",
        new="    let missing = (CAP_VAULT_ELIGIBLE_REQUIREMENTS & !CAP_NO_UNSCANNED_GROUPS) & !cap_flags;",
        kani_harnesses=(
            "proof_strict_vault_gate_soundness",
            "proof_verify_repeat_vault_guard_group_gate",
        ),
    ),
    Mutant(
        id="VER-05",
        inv_id="INV-VERIFY-07",
        file="common/src/kernel.rs",
        description="Remove CAP_NO_SELF_REENTRY from derive_capability_manifest CAP_VAULT_ELIGIBLE check",
        old=(
            "    if (flags & CAP_VAULT_ELIGIBLE_REQUIREMENTS) == CAP_VAULT_ELIGIBLE_REQUIREMENTS {\n"
            "        flags |= CAP_VAULT_ELIGIBLE;\n"
            "    }"
        ),
        new=(
            "    const REQS: u32 = CAP_VAULT_ELIGIBLE_REQUIREMENTS & !CAP_NO_SELF_REENTRY;\n"
            "    if (flags & REQS) == REQS {\n"
            "        flags |= CAP_VAULT_ELIGIBLE;\n"
            "    }"
        ),
        kani_harnesses=(
            "proof_strict_vault_gate_soundness",
            "proof_verify_repeat_vault_guard_group_gate",
        ),
    ),
    Mutant(
        id="VER-06",
        inv_id="INV-VERIFY-01",
        file="common/src/template/account.rs",
        description="Allow TEMPLATE_STATE_UPLOADING in TemplateAccount::finalized_unchecked",
        old=(
            "        if header.discriminator != TEMPLATE_ACCOUNT_DISCRIMINATOR\n"
            "            || header.version != TEMPLATE_ACCOUNT_VERSION\n"
            "            || header.state != TEMPLATE_STATE_FINALIZED\n"
            "        {\n"
            "            return None;\n"
            "        }"
        ),
        new=(
            "        if header.discriminator != TEMPLATE_ACCOUNT_DISCRIMINATOR\n"
            "            || header.version != TEMPLATE_ACCOUNT_VERSION\n"
            "            || (header.state != TEMPLATE_STATE_FINALIZED\n"
            "                && header.state != TEMPLATE_STATE_UPLOADING)\n"
            "        {\n"
            "            return None;\n"
            "        }"
        ),
        kani_harnesses=("proof_template_account_parse_and_fast_path",),
    ),
    Mutant(
        id="VER-07",
        inv_id="INV-CUSTODY-05",
        file="common/src/template/account.rs",
        description="Drop state_len > MAX_GRANT_STATE_LEN check in GrantAccount::parse",
        old=(
            "    let state_len = header.state_len();\n"
            "    if state_len > MAX_GRANT_STATE_LEN {\n"
            "        return Err(GrantAccountError::InvalidStateLength(state_len));\n"
            "    }"
        ),
        new=(
            "    let state_len = header.state_len();\n"
            "    if false && state_len > MAX_GRANT_STATE_LEN {\n"
            "        return Err(GrantAccountError::InvalidStateLength(state_len));\n"
            "    }"
        ),
        kani_harnesses=("proof_grant_account_parse_enforces_all_7_invariants",),
    ),
    Mutant(
        id="VER-08",
        inv_id="INV-FEE-03",
        file="common/src/template/account.rs",
        description="Drop template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS check in FeeConfigAccount::parse",
        old=(
            "    if header.template_fee_lamports() > MAX_TEMPLATE_FEE_LAMPORTS\n"
            "        || header.grant_fee_lamports() > MAX_GRANT_FEE_LAMPORTS\n"
            "    {\n"
            "        return Err(FeeConfigAccountError::FeeExceedsCap);\n"
            "    }"
        ),
        new=(
            "    if (false && header.template_fee_lamports() > MAX_TEMPLATE_FEE_LAMPORTS)\n"
            "        || header.grant_fee_lamports() > MAX_GRANT_FEE_LAMPORTS\n"
            "    {\n"
            "        return Err(FeeConfigAccountError::FeeExceedsCap);\n"
            "    }"
        ),
        kani_harnesses=("proof_fee_config_account_parse_enforces_all_invariants",),
    ),
    # =========================================================================
    # Class D: VM Arithmetic, Isolation & OP_GUARD_SIGNER_GROUP (7 Mutants)
    # =========================================================================
    Mutant(
        id="VM-01",
        inv_id="INV-VM-04",
        file="common/src/kernel.rs",
        description="Drop template_addr equality check in check_writable_cpi_target_masked",
        old=(
            "    if let Some(tpl) = template_addr {\n"
            "        if meta_addr == tpl {\n"
            "            return false;\n"
            "        }\n"
            "    }\n"
            "    if let Some(grant) = grant_addr {\n"
            "        if meta_addr == grant {\n"
            "            return false;\n"
            "        }\n"
            "    }\n"
            "    while strict_ro_mask != 0 {"
        ),
        new=(
            "    if let Some(tpl) = template_addr {\n"
            "        if false && meta_addr == tpl {\n"
            "            return false;\n"
            "        }\n"
            "    }\n"
            "    if let Some(grant) = grant_addr {\n"
            "        if meta_addr == grant {\n"
            "            return false;\n"
            "        }\n"
            "    }\n"
            "    while strict_ro_mask != 0 {"
        ),
        kani_harnesses=(
            "proof_strict_ro_and_template_block_aliased_writable_cpi",
            "proof_vault_cpi_blocks_grant_and_template_write_aliasing",
        ),
    ),
    Mutant(
        id="VM-02",
        inv_id="INV-VM-04",
        file="common/src/kernel.rs",
        description="Drop grant_addr equality check in check_writable_vault_cpi_target_masked",
        old=(
            "    if let Some(grant) = grant_addr {\n"
            "        if meta_addr == grant {\n"
            "            return false;\n"
            "        }\n"
            "    }\n"
            "    while strict_ro_mask != 0 {"
        ),
        new=(
            "    if let Some(grant) = grant_addr {\n"
            "        if false && meta_addr == grant {\n"
            "            return false;\n"
            "        }\n"
            "    }\n"
            "    while strict_ro_mask != 0 {"
        ),
        kani_harnesses=("proof_vault_cpi_blocks_grant_and_template_write_aliasing",),
    ),
    Mutant(
        id="VM-03",
        inv_id="INV-VM-02",
        file="common/src/math.rs",
        description="Drop round_up && remainder != 0 increment in mul_div_u64",
        old=(
            "    if round_up && remainder != 0 {\n"
            "        quotient.checked_add(1).ok_or(MathError::ArithmeticOverflow)\n"
            "    } else {\n"
            "        Ok(quotient)\n"
            "    }"
        ),
        new=(
            "    if false && round_up && remainder != 0 {\n"
            "        quotient.checked_add(1).ok_or(MathError::ArithmeticOverflow)\n"
            "    } else {\n"
            "        Ok(quotient)\n"
            "    }"
        ),
        kani_harnesses=("proof_mul_div_u64_exact_cross_multiplication",),
    ),
    Mutant(
        id="VM-04",
        inv_id="INV-VM-02",
        file="common/src/math.rs",
        description="Drop diff > (1u128 << 127) overflow check in signed_delta_u128_to_i128",
        old=(
            "        let diff = before - after;\n"
            "        if diff > (1u128 << 127) {\n"
            "            return Err(MathError::ArithmeticOverflow);\n"
            "        }\n"
            "        Ok(diff.wrapping_neg() as i128)"
        ),
        new=(
            "        let diff = before - after;\n"
            "        if false && diff > (1u128 << 127) {\n"
            "            return Err(MathError::ArithmeticOverflow);\n"
            "        }\n"
            "        Ok(diff.wrapping_neg() as i128)"
        ),
        kani_harnesses=("proof_pow10_and_signed_delta_all_modes",),
    ),
    Mutant(
        id="VM-05",
        inv_id="INV-VM-05",
        file="common/src/guard.rs",
        description="Change prev < next to prev <= next in is_pair_strictly_ascending (allows duplicates)",
        old=(
            "pub fn is_pair_strictly_ascending(prev: &[u8; 32], next: &[u8; 32]) -> bool {\n"
            "    prev < next\n"
            "}"
        ),
        new=(
            "pub fn is_pair_strictly_ascending(prev: &[u8; 32], next: &[u8; 32]) -> bool {\n"
            "    prev <= next\n"
            "}"
        ),
        kani_harnesses=("proof_guard_signer_group_all_account_types_and_sorted_unique",),
    ),
    Mutant(
        id="VM-06",
        inv_id="INV-VM-05",
        file="common/src/guard.rs",
        description="Drop close_authority (offset = 129) check in check_token_member_data",
        old=(
            "    } else if data.len() >= 165\n"
            "        && (slice_eq_32(&data[32..64], signer_key)\n"
            "            || has_coption_key(data, 72, signer_key)\n"
            "            || has_coption_key(data, 129, signer_key))\n"
            "    {\n"
            "        return Err(GuardError::TokenAuthorityViolation);\n"
            "    }"
        ),
        new=(
            "    } else if data.len() >= 165\n"
            "        && (slice_eq_32(&data[32..64], signer_key)\n"
            "            || has_coption_key(data, 72, signer_key)\n"
            "            || (false && has_coption_key(data, 129, signer_key)))\n"
            "    {\n"
            "        return Err(GuardError::TokenAuthorityViolation);\n"
            "    }"
        ),
        kani_harnesses=("proof_guard_signer_group_all_account_types_and_sorted_unique",),
    ),
    Mutant(
        id="VM-07",
        inv_id="INV-VM-05",
        file="programs/ballista/src/processor/guard.rs",
        description="Drop !allow_signer_writable && pubkey_eq(member_key, signer_key) SOL drain check",
        old=(
            "        if !allow_signer_writable && pubkey_eq(member_key, signer_key) {\n"
            "            return Err(BallistaError::SignerGroupViolation.into());\n"
            "        }"
        ),
        new=(
            "        if false && !allow_signer_writable && pubkey_eq(member_key, signer_key) {\n"
            "            return Err(BallistaError::SignerGroupViolation.into());\n"
            "        }"
        ),
    ),
    # =========================================================================
    # Class E: Lighthouse v2 Post-Condition Trailer (5 Mutants)
    # =========================================================================
    Mutant(
        id="TRL-01",
        inv_id="INV-TRAILER-01",
        file="common/src/template/trailer.rs",
        description="Drop !cursor.is_empty() (TrailingBytes) check in PostConditionTrailer::parse_inner",
        old=(
            "        if !cursor.is_empty() {\n"
            "            return Err(PostConditionError::TrailingBytes);\n"
            "        }"
        ),
        new=(
            "        if false && !cursor.is_empty() {\n"
            "            return Err(PostConditionError::TrailingBytes);\n"
            "        }"
        ),
        kani_harnesses=("proof_post_condition_trailer_parse_no_panic_and_exact_round_trip",),
    ),
    Mutant(
        id="TRL-02",
        inv_id="INV-TRAILER-02",
        file="common/src/template/trailer.rs",
        description="Drop SolMaxDebit overdraft check in evaluate_post_condition",
        old=(
            "        PostCondition::SolMaxDebit { max_debit, .. } => {\n"
            "            let TrailerSnapshot::U64(pre_val) = pre else {\n"
            "                return false;\n"
            "            };\n"
            "            pre_val.saturating_sub(post.lamports) <= max_debit\n"
            "        }"
        ),
        new=(
            "        PostCondition::SolMaxDebit { max_debit, .. } => {\n"
            "            let TrailerSnapshot::U64(pre_val) = pre else {\n"
            "                return false;\n"
            "            };\n"
            "            pre_val.saturating_sub(post.lamports) <= max_debit || true\n"
            "        }"
        ),
        kani_harnesses=("proof_lighthouse_v2_all_7_post_conditions",),
    ),
    Mutant(
        id="TRL-03",
        inv_id="INV-TRAILER-02",
        file="common/src/template/trailer.rs",
        description="Allow empty System-owned pre-account on TokenMaxDebit in capture_pre_snapshot",
        old=(
            "        PostCondition::TokenMaxDebit { .. } => {\n"
            "            let amount = read_spl_token_amount(acct.owner, acct.data).ok_or(())?;\n"
            "            Ok(TrailerSnapshot::U64(amount))\n"
            "        }"
        ),
        new=(
            "        PostCondition::TokenMaxDebit { .. } => {\n"
            "            let amount = if acct.data.is_empty() && pubkey_eq(acct.owner, &SYSTEM_PROGRAM_ADDRESS) {\n"
            "                0\n"
            "            } else {\n"
            "                read_spl_token_amount(acct.owner, acct.data).ok_or(())?\n"
            "            };\n"
            "            Ok(TrailerSnapshot::U64(amount))\n"
            "        }"
        ),
        kani_harnesses=("proof_lighthouse_v2_all_7_post_conditions",),
    ),
    Mutant(
        id="TRL-04",
        inv_id="INV-TRAILER-03",
        file="common/src/template/trailer.rs",
        description="Truncate token_authority_slices to exclude close_authority (121..165)",
        old="    Some((&data[32..64], &data[72..109], &data[121..165]))",
        new="    Some((&data[32..64], &data[72..109], &data[121..121]))",
        kani_harnesses=("proof_lighthouse_v2_all_7_post_conditions",),
    ),
    Mutant(
        id="TRL-05",
        inv_id="INV-TRAILER-04",
        file="programs/ballista/src/processor/trailer.rs",
        description="Skip verify_post_conditions_inner failure return on AccountOwnerIs mismatch",
        old=(
            "            PostCondition::AccountOwnerIs { .. } => {\n"
            "                let post = AccountSnapshotInput {\n"
            "                    lamports: 0,\n"
            "                    owner: acct.owner().as_array(),\n"
            "                    data: &[],\n"
            "                };\n"
            "                if !evaluate_post_condition(cond, TrailerSnapshot::None, post, &mut hash3) {\n"
            "                    return Err(fail());\n"
            "                }\n"
            "            }"
        ),
        new=(
            "            PostCondition::AccountOwnerIs { .. } => {\n"
            "                let post = AccountSnapshotInput {\n"
            "                    lamports: 0,\n"
            "                    owner: acct.owner().as_array(),\n"
            "                    data: &[],\n"
            "                };\n"
            "                if false && !evaluate_post_condition(cond, TrailerSnapshot::None, post, &mut hash3) {\n"
            "                    return Err(fail());\n"
            "                }\n"
            "            }"
        ),
    ),
)

EXCLUDED_DIR_NAMES = frozenset({"target", "node_modules", ".git", "__pycache__"})
EXCLUDED_REL_PREFIXES = (
    ("docs", ".vitepress", "dist"),
    ("docs", ".vitepress", "cache"),
)

STATUS_KILLED_KANI = "KILLED_KANI"
STATUS_KILLED_CERTORA_RT = "KILLED_CERTORA_RT"
STATUS_KILLED_BOTH = "KILLED_BOTH"
STATUS_SURVIVED = "SURVIVED"
STATUS_BUILD_FAIL = "BUILD_FAIL"
STATUS_PATCH_MISS = "PATCH_MISS"
KILLED_STATUSES = frozenset({STATUS_KILLED_KANI, STATUS_KILLED_CERTORA_RT, STATUS_KILLED_BOTH})


def is_excluded_relpath(rel: Path) -> bool:
    parts = rel.parts
    if any(part in EXCLUDED_DIR_NAMES for part in parts):
        return True
    for prefix in EXCLUDED_REL_PREFIXES:
        if len(parts) >= len(prefix) and parts[: len(prefix)] == prefix:
            return True
    return False


def run_cmd(
    cmd: list[str],
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        cwd=str(cwd) if cwd is not None else None,
        env=env,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )


def tail_lines(text: str, max_lines: int = 25) -> str:
    lines = [line for line in text.splitlines() if line.strip()]
    if len(lines) <= max_lines:
        return "\n".join(lines)
    return "\n".join(lines[-max_lines:])


def make_cargo_env(target_dir: Path) -> dict[str, str]:
    """Return subprocess environment with worktree-local CARGO_TARGET_DIR and no -D warnings."""
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(target_dir)
    # Strip RUSTFLAGS so ambient `-D warnings` does not turn a semantic mutant into BUILD_FAIL.
    env.pop("RUSTFLAGS", None)
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    return env


def overlay_dirty_files(repo: Path, worktree: Path) -> tuple[int, int]:
    """Overlay modified, added, untracked, renamed, and deleted repo files onto worktree."""
    proc = subprocess.run(
        [
            "git",
            "-C",
            str(repo),
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"git status --porcelain failed ({proc.returncode}): "
            f"{proc.stderr.decode('utf-8', errors='replace')}"
        )

    tokens = proc.stdout.split(b"\x00")
    copied = 0
    deleted = 0
    idx = 0
    while idx < len(tokens):
        entry = tokens[idx]
        idx += 1
        if not entry:
            continue
        if len(entry) < 4:
            continue
        status_xy = entry[:2].decode("ascii", errors="replace")
        rel_str = entry[3:].decode("utf-8", errors="surrogateescape")
        orig_rel_str: str | None = None
        if status_xy[0] in ("R", "C") or status_xy[1] in ("R", "C"):
            if idx < len(tokens):
                orig_rel_str = tokens[idx].decode("utf-8", errors="surrogateescape")
                idx += 1

        if orig_rel_str is not None:
            orig_rel = Path(orig_rel_str)
            if not is_excluded_relpath(orig_rel):
                src_orig = repo / orig_rel
                dst_orig = worktree / orig_rel
                if not src_orig.exists() and not src_orig.is_symlink():
                    if dst_orig.is_symlink() or dst_orig.is_file():
                        dst_orig.unlink()
                        deleted += 1
                    elif dst_orig.is_dir():
                        shutil.rmtree(dst_orig)
                        deleted += 1

        rel = Path(rel_str)
        if is_excluded_relpath(rel):
            continue

        src = repo / rel
        dst = worktree / rel
        if not src.exists() and not src.is_symlink():
            if dst.is_symlink() or dst.is_file():
                dst.unlink()
                deleted += 1
            elif dst.is_dir():
                shutil.rmtree(dst)
                deleted += 1
        elif src.is_symlink():
            dst.parent.mkdir(parents=True, exist_ok=True)
            if dst.exists() or dst.is_symlink():
                if dst.is_dir() and not dst.is_symlink():
                    shutil.rmtree(dst)
                else:
                    dst.unlink()
            os.symlink(os.readlink(src), dst)
            copied += 1
        elif src.is_file():
            dst.parent.mkdir(parents=True, exist_ok=True)
            if dst.is_symlink():
                dst.unlink()
            shutil.copy2(src, dst)
            copied += 1

    return copied, deleted


def write_text_with_fresh_mtime(path: Path, content: str, prev_mtime_ns: int) -> int:
    """Write content and guarantee st_mtime_ns strictly advances so Cargo never skips rebuild."""
    path.write_text(content, encoding="utf-8")
    st = path.stat()
    mtime_ns = st.st_mtime_ns
    if mtime_ns <= prev_mtime_ns:
        mtime_ns = prev_mtime_ns + 1_000_000_000
        os.utime(path, ns=(st.st_atime_ns, mtime_ns))
    return mtime_ns


def select_mutants(pattern: str | None) -> list[Mutant]:
    if not pattern:
        return list(MUTANTS)
    try:
        rx = re.compile(pattern)
    except re.error as err:
        raise SystemExit(f"error: invalid --filter regex {pattern!r}: {err}")
    selected = [m for m in MUTANTS if rx.search(m.id) or rx.search(m.inv_id)]
    if not selected:
        raise SystemExit(f"error: --filter {pattern!r} matched 0 mutants")
    return selected


def check_patch_on_root(root: Path, mutant: Mutant) -> tuple[bool, int, str]:
    if mutant.old == mutant.new:
        return False, 0, "old == new (no-op mutation)"
    target = root / mutant.file
    if not target.is_file():
        return False, 0, f"target file missing: {mutant.file}"
    text = target.read_text(encoding="utf-8")
    count = text.count(mutant.old)
    if count != 1:
        return False, count, f"expected 1 occurrence of patch target, found {count}"
    return True, count, ""


def write_json_report(path: Path, payload: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")


def run_check_patches(
    repo: Path,
    selected: list[Mutant],
    json_path: Path | None,
) -> int:
    t0 = time.monotonic()
    results: list[dict[str, Any]] = []
    valid = 0
    patch_miss = 0

    for m in selected:
        mt0 = time.monotonic()
        ok, count, detail = check_patch_on_root(repo, m)
        elapsed = round(time.monotonic() - mt0, 4)
        if ok:
            valid += 1
            print(f"[PATCH_OK  ] {m.id:<8} {m.inv_id:<15} {m.file}", flush=True)
            entry: dict[str, Any] = {
                "id": m.id,
                "inv_id": m.inv_id,
                "file": m.file,
                "description": m.description,
                "status": "PATCH_OK",
                "occurrences": count,
                "elapsed_s": elapsed,
            }
        else:
            patch_miss += 1
            print(f"[PATCH_MISS] {m.id:<8} {m.inv_id:<15} {m.file}: {detail}", flush=True)
            entry = {
                "id": m.id,
                "inv_id": m.inv_id,
                "file": m.file,
                "description": m.description,
                "status": STATUS_PATCH_MISS,
                "occurrences": count,
                "detail": detail,
                "elapsed_s": elapsed,
            }
        results.append(entry)

    total_elapsed = round(time.monotonic() - t0, 3)
    print(
        f"\nPATCH CHECK: {valid}/{len(selected)} valid, {patch_miss} PATCH_MISS ({total_elapsed:.3f}s)",
        flush=True,
    )

    if json_path is not None:
        write_json_report(
            json_path,
            {
                "mode": "check-patches",
                "repo": str(repo),
                "summary": {
                    "total": len(selected),
                    "valid": valid,
                    "patch_miss": patch_miss,
                    "elapsed_s": total_elapsed,
                },
                "mutants": results,
            },
        )

    return 0 if patch_miss == 0 else 1


def create_worktree(repo: Path, dirty: bool) -> tuple[Path, Path]:
    tmp_root = Path(tempfile.mkdtemp(prefix="ballista-spec-mutants-"))
    wt_dir = tmp_root / "wt"
    proc = run_cmd(["git", "-C", str(repo), "worktree", "add", "--detach", str(wt_dir), "HEAD"])
    if proc.returncode != 0:
        shutil.rmtree(tmp_root, ignore_errors=True)
        raise RuntimeError(f"git worktree add failed:\n{proc.stderr or proc.stdout}")
    if dirty:
        copied, deleted = overlay_dirty_files(repo, wt_dir)
        print(
            f"[worktree] created {wt_dir} (--dirty overlay: {copied} copied, {deleted} deleted)",
            flush=True,
        )
    else:
        print(f"[worktree] created {wt_dir} (HEAD)", flush=True)
    return tmp_root, wt_dir


def cleanup_worktree(repo: Path, tmp_root: Path, wt_dir: Path) -> None:
    try:
        run_cmd(["git", "-C", str(repo), "worktree", "remove", "--force", str(wt_dir)])
    finally:
        shutil.rmtree(tmp_root, ignore_errors=True)
        run_cmd(["git", "-C", str(repo), "worktree", "prune"])


def run_build_and_test(
    manifest: Path,
    extra_args: list[str],
    target_dir: Path,
    *,
    cwd: Path,
) -> tuple[bool, bool, str]:
    """Run `--no-run` build then test execution.

    Returns `(build_ok, test_passed, error_tail)`.
    """
    env = make_cargo_env(target_dir)
    build_cmd = [
        "cargo",
        "test",
        "--no-run",
        "--offline",
        "--manifest-path",
        str(manifest),
        *extra_args,
    ]
    build_proc = run_cmd(build_cmd, cwd=cwd, env=env)
    if build_proc.returncode != 0:
        combined = (build_proc.stderr or "") + "\n" + (build_proc.stdout or "")
        return False, False, tail_lines(combined)

    test_cmd = [
        "cargo",
        "test",
        "--offline",
        "--manifest-path",
        str(manifest),
        *extra_args,
    ]
    test_proc = run_cmd(test_cmd, cwd=cwd, env=env)
    if test_proc.returncode != 0:
        combined = (test_proc.stdout or "") + "\n" + (test_proc.stderr or "")
        return True, False, tail_lines(combined)
    return True, True, ""


def run_kani_cbmc(
    wt_dir: Path,
    harnesses: tuple[str, ...],
    target_dir: Path,
) -> tuple[bool, bool, str]:
    """Run targeted `cargo kani` harnesses.

    Returns `(build_ok, killed, detail)`.
    """
    if not harnesses:
        return True, False, "no targeted Kani harnesses"

    env = make_cargo_env(target_dir)
    manifest = wt_dir / "kani" / "Cargo.toml"
    for harness in harnesses:
        cmd = [
            "cargo",
            "kani",
            "--manifest-path",
            str(manifest),
            "-p",
            "ballista-kani",
            "--harness",
            harness,
            "--output-format=terse",
        ]
        proc = run_cmd(cmd, cwd=wt_dir, env=env)
        if proc.returncode != 0:
            combined = (proc.stdout or "") + "\n" + (proc.stderr or "")
            if "VERIFICATION:- FAILED" in combined or "Failed Checks:" in combined:
                return True, True, f"CBMC killed via {harness}"
            if "error[E" in combined or "could not compile" in combined or "aborting due to" in combined:
                return False, False, tail_lines(combined)
            # Non-compile verification failure fallback.
            return True, True, f"CBMC exited {proc.returncode} on {harness}"
    return True, False, ""


def run_compile_only(
    repo: Path,
    selected: list[Mutant],
    dirty: bool,
    json_path: Path | None,
) -> int:
    """Verify every mutant patches cleanly and compiles in `common` and `programs/ballista`."""
    t0 = time.monotonic()
    tmp_root, wt_dir = create_worktree(repo, dirty)
    try:
        target_common = tmp_root / "target-common"
        target_ballista = tmp_root / "target-ballista"
        env_common = make_cargo_env(target_common)
        env_ballista = make_cargo_env(target_ballista)

        print("[baseline] warming ballista-common and ballista (spec-api) checks...", flush=True)
        for label, cmd, env in (
            (
                "common",
                ["cargo", "check", "--offline", "--manifest-path", str(wt_dir / "common" / "Cargo.toml")],
                env_common,
            ),
            (
                "ballista(spec-api)",
                [
                    "cargo",
                    "check",
                    "--offline",
                    "--manifest-path",
                    str(wt_dir / "programs" / "ballista" / "Cargo.toml"),
                    "--features",
                    "no-entrypoint,spec-api",
                ],
                env_ballista,
            ),
        ):
            p = run_cmd(cmd, cwd=wt_dir, env=env)
            if p.returncode != 0:
                print(f"[baseline] FAIL ({label}):\n{tail_lines(p.stderr or p.stdout)}", file=sys.stderr)
                return 1
        print("[baseline] PASS\n", flush=True)

        results: list[dict[str, Any]] = []
        ok_count = 0
        build_fail = 0
        patch_miss = 0
        last_mtime: dict[Path, int] = {}

        for m in selected:
            mt0 = time.monotonic()
            ok_patch, _, detail = check_patch_on_root(wt_dir, m)
            if not ok_patch:
                patch_miss += 1
                elapsed = round(time.monotonic() - mt0, 3)
                print(f"[PATCH_MISS] {m.id:<8} {m.inv_id:<15} ({elapsed:.2f}s) {detail}", flush=True)
                results.append(
                    {
                        "id": m.id,
                        "inv_id": m.inv_id,
                        "file": m.file,
                        "status": STATUS_PATCH_MISS,
                        "detail": detail,
                        "elapsed_s": elapsed,
                    }
                )
                continue

            target_file = wt_dir / m.file
            original = target_file.read_text(encoding="utf-8")
            prev_ns = last_mtime.get(target_file, target_file.stat().st_mtime_ns)
            try:
                prev_ns = write_text_with_fresh_mtime(
                    target_file, original.replace(m.old, m.new, 1), prev_ns
                )
                last_mtime[target_file] = prev_ns
                if m.file.startswith("common/"):
                    checks = [
                        (
                            "common",
                            [
                                "cargo",
                                "check",
                                "--offline",
                                "--manifest-path",
                                str(wt_dir / "common" / "Cargo.toml"),
                            ],
                            env_common,
                        ),
                        (
                            "ballista(spec-api)",
                            [
                                "cargo",
                                "check",
                                "--offline",
                                "--manifest-path",
                                str(wt_dir / "programs" / "ballista" / "Cargo.toml"),
                                "--features",
                                "no-entrypoint,spec-api",
                            ],
                            env_ballista,
                        ),
                    ]
                else:
                    checks = [
                        (
                            "ballista(spec-api)",
                            [
                                "cargo",
                                "check",
                                "--offline",
                                "--manifest-path",
                                str(wt_dir / "programs" / "ballista" / "Cargo.toml"),
                                "--features",
                                "no-entrypoint,spec-api",
                            ],
                            env_ballista,
                        ),
                    ]
                err_msg = ""
                compiled = True
                for label, cmd, env in checks:
                    p = run_cmd(cmd, cwd=wt_dir, env=env)
                    if p.returncode != 0:
                        compiled = False
                        err_msg = f"{label}:\n{tail_lines(p.stderr or p.stdout)}"
                        break
            finally:
                prev_ns = write_text_with_fresh_mtime(target_file, original, prev_ns)
                last_mtime[target_file] = prev_ns

            elapsed = round(time.monotonic() - mt0, 3)
            if compiled:
                ok_count += 1
                print(f"[BUILD_OK  ] {m.id:<8} {m.inv_id:<15} ({elapsed:.2f}s) {m.file}", flush=True)
                results.append(
                    {
                        "id": m.id,
                        "inv_id": m.inv_id,
                        "file": m.file,
                        "status": "BUILD_OK",
                        "elapsed_s": elapsed,
                    }
                )
            else:
                build_fail += 1
                print(f"[BUILD_FAIL] {m.id:<8} {m.inv_id:<15} ({elapsed:.2f}s)\n{err_msg}", flush=True)
                results.append(
                    {
                        "id": m.id,
                        "inv_id": m.inv_id,
                        "file": m.file,
                        "status": STATUS_BUILD_FAIL,
                        "detail": err_msg,
                        "elapsed_s": elapsed,
                    }
                )

        total_elapsed = round(time.monotonic() - t0, 2)
        print(
            f"\nCOMPILE CHECK: {ok_count}/{len(selected)} BUILD_OK, {build_fail} BUILD_FAIL, "
            f"{patch_miss} PATCH_MISS ({total_elapsed:.2f}s)",
            flush=True,
        )
        if json_path is not None:
            write_json_report(
                json_path,
                {
                    "mode": "check-compile",
                    "repo": str(repo),
                    "dirty": dirty,
                    "summary": {
                        "total": len(selected),
                        "build_ok": ok_count,
                        "build_fail": build_fail,
                        "patch_miss": patch_miss,
                        "elapsed_s": total_elapsed,
                    },
                    "mutants": results,
                },
            )
        return 0 if (build_fail == 0 and patch_miss == 0) else 1
    finally:
        cleanup_worktree(repo, tmp_root, wt_dir)


def run_mutation_sweep(
    repo: Path,
    selected: list[Mutant],
    *,
    dirty: bool,
    with_program_tests: bool,
    with_kani: bool,
    json_path: Path | None,
    filter_pattern: str | None,
) -> int:
    t0 = time.monotonic()
    tmp_root, wt_dir = create_worktree(repo, dirty)

    try:
        kani_manifest = wt_dir / "kani" / "Cargo.toml"
        certora_manifest = wt_dir / "certora" / "Cargo.toml"
        program_manifest = wt_dir / "programs" / "ballista" / "Cargo.toml"

        kani_target = tmp_root / "target-kani"
        certora_target = tmp_root / "target-certora"
        program_target = tmp_root / "target-program"
        cbmc_target = tmp_root / "target-cbmc"

        # ------------------------------------------------------------------
        # 1. Warm baseline build and assert all suites PASS unmutated first.
        # ------------------------------------------------------------------
        print("[baseline] building & running unmutated formal-spec suites...", flush=True)
        baseline_suites: list[tuple[str, Path, list[str], Path]] = [
            ("kani", kani_manifest, [], kani_target),
            ("certora-rt", certora_manifest, ["--features", "rt"], certora_target),
        ]
        if with_program_tests:
            baseline_suites.append(("program-lib", program_manifest, ["--lib"], program_target))

        for name, manifest, extra_args, target_dir in baseline_suites:
            bt0 = time.monotonic()
            build_ok, test_ok, err_tail = run_build_and_test(
                manifest, extra_args, target_dir, cwd=wt_dir
            )
            dt = time.monotonic() - bt0
            if not build_ok or not test_ok:
                kind = "BUILD_FAIL" if not build_ok else "TEST_FAIL"
                print(
                    f"[baseline] {name} {kind} ({dt:.2f}s):\n{err_tail}",
                    file=sys.stderr,
                    flush=True,
                )
                if json_path is not None:
                    write_json_report(
                        json_path,
                        {
                            "repo": str(repo),
                            "dirty": dirty,
                            "filter": filter_pattern,
                            "with_program_tests": with_program_tests,
                            "with_kani": with_kani,
                            "baseline_ok": False,
                            "baseline_error": f"{name} {kind}: {err_tail}",
                            "summary": {
                                "total": len(selected),
                                "killed": 0,
                                "survived": 0,
                                "build_fail": 0,
                                "patch_miss": 0,
                                "elapsed_s": round(time.monotonic() - t0, 2),
                            },
                            "mutants": [],
                        },
                    )
                return 1
            print(f"[baseline] {name:<12} PASS ({dt:.2f}s)", flush=True)

        print(f"\n[mutants ] running {len(selected)} security mutants...\n", flush=True)

        # ------------------------------------------------------------------
        # 2. Execute each mutant in isolation and immediately restore file.
        # ------------------------------------------------------------------
        entries: list[dict[str, Any]] = []
        counts = {
            STATUS_KILLED_KANI: 0,
            STATUS_KILLED_CERTORA_RT: 0,
            STATUS_KILLED_BOTH: 0,
            STATUS_SURVIVED: 0,
            STATUS_BUILD_FAIL: 0,
            STATUS_PATCH_MISS: 0,
        }
        last_mtime: dict[Path, int] = {}

        for idx, m in enumerate(selected, start=1):
            mt0 = time.monotonic()
            ok_patch, _, patch_detail = check_patch_on_root(wt_dir, m)
            if not ok_patch:
                elapsed = round(time.monotonic() - mt0, 2)
                counts[STATUS_PATCH_MISS] += 1
                print(
                    f"[{idx:02d}/{len(selected):02d}] {STATUS_PATCH_MISS:<17} "
                    f"{m.id:<8} {m.inv_id:<15} ({elapsed:5.2f}s) {patch_detail}",
                    flush=True,
                )
                entries.append(
                    {
                        "id": m.id,
                        "inv_id": m.inv_id,
                        "file": m.file,
                        "description": m.description,
                        "status": STATUS_PATCH_MISS,
                        "elapsed_s": elapsed,
                        "detail": patch_detail,
                    }
                )
                continue

            target_file = wt_dir / m.file
            original = target_file.read_text(encoding="utf-8")
            prev_ns = last_mtime.get(target_file, target_file.stat().st_mtime_ns)

            kani_build_ok = True
            kani_killed = False
            certora_build_ok = True
            certora_killed = False
            prog_build_ok = True
            prog_killed: bool | None = None
            cbmc_build_ok = True
            cbmc_killed: bool | None = None
            build_errors: list[str] = []

            try:
                prev_ns = write_text_with_fresh_mtime(
                    target_file, original.replace(m.old, m.new, 1), prev_ns
                )
                last_mtime[target_file] = prev_ns

                # Oracle 1: Kani offline mirror tests.
                kani_build_ok, kani_passed, kani_tail = run_build_and_test(
                    kani_manifest, [], kani_target, cwd=wt_dir
                )
                if not kani_build_ok:
                    build_errors.append(f"kani:\n{kani_tail}")
                else:
                    kani_killed = not kani_passed

                # Oracle 2: Certora RT tests.
                certora_build_ok, certora_passed, certora_tail = run_build_and_test(
                    certora_manifest, ["--features", "rt"], certora_target, cwd=wt_dir
                )
                if not certora_build_ok:
                    build_errors.append(f"certora-rt:\n{certora_tail}")
                else:
                    certora_killed = not certora_passed

                # Optional Oracle 3: programs/ballista --lib unit tests.
                if with_program_tests:
                    prog_build_ok, prog_passed, prog_tail = run_build_and_test(
                        program_manifest, ["--lib"], program_target, cwd=wt_dir
                    )
                    if not prog_build_ok:
                        build_errors.append(f"program-lib:\n{prog_tail}")
                    else:
                        prog_killed = not prog_passed

                # Optional Oracle 4: targeted CBMC harnesses (`cargo kani`).
                if with_kani:
                    cbmc_build_ok, cbmc_hit, cbmc_tail = run_kani_cbmc(
                        wt_dir, m.kani_harnesses, cbmc_target
                    )
                    if not cbmc_build_ok:
                        build_errors.append(f"cargo-kani:\n{cbmc_tail}")
                    else:
                        cbmc_killed = cbmc_hit
                        if cbmc_hit:
                            kani_killed = True
            finally:
                prev_ns = write_text_with_fresh_mtime(target_file, original, prev_ns)
                last_mtime[target_file] = prev_ns

            elapsed = round(time.monotonic() - mt0, 2)
            any_build_fail = not (
                kani_build_ok and certora_build_ok and prog_build_ok and cbmc_build_ok
            )
            if any_build_fail:
                status = STATUS_BUILD_FAIL
            elif kani_killed and certora_killed:
                status = STATUS_KILLED_BOTH
            elif kani_killed:
                status = STATUS_KILLED_KANI
            elif certora_killed:
                status = STATUS_KILLED_CERTORA_RT
            else:
                status = STATUS_SURVIVED

            counts[status] += 1
            extra_tag = ""
            if prog_killed is not None:
                extra_tag += f" [prog={'KILL' if prog_killed else 'PASS'}]"
            if cbmc_killed is not None:
                extra_tag += f" [cbmc={'KILL' if cbmc_killed else 'PASS'}]"
            print(
                f"[{idx:02d}/{len(selected):02d}] {status:<17} "
                f"{m.id:<8} {m.inv_id:<15} ({elapsed:5.2f}s) {m.file}{extra_tag}",
                flush=True,
            )
            if build_errors:
                print("\n".join(build_errors), file=sys.stderr, flush=True)

            entry: dict[str, Any] = {
                "id": m.id,
                "inv_id": m.inv_id,
                "file": m.file,
                "description": m.description,
                "status": status,
                "elapsed_s": elapsed,
            }
            if with_program_tests:
                entry["program_tests_killed"] = prog_killed
            if with_kani:
                entry["kani_cbmc_killed"] = cbmc_killed
            if build_errors:
                entry["detail"] = "\n".join(build_errors)
            entries.append(entry)

        total_elapsed = round(time.monotonic() - t0, 2)
        killed_total = (
            counts[STATUS_KILLED_KANI]
            + counts[STATUS_KILLED_CERTORA_RT]
            + counts[STATUS_KILLED_BOTH]
        )

        print(
            f"\nSUMMARY: {killed_total}/{len(selected)} KILLED "
            f"(both={counts[STATUS_KILLED_BOTH]}, "
            f"kani={counts[STATUS_KILLED_KANI]}, "
            f"certora_rt={counts[STATUS_KILLED_CERTORA_RT]}), "
            f"{counts[STATUS_SURVIVED]} SURVIVED, "
            f"{counts[STATUS_PATCH_MISS]} PATCH_MISS, "
            f"{counts[STATUS_BUILD_FAIL]} BUILD_FAIL "
            f"({total_elapsed:.2f}s)",
            flush=True,
        )

        failures = [e for e in entries if e["status"] not in KILLED_STATUSES]
        if failures:
            print("\nNON-KILLED MUTANTS:", flush=True)
            for f in failures:
                print(
                    f"  - {f['id']} ({f['inv_id']}): {f['status']} [{f['file']}] — {f['description']}",
                    flush=True,
                )

        if json_path is not None:
            write_json_report(
                json_path,
                {
                    "repo": str(repo),
                    "dirty": dirty,
                    "filter": filter_pattern,
                    "with_program_tests": with_program_tests,
                    "with_kani": with_kani,
                    "baseline_ok": True,
                    "summary": {
                        "total": len(selected),
                        "killed": killed_total,
                        "killed_both": counts[STATUS_KILLED_BOTH],
                        "killed_kani": counts[STATUS_KILLED_KANI],
                        "killed_certora_rt": counts[STATUS_KILLED_CERTORA_RT],
                        "survived": counts[STATUS_SURVIVED],
                        "build_fail": counts[STATUS_BUILD_FAIL],
                        "patch_miss": counts[STATUS_PATCH_MISS],
                        "elapsed_s": total_elapsed,
                    },
                    "mutants": entries,
                },
            )
            print(f"[report  ] wrote {json_path}", flush=True)

        passed = (
            counts[STATUS_SURVIVED] == 0
            and counts[STATUS_PATCH_MISS] == 0
            and counts[STATUS_BUILD_FAIL] == 0
        )
        return 0 if passed else 1
    finally:
        cleanup_worktree(repo, tmp_root, wt_dir)


def parse_args(argv: list[str]) -> argparse.Namespace:
    default_repo = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(
        description=(
            "Run Ballista's 38 formal-spec security mutants in a throwaway git worktree "
            "against offline Kani mirrors and Certora RT specs."
        ),
    )
    parser.add_argument(
        "--repo",
        type=Path,
        default=default_repo,
        help=f"Path to Ballista git repository (default: {default_repo})",
    )
    parser.add_argument(
        "--dirty",
        action="store_true",
        help="Overlay uncommitted modified/untracked/deleted repo files onto the throwaway worktree.",
    )
    parser.add_argument(
        "--check-patches",
        action="store_true",
        help="Fast (<1s) validation that every mutant matches exactly once in its target file.",
    )
    parser.add_argument(
        "--check-compile",
        action="store_true",
        help="Verify every mutant compiles cleanly in common and programs/ballista (spec-api) inside a throwaway worktree.",
    )
    parser.add_argument(
        "--list",
        action="store_true",
        help="List all selected mutants and exit.",
    )
    parser.add_argument(
        "--filter",
        type=str,
        default=None,
        metavar="REGEX",
        help="Filter mutants by regex matching mutant ID (e.g. CUST-0[1-3]) or INV-* ID.",
    )
    parser.add_argument(
        "--with-program-tests",
        action="store_true",
        help="Also build and run `cargo test --offline --manifest-path <wt>/programs/ballista/Cargo.toml --lib`.",
    )
    parser.add_argument(
        "--with-kani",
        action="store_true",
        help="Also run targeted per-mutant `cargo kani` CBMC harnesses (requires initialized ~/.kani).",
    )
    parser.add_argument(
        "--json",
        type=Path,
        default=None,
        metavar="PATH",
        help="Write structured JSON report to PATH.",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    # Ensure SIGTERM triggers finally cleanup cleanly.
    def _handle_sigterm(_signum: int, _frame: Any) -> None:
        raise KeyboardInterrupt("terminated by SIGTERM")

    signal.signal(signal.SIGTERM, _handle_sigterm)

    args = parse_args(sys.argv[1:] if argv is None else argv)
    repo = args.repo.resolve()
    selected = select_mutants(args.filter)

    if args.list:
        for m in selected:
            print(f"{m.id:<8} {m.inv_id:<15} {m.file:<44} {m.description}")
        print(f"\nTotal: {len(selected)} mutants")
        return 0

    if args.check_patches:
        return run_check_patches(repo, selected, args.json)

    if args.check_compile:
        return run_compile_only(repo, selected, args.dirty, args.json)

    return run_mutation_sweep(
        repo,
        selected,
        dirty=args.dirty,
        with_program_tests=args.with_program_tests,
        with_kani=args.with_kani,
        json_path=args.json,
        filter_pattern=args.filter,
    )


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        print("\nInterrupted; throwaway worktree cleaned up.", file=sys.stderr)
        sys.exit(130)
