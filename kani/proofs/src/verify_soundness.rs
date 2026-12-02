//! Bounded `ProgramView::verify` => `RefRegs` execution soundness Kani harnesses
//! (`INV-VERIFY-02..08`).
//!
//! Constructs `ProgramView` directly over fixed stack arrays (zero `zerocopy` byte-reparse
//! overhead, single `view.verify(...)` call per harness) so CBMC symex focuses 100% on
//! `ProgramView::verify` and `RefRegs` execution. Proves definite initialization, 4-bank type
//! safety, WC-CU bounding, `IF`/`ELSE` intersection merge, `CAP_NO_CLOCK_BRANCH` taint
//! propagation, loop carry/scratch isolation, CPI expansion bounds, and the 6-bit
//! `CAP_VAULT_ELIGIBLE` Strict Vault Gate.

use ballista_common::kernel::static_instruction_cu_bytes;
use ballista_common::template::*;

use crate::cover;
use crate::ref_interp::{
    ref_exec_alu128_linear, ref_exec_alu64_linear, ref_exec_cmp64, ref_exec_select, RefError,
    RefRegs,
};
use crate::sym::{any_bool, any_range};

#[inline(always)]
const fn pack_r3_bytes_small(op: u8, dst: u8, a: u8, b: u8, sub: u8) -> [u8; 4] {
    // Caller guarantees `b < 16`, so `(b >> 4) == 0` and byte 3 depends solely on `sub`,
    // allowing CBMC to constant-fold `instruction_word_len_bytes` whenever `sub` is constant.
    [
        op,
        (dst & 0x3F) | ((a & 0x03) << 6),
        ((a >> 2) & 0x0F) | ((b & 0x0F) << 4),
        (sub & 0x3F) << 2,
    ]
}

