//! Transaction introspection (`OP_IX_META` and `OP_IX_READ`) through the Instructions sysvar.
//!
//! Zero-copy: byte reads borrow directly from the Instructions sysvar for the rest of the run,
//! which is sound because the sysvar is immutable and read-only in every Solana transaction.

use ballista_common::template::*;
use pinocchio::{
    sysvars::instructions::{Instructions, INSTRUCTIONS_ID},
    AccountView,
};

use super::execute::{decode_scalar_into, BytesSlice, Regs, RunError, RunResult};
use crate::error::BallistaError;

/// Runs `OP_IX_META`: `w0 = [32, sub, dst, sysvar_acct]`, `w1 = [ix_reg, pos_reg, 0, 0]`.
#[inline(never)]
pub fn ix_meta<'data>(
    sysvar: &'data AccountView,
    w0: u32,
    w1: u32,
    regs: &mut Regs<'_, 'data>,
) -> RunResult<()> {
    let data = sysvar_data(sysvar)?;
    // SAFETY: `sysvar_data` verified `sysvar.address() == &INSTRUCTIONS_ID`. The runtime writes
    // the Instructions sysvar with valid offsets and 8-byte alignment (satisfying `*const u16`).
    let instructions = unsafe { Instructions::new_unchecked(data) };
    let (_, sub, dst, _) = unpack_b4(w0);
    let (ix_reg, pos_reg, _, _) = unpack_b4(w1);

    match sub {
        IX_META_COUNT => regs.set_w64(dst, instructions.num_instructions() as u64),
        IX_META_CURRENT_IDX => regs.set_w64(dst, u64::from(instructions.load_current_index())),
        IX_META_PROGRAM => {
            let ix = reg_usize(regs, ix_reg)?;
            let introspected = instructions
                .load_instruction_at(ix)
                .map_err(|_| out_of_range())?;
            regs.set_pk(dst, introspected.get_program_id().to_bytes())
        }
        IX_META_ACCT_COUNT => {
            let ix = reg_usize(regs, ix_reg)?;
            let introspected = instructions
                .load_instruction_at(ix)
                .map_err(|_| out_of_range())?;
            regs.set_w64(dst, introspected.num_account_metas() as u64)
        }
        IX_META_ACCT_KEY => {
            let ix = reg_usize(regs, ix_reg)?;
            let pos = reg_usize(regs, pos_reg)?;
            let introspected = instructions
                .load_instruction_at(ix)
                .map_err(|_| out_of_range())?;
            let acct = introspected
                .get_instruction_account_at(pos)
                .map_err(|_| out_of_range())?;
            regs.set_pk(dst, acct.key.to_bytes())
        }
        IX_META_ACCT_FLAGS => {
            let ix = reg_usize(regs, ix_reg)?;
            let pos = reg_usize(regs, pos_reg)?;
            let introspected = instructions
                .load_instruction_at(ix)
                .map_err(|_| out_of_range())?;
            let acct = introspected
                .get_instruction_account_at(pos)
                .map_err(|_| out_of_range())?;
            let flags = u64::from(acct.is_signer()) | (u64::from(acct.is_writable()) << 1);
            regs.set_w64(dst, flags)
        }
        IX_META_DATA_LEN => {
            let ix = reg_usize(regs, ix_reg)?;
            let introspected = instructions
                .load_instruction_at(ix)
                .map_err(|_| out_of_range())?;
            regs.set_w64(dst, introspected.get_instruction_data().len() as u64)
        }
        _ => Err(BallistaError::InvalidTemplateProgram.into()),
    }
}

/// Runs `OP_IX_READ`: `w0 = [33, sub_flags, dst, sysvar_acct]`, `w1 = [ix_reg, off_reg, len_lo, len_hi]`.
#[inline(never)]
pub fn ix_read<'data>(
    sysvar: &'data AccountView,
    w0: u32,
    w1: u32,
    regs: &mut Regs<'_, 'data>,
) -> RunResult<()> {
    let data = sysvar_data(sysvar)?;
    // SAFETY: `sysvar_data` verified `sysvar.address() == &INSTRUCTIONS_ID` (runtime-constructed).
    let instructions = unsafe { Instructions::new_unchecked(data) };
    let (_, sub_flags, dst, _) = unpack_b4(w0);
    let (ix_reg, off_reg, len_lo, len_hi) = unpack_b4(w1);

    let ix = reg_usize(regs, ix_reg)?;
    let offset = reg_usize(regs, off_reg)?;
    let introspected = instructions
        .load_instruction_at(ix)
        .map_err(|_| out_of_range())?;
    let ix_data = introspected.get_instruction_data();

    let kind = sub_flags & READ_KIND_MASK;
    if kind == READ_BYTES {
        let len = if (sub_flags & READ_FLAG_DYN_LEN) != 0 {
            let dyn_len = reg_usize(regs, len_lo)?;
            if dyn_len > MAX_RETURN_DATA_LEN {
                return Err(out_of_range());
            }
            dyn_len
        } else {
            let static_len = u16::from_le_bytes([len_lo, len_hi]) as usize;
            if static_len > MAX_RETURN_DATA_LEN {
                return Err(BallistaError::InvalidTemplateProgram.into());
            }
            static_len
        };
        let borrowed = reborrow(data, ix_data).ok_or_else(out_of_range)?;
        let slice = offset
            .checked_add(len)
            .and_then(|end| borrowed.get(offset..end))
            .ok_or_else(out_of_range)?;
        regs.set_bytes(dst, BytesSlice::Borrowed(slice))
    } else {
        decode_scalar_into(kind, ix_data, offset, dst, regs, BallistaError::InstructionOutOfRange)
    }
}

