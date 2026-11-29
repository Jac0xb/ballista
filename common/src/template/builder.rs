//! Typed assembler for `BVM2` programs.

use alloc::vec::Vec;
use zerocopy::IntoBytes;

use super::*;

/// One piece of CPI data, SHA-256 input, PDA seed, or output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Segment {
    /// Literal bytes previously stored with [`ProgramBuilder::blob`], as `(offset, len)`.
    Literal((u16, u16)),
    /// A register encoded with one of the `DATA_REG_*` kinds (`1..=11`).
    Register(u8, u8),
}

/// Encoded width of a fixed-size `DATA_REG_*` segment kind; `0` for `DATA_REG_BYTES` and unknown kinds.
pub const fn segment_width(kind: u8) -> u16 {
    match kind {
        DATA_REG_U8 | DATA_REG_BOOL => 1,
        DATA_REG_U16 => 2,
        DATA_REG_U32 | DATA_REG_I32 => 4,
        DATA_REG_U64 | DATA_REG_I64 => 8,
        DATA_REG_U128 | DATA_REG_I128 => 16,
        DATA_REG_PUBKEY => 32,
        _ => 0,
    }
}

/// Incrementally assembles a `BVM2` bytecode payload.
#[derive(Clone, Debug, Default)]
pub struct ProgramBuilder {
    fixed: Vec<AccountConstraint>,
    row: Vec<AccountConstraint>,
    batch_min: u8,
    batch_max: u8,
    flags: u8,
    inputs: Vec<InputDescriptor>,
    row_inputs: Vec<InputDescriptor>,
    account_groups: u8,
    consts_u64: Vec<ConstU64>,
    code: Vec<u32>,
    cpis: Vec<CpiDescriptor>,
    cpi_accounts: Vec<CpiAccountRecord>,
    segments: Vec<DataSegment>,
    pubkeys: Vec<PubkeyRecord>,
    blob: Vec<u8>,
    next_w64: u8,
    next_w128: u8,
    next_pk: u8,
    next_bytes: u8,
    max_w64: u8,
    max_w128: u8,
    max_pk: u8,
    max_bytes: u8,
    carry_limit_w64: u8,
    carry_limit_w128: u8,
    carry_limit_pk: u8,
    carry_limit_bytes: u8,
}