#[inline(always)]
fn assert_no_verifier_escape(err: RefError) {
    assert_ne!(err, RefError::InvalidRegister);
    assert_ne!(err, RefError::UninitializedRegister);
    assert_ne!(err, RefError::TypeMismatch);
    assert_ne!(err, RefError::InvalidTemplateProgram);
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn verify_straight_line_const_alu64<const F1_0: u8, const SUB1: u8>(
    dst0: u8,
    dst1: u8,
    a1: u8,
    b1: u8,
    dst2: u8,
    a2: u8,
    b2: u8,
    c2: u8,
) {
    const CONST0_VAL: u64 = 3;
    let code_le = [
        [OP_CONST, F1_0, dst0, 0],
        pack_r3_bytes_small(OP_ALU_64, dst1, a1, b1, SUB1),
        [OP_SELECT, BANK_W64, dst2, a2],
        [b2, c2, 0, 0],
    ];
    let consts = [ConstU64::new(CONST0_VAL)];
    let hdr = ProgramHeader::new(
        0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 4, 0, 0, 0,
    )
    .expect("header fits");
    let view = ProgramView {
        header: &hdr,
        accounts: &[],
        inputs: &[],
        consts_u64: &consts,
        code: &code_le,
        cpis: &[],
        cpi_accounts: &[],
        data_segments: &[],
        pubkeys: &[],
        blob: &[],
    };
    let verified = view.verify_no_callee_hash(&BALLISTA_PROGRAM_ADDRESS, 0);
    if let Ok(manifest) = verified {
        let mut regs = RefRegs::<4, 1, 1, 1>::new();
        let mut executed_cu = 0u32;
        let ty0 = if F1_0 == CONST_U64 {
            RegType::U64
        } else {
            RegType::I64
        };
        match regs.set_w64(dst0, ty0, CONST0_VAL) {
            Ok(()) => executed_cu += static_instruction_cu_bytes(OP_CONST, F1_0, 0, 0),
            Err(err) => {
                assert_no_verifier_escape(err);
                return;
            }
        }
        match ref_exec_alu64_linear(dst1, a1, b1, SUB1, 0, &mut regs) {
            Ok(()) => executed_cu += static_instruction_cu_bytes(OP_ALU_64, 0, SUB1 << 2, 0),
            Err(err) => {
                assert_no_verifier_escape(err);
                return;
            }
        }
        match ref_exec_select(BANK_W64, dst2, a2, b2, c2, &mut regs) {
            Ok(()) => executed_cu += static_instruction_cu_bytes(OP_SELECT, BANK_W64, 0, 0),
            Err(err) => {
                assert_no_verifier_escape(err);
                return;
            }
        }
        assert!(executed_cu <= manifest.worst_case_vm_cu());
        cover!(true, "verified straight-line ALU64/SELECT program executes safely");
    } else {
        cover!(
            matches!(verified, Err(TemplateError::RegisterNotInitialized(_))),
            "uninitialized register read rejected by verifier"
        );
        cover!(
            matches!(verified, Err(TemplateError::TypeMismatch)),
            "type mismatch rejected by verifier"
        );
    }
}

/// Harness 1a (`INV-VERIFY-02`, `INV-VERIFY-05`, `INV-VERIFY-08`):
/// For 3-instruction straight-line `[OP_CONST(U64|I64), OP_ALU_64(ADD_U64|BOOL_AND), OP_SELECT]`
/// programs with symbolic register indices (`dst0 ∈ 0..=4`, `dst1/a1/b1/dst2/a2/b2/c2 ∈ 0..=3`),
/// proves `ProgramView::verify() == Ok(m)` guarantees `RefRegs` execution never hits uninitialized
/// reads, type mismatches, or OOB registers, and obeys `executed_cu <= worst_case_vm_cu`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(8))]
pub fn proof_verify_straight_line_def_init_and_type_safety() {
    let dst0 = any_range(0, 4) as u8; // includes 4 (OOB for regs_w64 = 4)
    let dst1 = any_range(0, 3) as u8;
    let a1 = any_range(0, 3) as u8;
    let b1 = any_range(0, 3) as u8;
    let dst2 = any_range(0, 3) as u8;
    let a2 = any_range(0, 3) as u8;
    let b2 = any_range(0, 3) as u8;
    let c2 = any_range(0, 3) as u8;

    match any_range(0, 3) {
        0 => verify_straight_line_const_alu64::<CONST_U64, ALU64_ADD_U64>(
            dst0, dst1, a1, b1, dst2, a2, b2, c2,
        ),
        1 => verify_straight_line_const_alu64::<CONST_U64, ALU64_BOOL_AND>(
            dst0, dst1, a1, b1, dst2, a2, b2, c2,
        ),
        2 => verify_straight_line_const_alu64::<CONST_I64, ALU64_ADD_U64>(
            dst0, dst1, a1, b1, dst2, a2, b2, c2,
        ),
        _ => verify_straight_line_const_alu64::<CONST_I64, ALU64_BOOL_AND>(
            dst0, dst1, a1, b1, dst2, a2, b2, c2,
        ),
    }
}

/// Harness 1b (`INV-VERIFY-02`, `INV-VERIFY-05`, `INV-VERIFY-08`):
/// Cross-bank `[OP_CLOCK, OP_ALU_128(CAST_U64_TO_U128), OP_CMP_64(CMP_EQ)]` straight-line
/// soundness proving 64-to-128-bit bank typing, definite initialization, and WC-CU bounding.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(8))]
pub fn proof_verify_straight_line_clock_alu128_and_cmp64() {
    let dst0 = any_range(0, 4) as u8; // includes 4 (OOB for regs_w64 = 4)
    let dst1 = any_range(0, 1) as u8;
    let a1 = any_range(0, 3) as u8;
    let dst2 = any_range(0, 3) as u8;
    let a2 = any_range(0, 3) as u8;
    let b2 = any_range(0, 3) as u8;

    let code_le = [
        [OP_CLOCK, CLOCK_SLOT, dst0, 0],
        pack_r3_bytes_small(OP_ALU_128, dst1, a1, 0, ALU128_CAST_U64_TO_U128),
        pack_r3_bytes_small(OP_CMP_64, dst2, a2, b2, CMP_EQ),
    ];
    let hdr = ProgramHeader::new(
        0, 0, 0, 0, 0, 0, 0, 0, 4, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0,
    )
    .expect("header fits");
    let view = ProgramView {
        header: &hdr,
        accounts: &[],
        inputs: &[],
        consts_u64: &[],
        code: &code_le,
        cpis: &[],
        cpi_accounts: &[],
        data_segments: &[],
        pubkeys: &[],
        blob: &[],
    };
    let verified = view.verify_no_callee_hash(&BALLISTA_PROGRAM_ADDRESS, 0);
    if let Ok(manifest) = verified {
        let mut regs = RefRegs::<4, 2, 1, 1>::new();
        let mut executed_cu = 0u32;
        match regs.set_w64(dst0, RegType::U64, 5) {
            Ok(()) => executed_cu += static_instruction_cu_bytes(OP_CLOCK, CLOCK_SLOT, 0, 0),
            Err(err) => {
                assert_no_verifier_escape(err);
                return;
            }
        }
        match ref_exec_alu128_linear(dst1, a1, 0, ALU128_CAST_U64_TO_U128, 0, &mut regs) {
            Ok(()) => {
                executed_cu +=
                    static_instruction_cu_bytes(OP_ALU_128, 0, ALU128_CAST_U64_TO_U128 << 2, 0);
            }
            Err(err) => {
                assert_no_verifier_escape(err);
                return;
            }
        }
        match ref_exec_cmp64(dst2, a2, b2, CMP_EQ, 0, &mut regs) {
            Ok(()) => executed_cu += static_instruction_cu_bytes(OP_CMP_64, 0, CMP_EQ << 2, 0),
            Err(err) => {
                assert_no_verifier_escape(err);
                return;
            }
        }
        assert!(executed_cu <= manifest.worst_case_vm_cu());
        cover!(true, "verified cross-bank CLOCK/ALU128/CMP64 program executes safely");
    } else {
        cover!(
            matches!(verified, Err(TemplateError::RegisterNotInitialized(_))),
            "uninitialized cross-bank read rejected by verifier"
        );
    }
}

#[inline(always)]
fn verify_branch_const_ops<const CLOCK: bool, const HAS_ELSE: bool>(
    then_dst: u8,
    else_dst: u8,
    trailing_src: u8,
) {
    #[inline(always)]
    fn check_dyn_branch(cond: bool, then_dst: u8, else_dst: u8, trailing_src: u8) {
        let mut regs = RefRegs::<4, 1, 1, 1>::new();
        regs.set_w64(0, RegType::U64, 7).unwrap();
        regs.set_w64(1, RegType::Bool, u64::from(cond)).unwrap();
        if cond {
            regs.set_w64(then_dst, RegType::Bool, 1).unwrap();
        } else {
            regs.set_w64(else_dst, RegType::Bool, 0).unwrap();
        }
        assert!(regs.get_w64(trailing_src, RegType::Bool).is_ok());
    }

    let w0: [u8; 4] = if CLOCK {
        [OP_CLOCK, CLOCK_SLOT, 0, 0]
    } else {
        [OP_CONST, CONST_U64, 0, 0]
    };
    let w1_le = pack_r3_bytes_small(OP_ALU_64, 0, 0, 0, ALU64_ADD_U64);
    let w2_le = pack_r3_bytes_small(OP_CMP_64, 1, 0, 0, CMP_EQ);

    let code_9 = [
        w0,
        w1_le,
        w2_le,
        [OP_IF, 1, 3, 0],
        [OP_CONST, CONST_BOOL, then_dst, 1],
        [OP_ELSE, 0, 3, 0],
        [OP_CONST, CONST_BOOL, else_dst, 0],
        [OP_ENDIF, 0, 0, 0],
        [OP_REQUIRE, trailing_src, 0, 0],
    ];
    let code_7 = [
        w0,
        w1_le,
        w2_le,
        [OP_IF, 1, 3, 0],
        [OP_CONST, CONST_BOOL, then_dst, 1],
        [OP_ENDIF, 0, 0, 0],
        [OP_REQUIRE, trailing_src, 0, 0],
    ];

    let consts = [ConstU64::new(7)];
    let hdr = ProgramHeader::new(
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        4,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        u8::from(!CLOCK),
        0,
        0,
        if HAS_ELSE { 9 } else { 7 },
        0,
        0,
        0,
    )
    .expect("header fits");
    let view = ProgramView {
        header: &hdr,
        accounts: &[],
        inputs: &[],
        consts_u64: if CLOCK { &[] } else { &consts },
        code: if HAS_ELSE { &code_9 } else { &code_7 },
        cpis: &[],
        cpi_accounts: &[],
        data_segments: &[],
        pubkeys: &[],
        blob: &[],
    };

    let verified = view.verify_no_callee_hash(&BALLISTA_PROGRAM_ADDRESS, 0);

    let expected_init_ok = HAS_ELSE && then_dst == trailing_src && else_dst == trailing_src;
    assert_eq!(verified.is_ok(), expected_init_ok);

    if let Ok(manifest) = verified {
        assert_eq!((manifest.cap_flags() & CAP_NO_CLOCK_BRANCH) == 0, CLOCK);
        assert_eq!((manifest.cap_flags() & CAP_NO_CLOCK) == 0, CLOCK);
        check_dyn_branch(true, then_dst, else_dst, trailing_src);
        check_dyn_branch(false, then_dst, else_dst, trailing_src);
        cover!(CLOCK, "clock-tainted IF branch clears CAP_NO_CLOCK_BRANCH");
        cover!(!CLOCK, "pure IF/ELSE merge preserves CAP_NO_CLOCK_BRANCH");
    } else {
        assert_eq!(verified, Err(TemplateError::RegisterNotInitialized(trailing_src)));
        cover!(
            HAS_ELSE && then_dst != else_dst,
            "one-sided IF/ELSE init rejected by intersection merge"
        );
        cover!(!HAS_ELSE, "IF-without-ELSE init rejected by intersection merge");
    }
}

/// Harness 2 (`INV-VERIFY-04`, `INV-VERIFY-06`):
/// Proves structured `IF`/`ELSE`/`ENDIF` register merge uses strict intersection (never union) and
/// `CAP_NO_CLOCK_BRANCH` clears whenever the branch condition transitively depends on `OP_CLOCK`.
/// Each of the 4 `(CLOCK, HAS_ELSE)` arms has compile-time constant opcode bytes so CBMC never
/// symexes unreachable recursive opcodes.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(16))]
pub fn proof_verify_if_else_merge_and_clock_taint_soundness() {
    let then_dst = any_range(2, 3) as u8;
    let else_dst = any_range(2, 3) as u8;
    let trailing_src = any_range(2, 3) as u8;

    match (any_bool(), any_bool()) {
        (false, false) => verify_branch_const_ops::<false, false>(then_dst, else_dst, trailing_src),
        (false, true) => verify_branch_const_ops::<false, true>(then_dst, else_dst, trailing_src),
        (true, false) => verify_branch_const_ops::<true, false>(then_dst, else_dst, trailing_src),
        (true, true) => verify_branch_const_ops::<true, true>(then_dst, else_dst, trailing_src),
    }
}

#[inline(always)]
fn verify_repeat_carry_const_ops<const READ_SCRATCH: bool>(
    max_iters: u8,
    pre_init_carried: bool,
    template_immutable: bool,
) {
    let consts_arr = [ConstU64::new(1)];
    let alu_le = pack_r3_bytes_small(OP_ALU_64, 1, 1, 0, ALU64_ADD_U64);
    let code_le = [
        [OP_CONST, CONST_U64, 0, 0],
        [OP_CONST, CONST_U64, if pre_init_carried { 1 } else { 2 }, 0],
        [OP_REPEAT, 0, max_iters, 0],
        [2, 0, 0, 0],
        [OP_CONST, CONST_BOOL, 3, 1],
        alu_le,
        if READ_SCRATCH {
            [OP_REQUIRE, 3, 0, 0]
        } else {
            [OP_CONST, CONST_BOOL, 2, 1]
        },
    ];
    let hdr = ProgramHeader::new(
        0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 7, 0, 0, 0,
    )
    .expect("header fits");
    let view = ProgramView {
        header: &hdr,
        accounts: &[],
        inputs: &[],
        consts_u64: &consts_arr,
        code: &code_le,
        cpis: &[],
        cpi_accounts: &[],
        data_segments: &[],
        pubkeys: &[],
        blob: &[],
    };
    let template_flags = if template_immutable {
        TEMPLATE_FLAG_IMMUTABLE
    } else {
        0
    };
    let verified = view.verify_no_callee_hash(&BALLISTA_PROGRAM_ADDRESS, template_flags);

    if !pre_init_carried {
        assert_eq!(verified, Err(TemplateError::RegisterNotInitialized(1)));
        cover!(true, "uninitialized carried register inside loop rejected");
    } else if READ_SCRATCH {
        assert_eq!(verified, Err(TemplateError::RegisterNotInitialized(3)));
        cover!(true, "post-loop read of loop-local scratch register rejected");
    } else {
        let manifest = verified.expect("valid carry-preserving loop verifies");
        assert_eq!((manifest.cap_flags() & CAP_VAULT_ELIGIBLE) != 0, template_immutable);
        assert_eq!(manifest.max_expanded_cpis, 0);
    }
}

#[inline(always)]
fn verify_repeat_vault_gate_const_ops<
    const CLOCK_COUNT: bool,
    const USE_GROUP: bool,
    const PIN_PROGRAM: bool,
>(
    max_iters: u8,
    template_immutable: bool,
    self_reentry: bool,
    guard_group: bool,
) {
    let w0: [u8; 4] = if CLOCK_COUNT {
        [OP_CLOCK, CLOCK_SLOT, 0, 0]
    } else {
        [OP_CONST, CONST_U64, 0, 0]
    };
    let w1: [u8; 4] = [OP_CONST, CONST_U64, 1, 0];
    let w_tail: [u8; 4] = [OP_CONST, CONST_BOOL, 2, 1];
    let alu_le = pack_r3_bytes_small(OP_ALU_64, 1, 1, 0, ALU64_ADD_U64);

    let ext_program = [0x55u8; 32];
    let pubkeys_arr = [PubkeyRecord {
        bytes: if self_reentry {
            BALLISTA_PROGRAM_ADDRESS
        } else {
            ext_program
        },
    }];
    let accounts_arr = [
        AccountConstraint {
            flags: ACCOUNT_EXECUTABLE,
            address_index: if PIN_PROGRAM { 0 } else { NO_INDEX },
            owner_a_index: NO_INDEX,
            owner_b_index: NO_INDEX,
            min_data_len_le: [0; 4],
            disc_offset_le: [0; 2],
            disc_blob_offset_le: [0; 2],
            disc_len: 0,
            reserved: [0; 3],
        },
        AccountConstraint {
            flags: ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
            address_index: NO_INDEX,
            owner_a_index: NO_INDEX,
            owner_b_index: NO_INDEX,
            min_data_len_le: [0; 4],
            disc_offset_le: [0; 2],
            disc_blob_offset_le: [0; 2],
            disc_len: 0,
            reserved: [0; 3],
        },
    ];
    let cpis_arr = [CpiDescriptor {
        program_account: 0,
        account_group: if USE_GROUP { 0 } else { NO_INDEX },
        account_start_le: [0; 2],
        account_len: 1,
        segment_len: 0,
        segment_start_le: [0; 2],
        max_data_len_le: [0; 2],
        reserved: [0; 2],
    }];
    let cpi_accts_arr = [CpiAccountRecord {
        account: 1,
        flags: ACCOUNT_VAULT_SIGNER,
    }];
    let consts_arr = [ConstU64::new(1)];

    let g_flags = if guard_group {
        0
    } else {
        GUARD_FLAG_ALLOW_SIGNER_WRITABLE
    };
    let code_11 = [
        w0,
        w1,
        [OP_GUARD_SIGNER_GROUP, g_flags, 0, 1],
        [0, 0, 0, 0],
        [0, 0, 0, 0],
        [OP_REPEAT, 0, max_iters, 0],
        [3, 0, 0, 0],
        [OP_CONST, CONST_BOOL, 3, 1],
        alu_le,
        [OP_INVOKE_VAULT_SIGNED, 0, NO_INDEX, 0],
        w_tail,
    ];
    let code_8 = [
        w0,
        w1,
        [OP_REPEAT, 0, max_iters, 0],
        [3, 0, 0, 0],
        [OP_CONST, CONST_BOOL, 3, 1],
        alu_le,
        [OP_INVOKE_VAULT_SIGNED, 0, NO_INDEX, 0],
        w_tail,
    ];

    let hdr = ProgramHeader::new(
        0,
        2,
        0,
        0,
        0,
        0,
        0,
        u8::from(USE_GROUP),
        4,
        0,
        0,
        0,
        2,
        0,
        0,
        0,
        1,
        1,
        u8::from(PIN_PROGRAM),
        if USE_GROUP { 11 } else { 8 },
        1,
        0,
        0,
    )
    .expect("header fits");
    let view = ProgramView {
        header: &hdr,
        accounts: &accounts_arr,
        inputs: &[],
        consts_u64: &consts_arr,
        code: if USE_GROUP { &code_11 } else { &code_8 },
        cpis: &cpis_arr,
        cpi_accounts: &cpi_accts_arr,
        data_segments: &[],
        pubkeys: if PIN_PROGRAM { &pubkeys_arr } else { &[] },
        blob: &[],
    };

    let template_flags = if template_immutable {
        TEMPLATE_FLAG_IMMUTABLE
    } else {
        0
    };
    let verified = view.verify_no_callee_hash(&BALLISTA_PROGRAM_ADDRESS, template_flags);

    let all_six_ok = template_immutable
        && PIN_PROGRAM
        && !self_reentry
        && !CLOCK_COUNT
        && (!USE_GROUP || guard_group);

    if !all_six_ok {
        match verified {
            Err(TemplateError::VaultPolicyNotEligible(missing)) => {
                assert_ne!(missing, 0);
                if !template_immutable {
                    assert_ne!(missing as u32 & CAP_IMMUTABLE, 0);
                }
                if !PIN_PROGRAM {
                    assert_ne!(missing as u32 & CAP_ALL_PROGRAMS_PINNED, 0);
                }
                if !PIN_PROGRAM || self_reentry {
                    assert_ne!(missing as u32 & CAP_NO_SELF_REENTRY, 0);
                }
                if CLOCK_COUNT {
                    assert_ne!(missing as u32 & CAP_NO_CLOCK_BRANCH, 0);
                }
                if USE_GROUP && !guard_group {
                    assert_ne!(missing as u32 & CAP_NO_UNSCANNED_GROUPS, 0);
                }
                cover!(true, "ineligible vault template rejected with exact missing_mask");
            }
            other => panic!("expected VaultPolicyNotEligible, got {other:?}"),
        }
        return;
    }

    let manifest = verified.expect("eligible vault loop template verifies");
    let caps = manifest.cap_flags();
    assert_ne!(caps & CAP_VAULT_ELIGIBLE, 0);
    assert_eq!(
        caps & CAP_VAULT_ELIGIBLE_REQUIREMENTS,
        CAP_VAULT_ELIGIBLE_REQUIREMENTS
    );

    let dyn_iters = any_range(0, max_iters as usize);
    assert!(dyn_iters <= manifest.max_expanded_cpis as usize);
    assert_eq!(manifest.max_expanded_cpis as usize, max_iters as usize);

    cover!(true, "strictly vault-eligible loop template verified");
}

/// Harness 3a (`INV-VERIFY-03`, `INV-VERIFY-07`):
/// Proves `OP_REPEAT` carry pre-initialization and post-loop loop-local scratch isolation.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(16))]
pub fn proof_verify_repeat_carry_and_scratch_isolation() {
    let max_iters = any_range(1, 4) as u8;
    let template_immutable = any_bool();
    if any_bool() {
        verify_repeat_carry_const_ops::<false>(max_iters, any_bool(), template_immutable);
    } else {
        verify_repeat_carry_const_ops::<true>(max_iters, any_bool(), template_immutable);
    }
}

/// Harness 3b (`INV-VERIFY-05`, `INV-VERIFY-07`):
/// Proves `OP_REPEAT` `max_expanded_cpis` upper bound and the Strict Vault Gate (`CAP_IMMUTABLE`,
/// `CAP_ALL_PROGRAMS_PINNED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`) for non-grouped CPIs.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(36))]
pub fn proof_verify_repeat_loop_and_vault_eligible_gate() {
    let max_iters = any_range(1, 4) as u8;
    let template_immutable = any_bool();

    match any_range(0, 3) {
        0 => verify_repeat_vault_gate_const_ops::<false, false, false>(
            max_iters,
            template_immutable,
            false,
            true,
        ),
        1 => verify_repeat_vault_gate_const_ops::<false, false, true>(
            max_iters,
            template_immutable,
            any_bool(),
            true,
        ),
        2 => verify_repeat_vault_gate_const_ops::<true, false, false>(
            max_iters,
            template_immutable,
            false,
            true,
        ),
        _ => verify_repeat_vault_gate_const_ops::<true, false, true>(
            max_iters,
            template_immutable,
            any_bool(),
            true,
        ),
    }
}

/// Harness 3c (`INV-VERIFY-05`, `INV-VERIFY-07`):
/// Proves the Strict Vault Gate's `CAP_NO_UNSCANNED_GROUPS` (`OP_GUARD_SIGNER_GROUP` without
/// `GUARD_FLAG_ALLOW_SIGNER_WRITABLE`) alongside immutability, pinning, self-reentry, and clock
/// taint on grouped vault-signed CPIs inside `OP_REPEAT`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(36))]
pub fn proof_verify_repeat_vault_guard_group_gate() {
    let max_iters = any_range(1, 4) as u8;
    let template_immutable = any_bool();
    let guard_group = any_bool();

    match any_range(0, 3) {
        0 => verify_repeat_vault_gate_const_ops::<false, true, false>(
            max_iters,
            template_immutable,
            false,
            guard_group,
        ),
        1 => verify_repeat_vault_gate_const_ops::<false, true, true>(
            max_iters,
            template_immutable,
            any_bool(),
            guard_group,
        ),
        2 => verify_repeat_vault_gate_const_ops::<true, true, false>(
            max_iters,
            template_immutable,
            false,
            guard_group,
        ),
        _ => verify_repeat_vault_gate_const_ops::<true, true, true>(
            max_iters,
            template_immutable,
            any_bool(),
            guard_group,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sym;

    /// Stack payload builder retained exclusively for deterministic unit tests.
    struct StackPayload<const N: usize> {
        buf: [u8; N],
        len: usize,
    }

    impl<const N: usize> StackPayload<N> {
        #[allow(clippy::too_many_arguments)]
        fn encode(
            accounts: &[AccountConstraint],
            consts_u64: &[ConstU64],
            code: &[u32],
            cpis: &[CpiDescriptor],
            cpi_accounts: &[CpiAccountRecord],
            pubkeys: &[PubkeyRecord],
            account_groups: u8,
            regs_w64: u8,
            regs_w128: u8,
            regs_pk: u8,
            regs_bytes: u8,
            carry_w64: u8,
        ) -> Self {
            let header = ProgramHeader::new(
                0,
                accounts.len() as u8,
                0,
                0,
                0,
                0,
                0,
                account_groups,
                regs_w64,
                regs_w128,
                regs_pk,
                regs_bytes,
                carry_w64,
                0,
                0,
                0,
                consts_u64.len() as u8,
                cpis.len() as u8,
                pubkeys.len() as u8,
                code.len() as u16,
                cpi_accounts.len() as u16,
                0,
                0,
            )
            .expect("small program header fits");

            let mut out = Self {
                buf: [0u8; N],
                len: 0,
            };
            out.push(header.as_bytes());
            for a in accounts {
                out.push(&[
                    a.flags,
                    a.address_index,
                    a.owner_a_index,
                    a.owner_b_index,
                    a.min_data_len_le[0],
                    a.min_data_len_le[1],
                    a.min_data_len_le[2],
                    a.min_data_len_le[3],
                    a.disc_offset_le[0],
                    a.disc_offset_le[1],
                    a.disc_blob_offset_le[0],
                    a.disc_blob_offset_le[1],
                    a.disc_len,
                    a.reserved[0],
                    a.reserved[1],
                    a.reserved[2],
                ]);
            }
            for c in consts_u64 {
                out.push(&c.bytes_le);
            }
            for &w in code {
                out.push(&w.to_le_bytes());
            }
            for cpi in cpis {
                out.push(&[
                    cpi.program_account,
                    cpi.account_group,
                    cpi.account_start_le[0],
                    cpi.account_start_le[1],
                    cpi.account_len,
                    cpi.segment_len,
                    cpi.segment_start_le[0],
                    cpi.segment_start_le[1],
                    cpi.max_data_len_le[0],
                    cpi.max_data_len_le[1],
                    cpi.reserved[0],
                    cpi.reserved[1],
                ]);
            }
            for rec in cpi_accounts {
                out.push(&[rec.account, rec.flags]);
            }
            for pk in pubkeys {
                out.push(&pk.bytes);
            }
            out
        }

        fn push(&mut self, bytes: &[u8]) {
            let end = self.len + bytes.len();
            self.buf[self.len..end].copy_from_slice(bytes);
            self.len = end;
        }

        fn as_slice(&self) -> &[u8] {
            &self.buf[..self.len]
        }
    }

    fn run_many(base_seed: u64, iters: u64, f: fn()) {
        for i in 0..iters {
            sym::seed(base_seed.wrapping_add(i));
            f();
        }
    }

    /// Deterministic mutant killers for `VER-01`, `VER-02`, `VER-03`, `VER-04`, and `VER-05`.
    #[test]
    fn deterministic_verifier_soundness_mutant_killers() {
        // VER-01: Reading uninitialized register MUST fail with RegisterNotInitialized.
        {
            let code = [pack_b4(OP_REQUIRE, 0, 0, 0)];
            let p = StackPayload::<96>::encode(&[], &[], &code, &[], &[], &[], 0, 2, 0, 0, 0, 0);
            let v = ProgramView::parse(p.as_slice()).unwrap();
            assert_eq!(
                v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None),
                Err(TemplateError::RegisterNotInitialized(0))
            );
        }

        // VER-02: IF/ELSE writing disjoint registers MUST NOT leave either register initialized.
        {
            let code = [
                pack_b4(OP_CONST, CONST_BOOL, 0, 1),
                pack_b4(OP_IF, 0, 3, 0),
                pack_b4(OP_CONST, CONST_BOOL, 1, 1),
                pack_b4(OP_ELSE, 0, 3, 0),
                pack_b4(OP_CONST, CONST_BOOL, 2, 0),
                pack_b4(OP_ENDIF, 0, 0, 0),
                pack_b4(OP_REQUIRE, 1, 0, 0),
            ];
            let p = StackPayload::<128>::encode(&[], &[], &code, &[], &[], &[], 0, 4, 0, 0, 0, 0);
            let v = ProgramView::parse(p.as_slice()).unwrap();
            assert_eq!(
                v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None),
                Err(TemplateError::RegisterNotInitialized(1))
            );
        }

        // VER-03: Clock-tainted OP_IF MUST clear CAP_NO_CLOCK_BRANCH (and OP_BREAK_IF too).
        {
            let code = [
                pack_b4(OP_CLOCK, CLOCK_SLOT, 0, 0),
                pack_r3(OP_CMP_64, 1, 0, 0, CMP_EQ),
                pack_b4(OP_IF, 1, 3, 0),
                pack_b4(OP_CONST, CONST_BOOL, 2, 1),
                pack_b4(OP_ENDIF, 0, 0, 0),
            ];
            let p = StackPayload::<128>::encode(&[], &[], &code, &[], &[], &[], 0, 4, 0, 0, 0, 0);
            let v = ProgramView::parse(p.as_slice()).unwrap();
            let m = v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None).unwrap();
            assert_eq!(m.cap_flags() & CAP_NO_CLOCK_BRANCH, 0);
        }
        {
            let consts = [ConstU64::new(2)];
            let code = [
                pack_b4(OP_CONST, CONST_U64, 0, 0),
                pack_b4(OP_REPEAT, 0, 2, 0),
                pack_b4(3, 0, 0, 0),
                pack_b4(OP_CLOCK, CLOCK_SLOT, 2, 0),
                pack_r3(OP_CMP_64, 3, 2, 2, CMP_EQ),
                pack_b4(OP_BREAK_IF, 3, 0, 0),
            ];
            let p =
                StackPayload::<128>::encode(&[], &consts, &code, &[], &[], &[], 0, 4, 0, 0, 0, 1);
            let v = ProgramView::parse(p.as_slice()).unwrap();
            let m = v.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None).unwrap();
            assert_eq!(m.cap_flags() & CAP_NO_CLOCK_BRANCH, 0);
        }

        // VER-04: Unscanned group on vault-signed CPI MUST fail VaultPolicyNotEligible.
        {
            let accts = [
                AccountConstraint {
                    flags: ACCOUNT_EXECUTABLE,
                    address_index: 0,
                    owner_a_index: NO_INDEX,
                    owner_b_index: NO_INDEX,
                    min_data_len_le: [0; 4],
                    disc_offset_le: [0; 2],
                    disc_blob_offset_le: [0; 2],
                    disc_len: 0,
                    reserved: [0; 3],
                },
                AccountConstraint {
                    flags: ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
                    address_index: NO_INDEX,
                    owner_a_index: NO_INDEX,
                    owner_b_index: NO_INDEX,
                    min_data_len_le: [0; 4],
                    disc_offset_le: [0; 2],
                    disc_blob_offset_le: [0; 2],
                    disc_len: 0,
                    reserved: [0; 3],
                },
            ];
            let cpis = [CpiDescriptor {
                program_account: 0,
                account_group: 0,
                account_start_le: [0; 2],
                account_len: 1,
                segment_len: 0,
                segment_start_le: [0; 2],
                max_data_len_le: [0; 2],
                reserved: [0; 2],
            }];
            let recs = [CpiAccountRecord {
                account: 1,
                flags: ACCOUNT_VAULT_SIGNER,
            }];
            let pks = [PubkeyRecord { bytes: [0x55; 32] }];
            let code = [pack_b4(OP_INVOKE_VAULT_SIGNED, 0, NO_INDEX, 0)];
            let p = StackPayload::<256>::encode(
                &accts,
                &[],
                &code,
                &cpis,
                &recs,
                &pks,
                1,
                1,
                0,
                0,
                0,
                0,
            );
            let v = ProgramView::parse(p.as_slice()).unwrap();
            assert_eq!(
                v.verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None),
                Err(TemplateError::VaultPolicyNotEligible(
                    CAP_NO_UNSCANNED_GROUPS as u16
                ))
            );
        }

        // VER-05: Self-reentry on vault-signed CPI MUST fail VaultPolicyNotEligible.
        {
            let accts = [
                AccountConstraint {
                    flags: ACCOUNT_EXECUTABLE,
                    address_index: 0,
                    owner_a_index: NO_INDEX,
                    owner_b_index: NO_INDEX,
                    min_data_len_le: [0; 4],
                    disc_offset_le: [0; 2],
                    disc_blob_offset_le: [0; 2],
                    disc_len: 0,
                    reserved: [0; 3],
                },
                AccountConstraint {
                    flags: ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
                    address_index: NO_INDEX,
                    owner_a_index: NO_INDEX,
                    owner_b_index: NO_INDEX,
                    min_data_len_le: [0; 4],
                    disc_offset_le: [0; 2],
                    disc_blob_offset_le: [0; 2],
                    disc_len: 0,
                    reserved: [0; 3],
                },
            ];
            let cpis = [CpiDescriptor {
                program_account: 0,
                account_group: NO_INDEX,
                account_start_le: [0; 2],
                account_len: 1,
                segment_len: 0,
                segment_start_le: [0; 2],
                max_data_len_le: [0; 2],
                reserved: [0; 2],
            }];
            let recs = [CpiAccountRecord {
                account: 1,
                flags: ACCOUNT_VAULT_SIGNER,
            }];
            let pks = [PubkeyRecord {
                bytes: BALLISTA_PROGRAM_ADDRESS,
            }];
            let code = [pack_b4(OP_INVOKE_VAULT_SIGNED, 0, NO_INDEX, 0)];
            let p = StackPayload::<256>::encode(
                &accts,
                &[],
                &code,
                &cpis,
                &recs,
                &pks,
                0,
                1,
                0,
                0,
                0,
                0,
            );
            let v = ProgramView::parse(p.as_slice()).unwrap();
            assert_eq!(
                v.verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None),
                Err(TemplateError::VaultPolicyNotEligible(
                    CAP_NO_SELF_REENTRY as u16
                ))
            );
        }
    }

    #[test]
    fn mirror_verify_soundness_harnesses() {
        run_many(0x2201, 1_000, proof_verify_straight_line_def_init_and_type_safety);
        run_many(0x2204, 1_000, proof_verify_straight_line_clock_alu128_and_cmp64);
        run_many(
            0x2202,
            1_000,
            proof_verify_if_else_merge_and_clock_taint_soundness,
        );
        run_many(0x2205, 1_000, proof_verify_repeat_carry_and_scratch_isolation);
        run_many(
            0x2203,
            1_000,
            proof_verify_repeat_loop_and_vault_eligible_gate,
        );
        run_many(0x2206, 1_000, proof_verify_repeat_vault_guard_group_gate);
    }
}