/// Borrows the Instructions sysvar's data for the rest of the run without setting the borrow flag.
fn sysvar_data(account: &AccountView) -> RunResult<&[u8]> {
    if account.address() != &INSTRUCTIONS_ID {
        return Err(BallistaError::InvalidRuntimeAccount.into());
    }
    // SAFETY: the runtime builds the Instructions sysvar before any program runs and marks it
    // read-only in every transaction, so no program can mutate or resize it. `borrow_unchecked`
    // leaves the borrow flag untouched so CPIs referencing the sysvar never fail borrow checks.
    Ok(unsafe { account.borrow_unchecked() })
}

#[inline(always)]
fn reg_usize(regs: &Regs<'_, '_>, reg: u8) -> RunResult<usize> {
    usize::try_from(regs.get_w64(reg)?).map_err(|_| out_of_range())
}

/// Reborrows `part` as a sub-slice of `whole` with `'data` lifetime (bounds-checked).
fn reborrow<'data>(whole: &'data [u8], part: &[u8]) -> Option<&'data [u8]> {
    let start = (part.as_ptr() as usize).checked_sub(whole.as_ptr() as usize)?;
    whole.get(start..start.checked_add(part.len())?)
}

#[inline(always)]
fn out_of_range() -> RunError {
    BallistaError::InstructionOutOfRange.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processor::execute::tests_support::TestAccount;

    type Listed<'a> = ([u8; 32], &'a [([u8; 32], bool, bool)], &'a [u8]);

    fn sysvar(instructions: &[Listed<'_>], current: u16) -> Vec<u8> {
        let mut data = (instructions.len() as u16).to_le_bytes().to_vec();
        data.resize(2 + 2 * instructions.len(), 0);
        for (index, (program, accounts, bytes)) in instructions.iter().enumerate() {
            let start = data.len() as u16;
            data[2 + 2 * index..4 + 2 * index].copy_from_slice(&start.to_le_bytes());
            data.extend_from_slice(&(accounts.len() as u16).to_le_bytes());
            for (key, signer, writable) in *accounts {
                data.push(u8::from(*signer) | u8::from(*writable) << 1);
                data.extend_from_slice(key);
            }
            data.extend_from_slice(program);
            data.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
            data.extend_from_slice(bytes);
        }
        data.extend_from_slice(&current.to_le_bytes());
        data
    }

    fn three_instructions() -> Vec<u8> {
        sysvar(
            &[
                ([5; 32], &[([1; 32], true, false)], b"before"),
                (
                    [9; 32],
                    &[([2; 32], false, true), ([1; 32], true, false)],
                    &[0x01, 0x02],
                ),
                ([5; 32], &[], b"after"),
            ],
            1,
        )
    }

    #[test]
    fn ix_meta_reads_all_seven_sub_ops() {
        let data = three_instructions();
        let mut acct = TestAccount::new(INSTRUCTIONS_SYSVAR_ID, [0; 32], false, false, 0, &data);
        let view = acct.view();
        let mut w64 = [0u64; 8];
        let mut w128 = [0u128; 2];
        let mut pks = [[0u8; 32]; 4];
        let mut slices = [BytesSlice::Borrowed(&[]); 4];
        let mut regs = Regs::new(&mut w64, &mut w128, &mut pks, &mut slices);

        // COUNT & CURRENT_IDX
        ix_meta(&view, pack_b4(OP_IX_META, IX_META_COUNT, 0, 0), 0, &mut regs).unwrap();
        assert_eq!(regs.get_w64(0).unwrap(), 3);
        ix_meta(&view, pack_b4(OP_IX_META, IX_META_CURRENT_IDX, 1, 0), 0, &mut regs).unwrap();
        assert_eq!(regs.get_w64(1).unwrap(), 1);

        // ix = 1 in w64[2], pos = 0 in w64[3], pos = 1 in w64[4]
        regs.set_w64(2, 1).unwrap();
        regs.set_w64(3, 0).unwrap();
        regs.set_w64(4, 1).unwrap();

        ix_meta(&view, pack_b4(OP_IX_META, IX_META_PROGRAM, 0, 0), pack_b4(2, 0, 0, 0), &mut regs).unwrap();
        assert_eq!(regs.get_pk(0).unwrap(), [9; 32]);

        ix_meta(&view, pack_b4(OP_IX_META, IX_META_ACCT_COUNT, 5, 0), pack_b4(2, 0, 0, 0), &mut regs).unwrap();
        assert_eq!(regs.get_w64(5).unwrap(), 2);

        ix_meta(&view, pack_b4(OP_IX_META, IX_META_ACCT_KEY, 1, 0), pack_b4(2, 4, 0, 0), &mut regs).unwrap();
        assert_eq!(regs.get_pk(1).unwrap(), [1; 32]);

        ix_meta(&view, pack_b4(OP_IX_META, IX_META_ACCT_FLAGS, 6, 0), pack_b4(2, 3, 0, 0), &mut regs).unwrap();
        assert_eq!(regs.get_w64(6).unwrap(), 0b10); // writable only

        ix_meta(&view, pack_b4(OP_IX_META, IX_META_ACCT_FLAGS, 6, 0), pack_b4(2, 4, 0, 0), &mut regs).unwrap();
        assert_eq!(regs.get_w64(6).unwrap(), 0b01); // signer only

        ix_meta(&view, pack_b4(OP_IX_META, IX_META_DATA_LEN, 7, 0), pack_b4(2, 0, 0, 0), &mut regs).unwrap();
        assert_eq!(regs.get_w64(7).unwrap(), 2);

        // OOB index
        regs.set_w64(2, 3).unwrap();
        assert_eq!(
            ix_meta(&view, pack_b4(OP_IX_META, IX_META_PROGRAM, 0, 0), pack_b4(2, 0, 0, 0), &mut regs),
            Err(RunError::Vm(BallistaError::InstructionOutOfRange))
        );
    }

    #[test]
    fn ix_read_reads_scalars_bools_and_borrowed_bytes() {
        let data = three_instructions();
        let mut acct = TestAccount::new(INSTRUCTIONS_SYSVAR_ID, [0; 32], false, false, 0, &data);
        let view = acct.view();
        let mut w64 = [0u64; 8];
        let mut w128 = [0u128; 2];
        let mut pks = [[0u8; 32]; 4];
        let mut slices = [BytesSlice::Borrowed(&[]); 4];
        let mut regs = Regs::new(&mut w64, &mut w128, &mut pks, &mut slices);

        // Read u32 from ix 0 ("before") at offset 0.
        regs.set_w64(0, 0).unwrap(); // ix = 0
        regs.set_w64(1, 0).unwrap(); // off = 0
        ix_read(&view, pack_b4(OP_IX_READ, READ_U32, 2, 0), pack_b4(0, 1, 0, 0), &mut regs).unwrap();
        assert_eq!(regs.get_w64(2).unwrap(), u32::from_le_bytes(*b"befo") as u64);

        // Valid bool (1) and invalid bool (2) from ix 1 ([0x01, 0x02]).
        regs.set_w64(0, 1).unwrap();
        regs.set_w64(1, 0).unwrap();
        ix_read(&view, pack_b4(OP_IX_READ, READ_BOOL, 2, 0), pack_b4(0, 1, 0, 0), &mut regs).unwrap();
        assert_eq!(regs.get_w64(2).unwrap(), 1);
        regs.set_w64(1, 1).unwrap();
        assert_eq!(
            ix_read(&view, pack_b4(OP_IX_READ, READ_BOOL, 2, 0), pack_b4(0, 1, 0, 0), &mut regs),
            Err(RunError::Vm(BallistaError::InvalidBoolData))
        );

        // Static bytes from ix 2 ("after") -> zero-copy borrow into sysvar.
        regs.set_w64(0, 2).unwrap();
        regs.set_w64(1, 0).unwrap();
        ix_read(&view, pack_b4(OP_IX_READ, READ_BYTES, 0, 0), pack_b4(0, 1, 5, 0), &mut regs).unwrap();
        let BytesSlice::Borrowed(b) = regs.get_bytes(0).unwrap() else {
            panic!("expected borrowed slice");
        };
        assert_eq!(b, b"after");
        assert!(!view.is_borrowed());

        // Dynamic bytes length from ix 2.
        regs.set_w64(3, 3).unwrap(); // len = 3
        regs.set_w64(1, 2).unwrap(); // off = 2
        ix_read(
            &view,
            pack_b4(OP_IX_READ, READ_BYTES | READ_FLAG_DYN_LEN, 1, 0),
            pack_b4(0, 1, 3, 0),
            &mut regs,
        )
        .unwrap();
        let BytesSlice::Borrowed(b2) = regs.get_bytes(1).unwrap() else {
            panic!("expected borrowed slice");
        };
        assert_eq!(b2, b"ter");

        // Impostor account rejected.
        let mut bad = TestAccount::new([6; 32], [0; 32], false, false, 0, &data);
        let bad_view = bad.view();
        assert_eq!(
            ix_meta(&bad_view, pack_b4(OP_IX_META, IX_META_COUNT, 0, 0), 0, &mut regs),
            Err(RunError::Vm(BallistaError::InvalidRuntimeAccount))
        );
    }

    #[test]
    fn sysvar_id_matches_pinocchio() {
        assert_eq!(INSTRUCTIONS_ID.to_bytes(), INSTRUCTIONS_SYSVAR_ID);
    }
}