impl ProgramBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn flags(&mut self, flags: u8) -> &mut Self {
        self.flags = flags;
        self
    }

    pub fn batch(&mut self, max_iterations: u8, min_iterations: u8) -> &mut Self {
        self.batch_max = max_iterations;
        self.batch_min = min_iterations;
        self
    }

    pub fn account_groups(&mut self, count: u8) -> &mut Self {
        self.account_groups = count;
        self
    }

    pub fn set_carry_limits(&mut self, w64: u8, w128: u8, pk: u8, bytes: u8) -> &mut Self {
        self.carry_limit_w64 = w64;
        self.carry_limit_w128 = w128;
        self.carry_limit_pk = pk;
        self.carry_limit_bytes = bytes;
        self
    }

    /// Snapshots the currently allocated register counts in all 4 banks as the `carry_limit_*`
    /// boundary before entering loops.
    pub fn mark_carry_limits(&mut self) -> &mut Self {
        self.carry_limit_w64 = self.next_w64;
        self.carry_limit_w128 = self.next_w128;
        self.carry_limit_pk = self.next_pk;
        self.carry_limit_bytes = self.next_bytes;
        self
    }

    /// Resets per-bank allocators back to `carry_limit_*` (keeping the high-water `regs_*` counts)
    /// so sequential loops reuse loop-local scratch register slots.
    pub fn reset_scratch_to_carry_limits(&mut self) -> &mut Self {
        self.next_w64 = self.carry_limit_w64;
        self.next_w128 = self.carry_limit_w128;
        self.next_pk = self.carry_limit_pk;
        self.next_bytes = self.carry_limit_bytes;
        self
    }

    pub fn alloc_w64(&mut self) -> u8 {
        let r = self.next_w64;
        self.next_w64 += 1;
        if self.next_w64 > self.max_w64 {
            self.max_w64 = self.next_w64;
        }
        r
    }

    pub fn alloc_w128(&mut self) -> u8 {
        let r = self.next_w128;
        self.next_w128 += 1;
        if self.next_w128 > self.max_w128 {
            self.max_w128 = self.next_w128;
        }
        r
    }

    pub fn alloc_pk(&mut self) -> u8 {
        let r = self.next_pk;
        self.next_pk += 1;
        if self.next_pk > self.max_pk {
            self.max_pk = self.next_pk;
        }
        r
    }

    pub fn alloc_bytes(&mut self) -> u8 {
        let r = self.next_bytes;
        self.next_bytes += 1;
        if self.next_bytes > self.max_bytes {
            self.max_bytes = self.next_bytes;
        }
        r
    }

    pub fn alloc_for_bank(&mut self, bank: u8) -> u8 {
        match bank {
            BANK_W64 => self.alloc_w64(),
            BANK_W128 => self.alloc_w128(),
            BANK_PK => self.alloc_pk(),
            BANK_BYTES => self.alloc_bytes(),
            _ => panic!("invalid register bank {bank}"),
        }
    }

    pub fn regs_w64_count(&self) -> u8 {
        self.max_w64
    }
    pub fn regs_w128_count(&self) -> u8 {
        self.max_w128
    }
    pub fn regs_pk_count(&self) -> u8 {
        self.max_pk
    }
    pub fn regs_bytes_count(&self) -> u8 {
        self.max_bytes
    }

    /// Current word PC (number of 4-byte code words emitted so far).
    pub fn pc(&self) -> usize {
        self.code.len()
    }

    /// Interns a constant pubkey and returns its table index.
    pub fn pubkey(&mut self, bytes: [u8; 32]) -> u8 {
        if let Some(idx) = self.pubkeys.iter().position(|r| r.bytes == bytes) {
            return idx as u8;
        }
        self.pubkeys.push(PubkeyRecord { bytes });
        (self.pubkeys.len() - 1) as u8
    }

    /// Interns a 64-bit constant and returns its `ConstU64[]` table index.
    pub fn intern_u64(&mut self, value: u64) -> u8 {
        let le = value.to_le_bytes();
        if let Some(idx) = self.consts_u64.iter().position(|c| c.bytes_le == le) {
            return idx as u8;
        }
        self.consts_u64.push(ConstU64 { bytes_le: le });
        (self.consts_u64.len() - 1) as u8
    }

    /// Appends literal bytes to the blob and returns `(offset, len)`.
    pub fn blob(&mut self, bytes: &[u8]) -> (u16, u16) {
        let offset = self.blob.len() as u16;
        self.blob.extend_from_slice(bytes);
        (offset, bytes.len() as u16)
    }

    /// Declares a fixed account with optional address and single owner.
    pub fn account(
        &mut self,
        flags: u8,
        address: Option<[u8; 32]>,
        owner: Option<[u8; 32]>,
        min_data_len: u32,
    ) -> u8 {
        self.account_full(flags, address, owner, None, min_data_len, None)
    }

    /// Declares a fixed account with full `AccountConstraint` v2 options (two owners + discriminator).
    pub fn account_full(
        &mut self,
        flags: u8,
        address: Option<[u8; 32]>,
        owner_a: Option<[u8; 32]>,
        owner_b: Option<[u8; 32]>,
        min_data_len: u32,
        disc: Option<(u16, &[u8])>,
    ) -> u8 {
        let c = self.make_constraint(flags, address, owner_a, owner_b, min_data_len, disc);
        self.fixed.push(c);
        (self.fixed.len() - 1) as u8
    }

    /// Declares a batch-row account with optional address and single owner.
    pub fn row_account(
        &mut self,
        flags: u8,
        address: Option<[u8; 32]>,
        owner: Option<[u8; 32]>,
        min_data_len: u32,
    ) -> u8 {
        self.row_account_full(flags, address, owner, None, min_data_len, None)
    }

    /// Declares a batch-row account with full `AccountConstraint` v2 options.
    pub fn row_account_full(
        &mut self,
        flags: u8,
        address: Option<[u8; 32]>,
        owner_a: Option<[u8; 32]>,
        owner_b: Option<[u8; 32]>,
        min_data_len: u32,
        disc: Option<(u16, &[u8])>,
    ) -> u8 {
        let c = self.make_constraint(flags, address, owner_a, owner_b, min_data_len, disc);
        self.row.push(c);
        ITERATION_ACCOUNT_BIT | (self.row.len() - 1) as u8
    }

    fn make_constraint(
        &mut self,
        flags: u8,
        address: Option<[u8; 32]>,
        owner_a: Option<[u8; 32]>,
        owner_b: Option<[u8; 32]>,
        min_data_len: u32,
        disc: Option<(u16, &[u8])>,
    ) -> AccountConstraint {
        let address_index = address.map_or(NO_INDEX, |k| self.pubkey(k));
        let owner_a_index = owner_a.map_or(NO_INDEX, |k| self.pubkey(k));
        let owner_b_index = owner_b.map_or(NO_INDEX, |k| self.pubkey(k));
        let (disc_offset, disc_blob_offset, disc_len) = match disc {
            Some((off, bytes)) => {
                let (blob_off, len) = self.blob(bytes);
                (off, blob_off, len as u8)
            }
            None => (0, 0, 0),
        };
        AccountConstraint {
            flags,
            address_index,
            owner_a_index,
            owner_b_index,
            min_data_len_le: min_data_len.to_le_bytes(),
            disc_offset_le: disc_offset.to_le_bytes(),
            disc_blob_offset_le: disc_blob_offset.to_le_bytes(),
            disc_len,
            reserved: [0; 3],
        }
    }

    /// Declares a fixed run input (`INPUT_BOOL..=INPUT_BYTES`) and returns its index.
    pub fn input(&mut self, input_type: u8, max_len: u16) -> u8 {
        self.inputs.push(InputDescriptor {
            input_type,
            reserved: 0,
            max_len_le: max_len.to_le_bytes(),
        });
        (self.inputs.len() - 1) as u8
    }

    /// Declares a row run input and returns its iteration reference (`0x80 | idx`).
    pub fn row_input(&mut self, input_type: u8, max_len: u16) -> u8 {
        self.row_inputs.push(InputDescriptor {
            input_type,
            reserved: 0,
            max_len_le: max_len.to_le_bytes(),
        });
        ITERATION_INPUT_BIT | (self.row_inputs.len() - 1) as u8
    }

    pub fn push_word(&mut self, word: u32) -> usize {
        let pc = self.code.len();
        self.code.push(word);
        pc
    }

    pub fn push_words2(&mut self, w0: u32, w1: u32) -> usize {
        let pc = self.code.len();
        self.code.push(w0);
        self.code.push(w1);
        pc
    }

    pub fn push_words3(&mut self, w0: u32, w1: u32, w2: u32) -> usize {
        let pc = self.code.len();
        self.code.push(w0);
        self.code.push(w1);
        self.code.push(w2);
        pc
    }

    // ---- Data movement & constants (1..=3) ----

    pub fn load_input(&mut self, input_ref: u8) -> u8 {
        let desc = if (input_ref & ITERATION_INPUT_BIT) == 0 {
            self.inputs[input_ref as usize]
        } else {
            self.row_inputs[(input_ref & !ITERATION_INPUT_BIT) as usize]
        };
        let bank = input_type_reg_type(desc.input_type)
            .expect("valid input type")
            .bank();
        let dst = self.alloc_for_bank(bank);
        self.push_word(pack_b4(OP_LOAD_INPUT, dst, input_ref, 0));
        dst
    }

    pub fn const_bool(&mut self, value: bool) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_CONST, CONST_BOOL, dst, u8::from(value)));
        dst
    }

    pub fn const_u64(&mut self, value: u64) -> u8 {
        let idx = self.intern_u64(value);
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_CONST, CONST_U64, dst, idx));
        dst
    }

    pub fn const_i64(&mut self, value: i64) -> u8 {
        let idx = self.intern_u64(value as u64);
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_CONST, CONST_I64, dst, idx));
        dst
    }

    pub fn const_pubkey(&mut self, value: [u8; 32]) -> u8 {
        let idx = self.pubkey(value);
        let dst = self.alloc_pk();
        self.push_word(pack_b4(OP_CONST, CONST_PUBKEY, dst, idx));
        dst
    }

    pub fn const_u128(&mut self, value: u128) -> u8 {
        let (off, len) = self.blob(&value.to_le_bytes());
        let dst = self.alloc_w128();
        let [o0, o1] = off.to_le_bytes();
        let [l0, l1] = len.to_le_bytes();
        self.push_words2(
            pack_b4(OP_CONST, CONST_U128, dst, 0),
            pack_b4(o0, o1, l0, l1),
        );
        dst
    }

    pub fn const_i128(&mut self, value: i128) -> u8 {
        let (off, len) = self.blob(&value.to_le_bytes());
        let dst = self.alloc_w128();
        let [o0, o1] = off.to_le_bytes();
        let [l0, l1] = len.to_le_bytes();
        self.push_words2(
            pack_b4(OP_CONST, CONST_I128, dst, 0),
            pack_b4(o0, o1, l0, l1),
        );
        dst
    }

    pub fn const_bytes(&mut self, value: &[u8]) -> u8 {
        let (off, len) = self.blob(value);
        let dst = self.alloc_bytes();
        let [o0, o1] = off.to_le_bytes();
        let [l0, l1] = len.to_le_bytes();
        self.push_words2(
            pack_b4(OP_CONST, CONST_BYTES, dst, 0),
            pack_b4(o0, o1, l0, l1),
        );
        dst
    }

    pub fn mov(&mut self, bank: u8, dst: u8, src: u8) {
        self.push_word(pack_b4(OP_MOVE, bank, dst, src));
    }

    // ---- Arithmetic, shifts, casts, comparisons (4..=12) ----

    pub fn alu64(&mut self, sub: u8, a: u8, b: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_r3(OP_ALU_64, dst, a, b, sub));
        dst
    }

    pub fn alu64_imm(&mut self, sub: u8, a: u8, imm: u32) -> u8 {
        let dst = self.alloc_w64();
        self.push_words2(pack_r3(OP_ALU_64, dst, a, 0, sub | ALU_FLAG_IMM_RHS), imm);
        dst
    }

    pub fn alu64_unary(&mut self, sub: u8, a: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_r3(OP_ALU_64, dst, a, 0, sub));
        dst
    }

    pub fn alu128(&mut self, sub: u8, a: u8, b: u8) -> u8 {
        let dst = self.alloc_w128();
        self.push_word(pack_r3(OP_ALU_128, dst, a, b, sub));
        dst
    }

    pub fn alu128_imm(&mut self, sub: u8, a: u8, imm: u32) -> u8 {
        let dst = self.alloc_w128();
        self.push_words2(pack_r3(OP_ALU_128, dst, a, 0, sub | ALU_FLAG_IMM_RHS), imm);
        dst
    }

    pub fn alu128_unary(&mut self, sub: u8, a: u8) -> u8 {
        let dst = match sub {
            ALU128_CAST_U128_TO_U64
            | ALU128_CAST_U128_TO_I64
            | ALU128_CAST_I128_TO_I64
            | ALU128_CAST_I128_TO_U64 => self.alloc_w64(),
            _ => self.alloc_w128(),
        };
        self.push_word(pack_r3(OP_ALU_128, dst, a, 0, sub));
        dst
    }

    pub fn mul_div(&mut self, flags: u8, a: u8, b: u8, c: u8) -> u8 {
        let dst = if (flags & MUL_DIV_FLAG_IS_U128) != 0 {
            self.alloc_w128()
        } else {
            self.alloc_w64()
        };
        self.push_words2(pack_b4(OP_MUL_DIV, flags, dst, a), pack_b4(b, c, 0, 0));
        dst
    }

    pub fn pow10(&mut self, u64_out: bool, exp_w64: u8) -> u8 {
        let (flags, dst) = if u64_out {
            (POW10_FLAG_U64, self.alloc_w64())
        } else {
            (POW10_FLAG_U128, self.alloc_w128())
        };
        self.push_word(pack_b4(OP_POW10, flags, dst, exp_w64));
        dst
    }

    pub fn signed_delta(&mut self, mode: u8, after: u8, before: u8) -> u8 {
        let dst = if mode == DELTA_U64_TO_I64 {
            self.alloc_w64()
        } else {
            self.alloc_w128()
        };
        self.push_word(pack_r3(OP_SIGNED_DELTA, dst, after, before, mode));
        dst
    }

    pub fn cmp64(&mut self, sub: u8, a: u8, b: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_r3(OP_CMP_64, dst, a, b, sub));
        dst
    }

    pub fn cmp64_imm(&mut self, sub: u8, a: u8, imm: u32) -> u8 {
        let dst = self.alloc_w64();
        self.push_words2(pack_r3(OP_CMP_64, dst, a, 0, sub | CMP_FLAG_IMM_RHS), imm);
        dst
    }

    pub fn cmp128(&mut self, sub: u8, a: u8, b: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_r3(OP_CMP_128, dst, a, b, sub));
        dst
    }

    pub fn cmp128_imm(&mut self, sub: u8, a: u8, imm: u32) -> u8 {
        let dst = self.alloc_w64();
        self.push_words2(pack_r3(OP_CMP_128, dst, a, 0, sub | CMP_FLAG_IMM_RHS), imm);
        dst
    }

    pub fn eq_fixed(&mut self, is_bytes: bool, is_ne: bool, a: u8, b: u8) -> u8 {
        let mut sub = 0u8;
        if is_bytes {
            sub |= EQ_FIXED_FLAG_BYTES;
        }
        if is_ne {
            sub |= EQ_FIXED_FLAG_NE;
        }
        let dst = self.alloc_w64();
        self.push_word(pack_r3(OP_EQ_FIXED, dst, a, b, sub));
        dst
    }

    pub fn select(&mut self, bank: u8, cond_w64: u8, if_true: u8, if_false: u8) -> u8 {
        let dst = self.alloc_for_bank(bank);
        self.push_words2(
            pack_b4(OP_SELECT, bank, dst, cond_w64),
            pack_b4(if_true, if_false, 0, 0),
        );
        dst
    }

    // ---- Structured control flow (13..=19) ----

    pub fn require(&mut self, cond_w64: u8) {
        self.push_word(pack_b4(OP_REQUIRE, cond_w64, 0, 0));
    }

    pub fn if_then(&mut self, cond_w64: u8, then_body: impl FnOnce(&mut Self)) -> usize {
        let if_pc = self.push_word(pack_b4(OP_IF, cond_w64, 0, 0));
        then_body(self);
        let endif_pc = self.push_word(pack_b4(OP_ENDIF, 0, 0, 0));
        let skip = (endif_pc + 1 - if_pc) as u16;
        let [s0, s1] = skip.to_le_bytes();
        self.code[if_pc] = pack_b4(OP_IF, cond_w64, s0, s1);
        if_pc
    }

    pub fn if_else(
        &mut self,
        cond_w64: u8,
        then_body: impl FnOnce(&mut Self),
        else_body: impl FnOnce(&mut Self),
    ) -> usize {
        self.if_else_with(cond_w64, &mut (), |b, _| then_body(b), |b, _| else_body(b))
    }

    pub fn if_else_with<S>(
        &mut self,
        cond_w64: u8,
        state: &mut S,
        then_body: impl FnOnce(&mut Self, &mut S),
        else_body: impl FnOnce(&mut Self, &mut S),
    ) -> usize {
        let if_pc = self.push_word(pack_b4(OP_IF, cond_w64, 0, 0));
        then_body(self, state);
        let else_pc = self.push_word(pack_b4(OP_ELSE, 0, 0, 0));
        let if_skip = (else_pc + 1 - if_pc) as u16;
        let [i0, i1] = if_skip.to_le_bytes();
        self.code[if_pc] = pack_b4(OP_IF, cond_w64, i0, i1);
        else_body(self, state);
        let endif_pc = self.push_word(pack_b4(OP_ENDIF, 0, 0, 0));
        let else_skip = (endif_pc + 1 - else_pc) as u16;
        let [e0, e1] = else_skip.to_le_bytes();
        self.code[else_pc] = pack_b4(OP_ELSE, 0, e0, e1);
        if_pc
    }

    pub fn for_each(&mut self, body: impl FnOnce(&mut Self)) -> usize {
        let pc = self.push_word(pack_b4(OP_FOREACH, 0, 0, 0));
        body(self);
        let body_words = (self.code.len() - (pc + 1)) as u16;
        let [b0, b1] = body_words.to_le_bytes();
        self.code[pc] = pack_b4(OP_FOREACH, 0, b0, b1);
        pc
    }

    pub fn repeat(&mut self, count_w64: u8, max_passes: u8, body: impl FnOnce(&mut Self)) -> usize {
        let pc = self.push_words2(pack_b4(OP_REPEAT, count_w64, max_passes, 0), 0);
        body(self);
        let body_words = (self.code.len() - (pc + 2)) as u16;
        let [b0, b1] = body_words.to_le_bytes();
        self.code[pc + 1] = pack_b4(b0, b1, 0, 0);
        pc
    }

    pub fn break_if(&mut self, cond_w64: u8) {
        self.push_word(pack_b4(OP_BREAK_IF, cond_w64, 0, 0));
    }

    // ---- Accounts, bytes & return data (20..=26) ----

    pub fn account_key(&mut self, acct: u8) -> u8 {
        let dst = self.alloc_pk();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_KEY, dst, acct));
        dst
    }

    pub fn account_owner(&mut self, acct: u8) -> u8 {
        let dst = self.alloc_pk();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_OWNER, dst, acct));
        dst
    }

    pub fn account_lamports(&mut self, acct: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_LAMPORTS, dst, acct));
        dst
    }

    pub fn account_data_len(&mut self, acct: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_DATA_LEN, dst, acct));
        dst
    }

    pub fn account_is_empty(&mut self, acct: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_IS_EMPTY, dst, acct));
        dst
    }

    pub fn account_is_writable(&mut self, acct: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_IS_WRITABLE, dst, acct));
        dst
    }

    pub fn loop_index(&mut self) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_LOOP_INDEX, dst, 0));
        dst
    }

    pub fn group_len(&mut self, group: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_GROUP_LEN, dst, group));
        dst
    }

    // ---- Grant metadata (OP_ACCOUNT_META 8..=14) ----

    pub fn grant_owner(&mut self) -> u8 {
        let dst = self.alloc_pk();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_GRANT_OWNER, dst, 0));
        dst
    }

    pub fn grant_delegate(&mut self) -> u8 {
        let dst = self.alloc_pk();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_GRANT_DELEGATE, dst, 0));
        dst
    }

    pub fn grant_caller(&mut self) -> u8 {
        let dst = self.alloc_pk();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_GRANT_CALLER, dst, 0));
        dst
    }

    pub fn grant_ready_slot(&mut self) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_GRANT_READY_SLOT, dst, 0));
        dst
    }

    pub fn grant_expiry_ts(&mut self) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_GRANT_EXPIRY_TS, dst, 0));
        dst
    }

    pub fn grant_runs_used(&mut self) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_GRANT_RUNS_USED, dst, 0));
        dst
    }

    pub fn grant_max_runs(&mut self) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_ACCOUNT_META, META_GRANT_MAX_RUNS, dst, 0));
        dst
    }

    pub fn read_account_scalar(&mut self, kind: u8, acct: u8, offset: u16) -> u8 {
        let bank = read_scalar_spec(kind).expect("scalar read kind").0.bank();
        let dst = self.alloc_for_bank(bank);
        let [o0, o1] = offset.to_le_bytes();
        self.push_words2(pack_b4(OP_READ_ACCOUNT, kind, dst, acct), pack_b4(o0, o1, 0, 0));
        dst
    }

    pub fn read_account_scalar_dyn(&mut self, kind: u8, acct: u8, offset_reg: u8) -> u8 {
        let bank = read_scalar_spec(kind).expect("scalar read kind").0.bank();
        let dst = self.alloc_for_bank(bank);
        self.push_words2(
            pack_b4(OP_READ_ACCOUNT, kind | READ_FLAG_DYN_OFFSET, dst, acct),
            pack_b4(offset_reg, 0, 0, 0),
        );
        dst
    }

    pub fn read_account_bytes(&mut self, acct: u8, offset: u16, len: u16) -> u8 {
        let dst = self.alloc_bytes();
        let [o0, o1] = offset.to_le_bytes();
        let [l0, l1] = len.to_le_bytes();
        self.push_words2(
            pack_b4(OP_READ_ACCOUNT, READ_BYTES, dst, acct),
            pack_b4(o0, o1, l0, l1),
        );
        dst
    }

    pub fn read_account_bytes_dyn(
        &mut self,
        acct: u8,
        offset_reg: u8,
        len_reg_or_static: Result<u8, u16>,
    ) -> u8 {
        let dst = self.alloc_bytes();
        let mut sub_flags = READ_BYTES | READ_FLAG_DYN_OFFSET;
        let (l0, l1) = match len_reg_or_static {
            Ok(len_reg) => {
                sub_flags |= READ_FLAG_DYN_LEN;
                (len_reg, 0)
            }
            Err(static_len) => {
                let [a, b] = static_len.to_le_bytes();
                (a, b)
            }
        };
        self.push_words2(
            pack_b4(OP_READ_ACCOUNT, sub_flags, dst, acct),
            pack_b4(offset_reg, 0, l0, l1),
        );
        dst
    }

    pub fn revalidate_account(&mut self, acct: u8) {
        self.push_word(pack_b4(OP_REVALIDATE_ACCOUNT, acct, 0, 0));
    }

    pub fn read_bytes(&mut self, kind: u8, src_bytes: u8, offset: u16) -> u8 {
        let bank = read_scalar_spec(kind).expect("scalar read kind").0.bank();
        let dst = self.alloc_for_bank(bank);
        let [o0, o1] = offset.to_le_bytes();
        self.push_words2(
            pack_b4(OP_READ_BYTES, kind, dst, src_bytes),
            pack_b4(o0, o1, 0, 0),
        );
        dst
    }

    pub fn read_bytes_dyn(&mut self, kind: u8, src_bytes: u8, offset_reg: u8) -> u8 {
        let bank = read_scalar_spec(kind).expect("scalar read kind").0.bank();
        let dst = self.alloc_for_bank(bank);
        self.push_words2(
            pack_b4(OP_READ_BYTES, kind | READ_FLAG_DYN_OFFSET, dst, src_bytes),
            pack_b4(offset_reg, 0, 0, 0),
        );
        dst
    }

    pub fn slice_bytes(&mut self, src_bytes: u8, offset: u16, len: u16) -> u8 {
        let dst = self.alloc_bytes();
        let [o0, o1] = offset.to_le_bytes();
        let [l0, l1] = len.to_le_bytes();
        self.push_words2(
            pack_b4(OP_SLICE_BYTES, 0, dst, src_bytes),
            pack_b4(o0, o1, l0, l1),
        );
        dst
    }

    pub fn slice_bytes_dyn(&mut self, src_bytes: u8, offset_reg: u8, len_reg: u8) -> u8 {
        let dst = self.alloc_bytes();
        self.push_words2(
            pack_b4(
                OP_SLICE_BYTES,
                SLICE_FLAG_DYN_OFFSET | SLICE_FLAG_DYN_LEN,
                dst,
                src_bytes,
            ),
            pack_b4(offset_reg, 0, len_reg, 0),
        );
        dst
    }

    pub fn bytes_len(&mut self, src_bytes: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_BYTES_LEN, dst, src_bytes, 0));
        dst
    }

    pub fn capture_return_data(&mut self, expected_prog: Option<u8>) -> u8 {
        let dst = self.alloc_bytes();
        self.push_word(pack_b4(
            OP_CAPTURE_RETURN_DATA,
            dst,
            expected_prog.unwrap_or(NO_INDEX),
            0,
        ));
        dst
    }

    // ---- Crypto, PDAs, clock & introspection (27..=33) ----

    pub fn sha256(&mut self, parts: &[Segment]) -> u8 {
        let start = self.segments.len() as u16;
        for part in parts {
            self.push_segment(*part);
        }
        let dst = self.alloc_pk();
        let [s0, s1] = start.to_le_bytes();
        self.push_words2(
            pack_b4(OP_SHA256, dst, parts.len() as u8, 0),
            pack_b4(s0, s1, 0, 0),
        );
        dst
    }

    pub fn verify_merkle(&mut self, positional: bool, leaf_pk: u8, root_pk: u8, proof_bytes: u8) -> u8 {
        let dst = self.alloc_w64();
        let flags = if positional { MERKLE_FLAG_POSITIONAL } else { 0 };
        self.push_words2(
            pack_b4(OP_VERIFY_MERKLE, flags, dst, leaf_pk),
            pack_b4(root_pk, proof_bytes, 0, 0),
        );
        dst
    }

    pub fn derive_pda(&mut self, prog_acct: u8, seeds: &[Segment]) -> u8 {
        let start = self.segments.len() as u16;
        for seed in seeds {
            self.push_segment(*seed);
        }
        let dst = self.alloc_pk();
        let [s0, s1] = start.to_le_bytes();
        self.push_words2(
            pack_b4(OP_DERIVE_PDA, 0, dst, prog_acct),
            pack_b4(s0, s1, seeds.len() as u8, 0),
        );
        dst
    }

    pub fn create_pda(&mut self, prog_acct: u8, bump_w64: u8, seeds: &[Segment]) -> u8 {
        let start = self.segments.len() as u16;
        for seed in seeds {
            self.push_segment(*seed);
        }
        let dst = self.alloc_pk();
        let [s0, s1] = start.to_le_bytes();
        self.push_words2(
            pack_b4(OP_CREATE_PDA, 0, dst, prog_acct),
            pack_b4(s0, s1, seeds.len() as u8, bump_w64),
        );
        dst
    }

    pub fn clock(&mut self, sub: u8) -> u8 {
        let dst = self.alloc_w64();
        self.push_word(pack_b4(OP_CLOCK, sub, dst, 0));
        dst
    }

    pub fn ix_meta(&mut self, sub: u8, sysvar_acct: u8, ix_reg: u8, pos_reg: u8) -> u8 {
        let dst = match sub {
            IX_META_PROGRAM | IX_META_ACCT_KEY => self.alloc_pk(),
            _ => self.alloc_w64(),
        };
        self.push_words2(
            pack_b4(OP_IX_META, sub, dst, sysvar_acct),
            pack_b4(ix_reg, pos_reg, 0, 0),
        );
        dst
    }

    pub fn ix_read_scalar(&mut self, kind: u8, sysvar_acct: u8, ix_reg: u8, off_reg: u8) -> u8 {
        let bank = read_scalar_spec(kind).expect("scalar read kind").0.bank();
        let dst = self.alloc_for_bank(bank);
        self.push_words2(
            pack_b4(OP_IX_READ, kind, dst, sysvar_acct),
            pack_b4(ix_reg, off_reg, 0, 0),
        );
        dst
    }

    pub fn ix_read_bytes(&mut self, sysvar_acct: u8, ix_reg: u8, off_reg: u8, len: u16) -> u8 {
        let dst = self.alloc_bytes();
        let [l0, l1] = len.to_le_bytes();
        self.push_words2(
            pack_b4(OP_IX_READ, READ_BYTES, dst, sysvar_acct),
            pack_b4(ix_reg, off_reg, l0, l1),
        );
        dst
    }

    // ---- CPIs, anti-drain guard & outputs (34..=37) ----

    pub fn cpi(&mut self, program: u8, accounts: &[(u8, u8)], segments: &[Segment]) -> u8 {
        self.cpi_with_group(program, accounts, segments, NO_INDEX)
    }

    pub fn cpi_with_group(
        &mut self,
        program: u8,
        accounts: &[(u8, u8)],
        segments: &[Segment],
        group: u8,
    ) -> u8 {
        let account_start = self.cpi_accounts.len() as u16;
        for &(account, flags) in accounts {
            self.cpi_accounts.push(CpiAccountRecord { account, flags });
        }
        let segment_start = self.segments.len() as u16;
        let mut max_data_len = 0u16;
        for &seg in segments {
            max_data_len = max_data_len.saturating_add(self.push_segment(seg));
        }
        self.cpis.push(CpiDescriptor {
            program_account: program,
            account_group: group,
            account_start_le: account_start.to_le_bytes(),
            account_len: accounts.len() as u8,
            segment_len: segments.len() as u8,
            segment_start_le: segment_start.to_le_bytes(),
            max_data_len_le: max_data_len.to_le_bytes(),
            reserved: [0; 2],
        });
        (self.cpis.len() - 1) as u8
    }

    pub fn set_cpi_max_data_len(&mut self, cpi: u8, len: u16) {
        self.cpis[cpi as usize].max_data_len_le = len.to_le_bytes();
    }

    pub fn invoke(&mut self, cpi: u8, cond_w64: Option<u8>) -> usize {
        self.push_word(pack_b4(OP_INVOKE, cpi, cond_w64.unwrap_or(NO_INDEX), 0))
    }

    pub fn guard_signer_group(
        &mut self,
        flags: u8,
        group: u8,
        signer_acct: u8,
        allowed_mask: u64,
    ) -> usize {
        self.push_words3(
            pack_b4(OP_GUARD_SIGNER_GROUP, flags, group, signer_acct),
            allowed_mask as u32,
            (allowed_mask >> 32) as u32,
        )
    }

    pub fn emit_data(&mut self, parts: &[Segment]) -> usize {
        let start = self.segments.len() as u16;
        for part in parts {
            self.push_segment(*part);
        }
        let [s0, s1] = start.to_le_bytes();
        self.push_words2(
            pack_b4(OP_EMIT, 0, parts.len() as u8, 0),
            pack_b4(s0, s1, 0, 0),
        )
    }

    pub fn set_return_data(&mut self, parts: &[Segment]) -> usize {
        let start = self.segments.len() as u16;
        for part in parts {
            self.push_segment(*part);
        }
        let [s0, s1] = start.to_le_bytes();
        self.push_words2(
            pack_b4(OP_SET_RETURN_DATA, 0, parts.len() as u8, 0),
            pack_b4(s0, s1, 0, 0),
        )
    }

    // ---- PolicyVault, Grant state & Dutch bounty (38..=42) ----

    pub fn invoke_vault_signed(&mut self, cpi: u8, cond_w64: Option<u8>) -> usize {
        self.push_word(pack_b4(
            OP_INVOKE_VAULT_SIGNED,
            cpi,
            cond_w64.unwrap_or(NO_INDEX),
            0,
        ))
    }

    pub fn read_bound_param_scalar(&mut self, kind: u8, offset: u16) -> u8 {
        let bank = read_scalar_spec(kind).expect("scalar read kind").0.bank();
        let dst = self.alloc_for_bank(bank);
        let [o0, o1] = offset.to_le_bytes();
        self.push_words2(
            pack_b4(OP_READ_BOUND_PARAM, kind, dst, 0),
            pack_b4(o0, o1, 0, 0),
        );
        dst
    }

    pub fn read_bound_param_scalar_dyn(&mut self, kind: u8, offset_reg: u8) -> u8 {
        let bank = read_scalar_spec(kind).expect("scalar read kind").0.bank();
        let dst = self.alloc_for_bank(bank);
        self.push_words2(
            pack_b4(OP_READ_BOUND_PARAM, kind | READ_FLAG_DYN_OFFSET, dst, 0),
            pack_b4(offset_reg, 0, 0, 0),
        );
        dst
    }

    pub fn read_bound_param_bytes(&mut self, offset: u16, len: u16) -> u8 {
        let dst = self.alloc_bytes();
        let [o0, o1] = offset.to_le_bytes();
        let [l0, l1] = len.to_le_bytes();
        self.push_words2(
            pack_b4(OP_READ_BOUND_PARAM, READ_BYTES, dst, 0),
            pack_b4(o0, o1, l0, l1),
        );
        dst
    }

    pub fn read_bound_param_bytes_dyn(
        &mut self,
        offset_reg: u8,
        len_reg_or_static: Result<u8, u16>,
    ) -> u8 {
        let dst = self.alloc_bytes();
        let mut sub_flags = READ_BYTES | READ_FLAG_DYN_OFFSET;
        let (l0, l1) = match len_reg_or_static {
            Ok(len_reg) => {
                sub_flags |= READ_FLAG_DYN_LEN;
                (len_reg, 0)
            }
            Err(static_len) => {
                let [a, b] = static_len.to_le_bytes();
                (a, b)
            }
        };
        self.push_words2(
            pack_b4(OP_READ_BOUND_PARAM, sub_flags, dst, 0),
            pack_b4(offset_reg, 0, l0, l1),
        );
        dst
    }

    pub fn read_grant_state(&mut self, kind: u8, offset: u16) -> u8 {
        let bank = read_scalar_spec(kind).expect("scalar read kind").0.bank();
        let dst = self.alloc_for_bank(bank);
        let [o0, o1] = offset.to_le_bytes();
        self.push_words2(
            pack_b4(OP_READ_GRANT_STATE, kind, dst, 0),
            pack_b4(o0, o1, 0, 0),
        );
        dst
    }

    pub fn write_grant_state(&mut self, kind: u8, offset: u16, src_reg: u8) -> usize {
        let [o0, o1] = offset.to_le_bytes();
        self.push_words2(
            pack_b4(OP_WRITE_GRANT_STATE, kind, src_reg, 0),
            pack_b4(o0, o1, 0, 0),
        )
    }

    pub fn dutch_bounty(
        &mut self,
        min_w64: u8,
        max_w64: u8,
        dur_w64: u8,
        explicit_ready_w64: Option<u8>,
    ) -> u8 {
        let dst = self.alloc_w64();
        let (flags, ready_field) = match explicit_ready_w64 {
            Some(r) => (DUTCH_FLAG_EXPLICIT_READY_SLOT, r),
            None => (0, 0),
        };
        self.push_words2(
            pack_b4(OP_DUTCH_BOUNTY, flags, dst, min_w64),
            pack_b4(max_w64, dur_w64, ready_field, 0),
        );
        dst
    }

    // ---- Mutable table accessors for negative tests ----

    pub fn code_mut(&mut self) -> &mut Vec<u32> {
        &mut self.code
    }
    pub fn accounts_mut(&mut self) -> (&mut Vec<AccountConstraint>, &mut Vec<AccountConstraint>) {
        (&mut self.fixed, &mut self.row)
    }
    pub fn inputs_mut(&mut self) -> (&mut Vec<InputDescriptor>, &mut Vec<InputDescriptor>) {
        (&mut self.inputs, &mut self.row_inputs)
    }
    pub fn consts_u64_mut(&mut self) -> &mut Vec<ConstU64> {
        &mut self.consts_u64
    }
    pub fn cpis_mut(&mut self) -> &mut Vec<CpiDescriptor> {
        &mut self.cpis
    }
    pub fn cpi_accounts_mut(&mut self) -> &mut Vec<CpiAccountRecord> {
        &mut self.cpi_accounts
    }
    pub fn segments_mut(&mut self) -> &mut Vec<DataSegment> {
        &mut self.segments
    }
    pub fn pubkeys_mut(&mut self) -> &mut Vec<PubkeyRecord> {
        &mut self.pubkeys
    }
    pub fn blob_mut(&mut self) -> &mut Vec<u8> {
        &mut self.blob
    }

    fn push_segment(&mut self, segment: Segment) -> u16 {
        let (record, width) = match segment {
            Segment::Literal((offset, len)) => (
                DataSegment {
                    kind: DATA_LITERAL,
                    register: NO_INDEX,
                    offset_le: offset.to_le_bytes(),
                    len_le: len.to_le_bytes(),
                },
                len,
            ),
            Segment::Register(kind, register) => (
                DataSegment {
                    kind,
                    register,
                    offset_le: [0; 2],
                    len_le: [0; 2],
                },
                segment_width(kind),
            ),
        };
        self.segments.push(record);
        width
    }

    /// Serializes the program into canonical `BVM2` bytes with exact precomputed section offsets.
    pub fn build(&self) -> Result<Vec<u8>, TemplateError> {
        let header = ProgramHeader::new(
            self.flags,
            self.fixed.len() as u8,
            self.row.len() as u8,
            self.batch_min,
            self.batch_max,
            self.inputs.len() as u8,
            self.row_inputs.len() as u8,
            self.account_groups,
            self.max_w64,
            self.max_w128,
            self.max_pk,
            self.max_bytes,
            self.carry_limit_w64,
            self.carry_limit_w128,
            self.carry_limit_pk,
            self.carry_limit_bytes,
            self.consts_u64.len() as u8,
            self.cpis.len() as u8,
            self.pubkeys.len() as u8,
            u16::try_from(self.code.len()).map_err(|_| TemplateError::CountOverflow)?,
            u16::try_from(self.cpi_accounts.len()).map_err(|_| TemplateError::CountOverflow)?,
            u16::try_from(self.segments.len()).map_err(|_| TemplateError::CountOverflow)?,
            u16::try_from(self.blob.len()).map_err(|_| TemplateError::CountOverflow)?,
        )?;

        let mut bytes = Vec::with_capacity(header.off_blob() + header.blob_len());
        bytes.extend_from_slice(header.as_bytes());
        for c in self.fixed.iter().chain(self.row.iter()) {
            bytes.extend_from_slice(c.as_bytes());
        }
        for inp in self.inputs.iter().chain(self.row_inputs.iter()) {
            bytes.extend_from_slice(inp.as_bytes());
        }
        for c in &self.consts_u64 {
            bytes.extend_from_slice(c.as_bytes());
        }
        for &word in &self.code {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for cpi in &self.cpis {
            bytes.extend_from_slice(cpi.as_bytes());
        }
        for acct in &self.cpi_accounts {
            bytes.extend_from_slice(acct.as_bytes());
        }
        for seg in &self.segments {
            bytes.extend_from_slice(seg.as_bytes());
        }
        for pk in &self.pubkeys {
            bytes.extend_from_slice(pk.as_bytes());
        }
        bytes.extend_from_slice(&self.blob);
        if bytes.len() > MAX_TEMPLATE_PAYLOAD_LEN {
            return Err(TemplateError::PayloadTooLarge(bytes.len()));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_verifies_and_disassembles_system_transfer() {
        let mut b = ProgramBuilder::new();
        let system = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(SYSTEM_PROGRAM_ADDRESS),
            None,
            0,
        );
        let source = b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let dest = b.account(ACCOUNT_WRITABLE, None, None, 0);
        let amount_in = b.input(INPUT_U64, 0);
        let amount = b.load_input(amount_in);
        let disc = b.blob(&[2, 0, 0, 0]);
        let cpi = b.cpi(
            system,
            &[
                (source, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (dest, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(disc),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        b.invoke(cpi, None);

        let bytes = b.build().expect("builds");
        let view = ProgramView::parse(&bytes).expect("parses");
        let manifest = view
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
            .expect("verifies");
        assert_eq!(manifest.max_expanded_cpis, 1);
        assert_eq!(manifest.max_cpi_accounts, 2);
        assert_eq!(manifest.max_cpi_data_len(), 12);
        assert_eq!(manifest.pinned_callee_count, 1);
        assert_ne!(manifest.cap_flags() & CAP_ALL_PROGRAMS_PINNED, 0);
        assert_ne!(manifest.cap_flags() & CAP_NO_SELF_REENTRY, 0);
        assert_ne!(manifest.cap_flags() & CAP_STRICT_READONLY_COMPLETE, 0);
        assert_ne!(manifest.cap_flags() & CAP_IMMUTABLE, 0);
        assert_ne!(manifest.cap_flags() & CAP_DELEGATES_SIGNER_TO_CPI, 0);

        let text = disassemble(&view, Some(&manifest));
        assert!(text.contains("; BVM2 v2"));
        assert!(text.contains("; MANIFEST"));
        assert!(text.contains("LOAD_INPUT w0, i0"));
        assert!(text.contains("INVOKE cpi0"));
    }

    #[test]
    fn builds_and_verifies_structured_if_else_and_carried_loop() {
        let mut b = ProgramBuilder::new();
        let cond_in = b.input(INPUT_BOOL, 0);
        let cond = b.load_input(cond_in);
        let acc = b.const_u64(0);
        let one = b.const_u64(1);
        let count = b.const_u64(3);
        b.mark_carry_limits();

        b.repeat(count, 5, |body| {
            let idx = body.loop_index();
            let done = body.cmp64_imm(CMP_GTE, idx, 4);
            body.break_if(done);
            body.if_else(
                cond,
                |t| {
                    let sum = t.alu64(ALU64_ADD_U64, acc, idx);
                    t.mov(BANK_W64, acc, sum);
                },
                |e| {
                    let sum = e.alu64(ALU64_ADD_U64, acc, one);
                    e.mov(BANK_W64, acc, sum);
                },
            );
        });
        let check = b.cmp64_imm(CMP_GTE, acc, 0);
        b.require(check);

        let bytes = b.build().expect("builds");
        let view = ProgramView::parse(&bytes).expect("parses");
        let manifest = view
            .verify(&BALLISTA_PROGRAM_ADDRESS, 0, None)
            .expect("verifies");
        assert_eq!(manifest.max_expanded_cpis, 0);
        assert_ne!(manifest.cap_flags() & CAP_ZERO_CPI, 0);
        let text = disassemble(&view, Some(&manifest));
        assert!(text.contains("REPEAT"));
        assert!(text.contains("BREAK_IF"));
        assert!(text.contains("IF "));
        assert!(text.contains("ELSE skip="));
        assert!(text.contains("ENDIF"));
    }
}
