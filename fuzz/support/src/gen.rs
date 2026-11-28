//! Builds near-valid `BVM2` programs with `ProgramBuilder` from a stream of choices.
//!
//! Exercises all 42 `BVM2` opcodes (including Phase 2 `PolicyVault` / `Grant` / `OP_DUTCH_BOUNTY`
//! extensions), all 4 typed register banks + `carry_limit_*` partitioning, `AccountConstraint` v2
//! (2-owner pins, 1..=8B discriminators, `DYNAMIC_WRITABLE`, `STRICT_READONLY`, `VAULT_SIGNER`),
//! all 10 input types, `IF`/`ELSE`/`ENDIF`, `FOREACH`/`REPEAT`, `BREAK_IF`, `SIGNED_DELTA`,
//! `REVALIDATE_ACCOUNT`, `READ_BYTES`/`SLICE_BYTES`/`CAPTURE_RETURN_DATA`, `SHA256`,
//! `VERIFY_MERKLE`, `GUARD_SIGNER_GROUP`, CPIs (`OP_INVOKE` and `OP_INVOKE_VAULT_SIGNED`) with
//! every privilege & group forwarding, PDAs, introspection, `EMIT`, and `SET_RETURN_DATA`.

use ballista_common::template::{
    ProgramBuilder, Segment, ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER,
    ACCOUNT_STRICT_READONLY, ACCOUNT_VAULT_SIGNER, ACCOUNT_WRITABLE, ALU128_ABS_I128,
    ALU128_ADD_I128, ALU128_ADD_U128, ALU128_BIT_AND_U128, ALU128_CAST_I128_TO_I64,
    ALU128_CAST_U128_TO_U64, ALU128_CAST_U64_TO_U128, ALU128_DIV_U128, ALU128_MAX_U128,
    ALU128_MIN_U128, ALU128_MUL_U128, ALU128_NEG_I128, ALU128_SHL_U128, ALU128_SHR_U128,
    ALU128_SUB_U128, ALU64_ABS_I64, ALU64_ADD_I64, ALU64_ADD_U64, ALU64_BIT_AND_U64,
    ALU64_BIT_OR_U64, ALU64_BIT_XOR_U64, ALU64_BOOL_AND, ALU64_BOOL_NOT, ALU64_BOOL_OR,
    ALU64_CAST_I64_TO_U64, ALU64_CAST_U64_TO_I64, ALU64_DIV_I64, ALU64_DIV_U64, ALU64_MAX_I64,
    ALU64_MAX_U64, ALU64_MIN_I64, ALU64_MIN_U64, ALU64_MUL_I64, ALU64_MUL_U64, ALU64_NEG_I64,
    ALU64_REM_I64, ALU64_REM_U64, ALU64_SHL_U64, ALU64_SHR_U64, ALU64_SUB_I64, ALU64_SUB_U64,
    BANK_BYTES, BANK_PK, BANK_W128, BANK_W64, CLOCK_EPOCH, CLOCK_SLOT, CLOCK_UNIX_TIMESTAMP,
    CMP_FLAG_BOOL, CMP_FLAG_SIGNED, CMP_GT, CMP_GTE, DATA_REG_BOOL, DATA_REG_BYTES, DATA_REG_I128,
    DATA_REG_I32, DATA_REG_I64, DATA_REG_PUBKEY, DATA_REG_U128, DATA_REG_U16, DATA_REG_U32,
    DATA_REG_U64, DATA_REG_U8, DELTA_I64_TO_I128, DELTA_U128_TO_I128, DELTA_U64_TO_I128,
    DELTA_U64_TO_I64, GUARD_FLAG_ALLOW_SIGNER_WRITABLE, GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
    INPUT_BOOL, INPUT_BYTES, INPUT_I32, INPUT_I64, INPUT_PUBKEY, INPUT_U128, INPUT_U16, INPUT_U32,
    INPUT_U64, INPUT_U8, INSTRUCTIONS_SYSVAR_ID, ITERATION_ACCOUNT_BIT, IX_META_ACCT_COUNT,
    IX_META_ACCT_FLAGS, IX_META_ACCT_KEY, IX_META_COUNT, IX_META_CURRENT_IDX, IX_META_DATA_LEN,
    IX_META_PROGRAM, MUL_DIV_FLAG_IS_U128, MUL_DIV_FLAG_ROUND_UP, NO_INDEX,
    PROGRAM_FLAG_EMIT_EVENT, READ_BOOL, READ_I128, READ_I32, READ_I64, READ_PUBKEY, READ_U128,
    READ_U16, READ_U32, READ_U64, READ_U8, SYSTEM_PROGRAM_ADDRESS, TOKEN_2022_PROGRAM_ADDRESS,
    TOKEN_PROGRAM_ADDRESS,
};

use crate::mutate::Source;

/// One operand pick in this many intentionally ignores types/bounds so `verify` sees invalid cases too.
pub const SLOPPY: usize = 64;

const MAX_W64: u8 = 54;
const MAX_W128: u8 = 26;
const MAX_PK: u8 = 26;
const MAX_BYTES: u8 = 26;
const MAX_CODE_WORDS: usize = 700;
const MAX_CPIS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Bool,
    U64,
    I64,
    U128,
    I128,
    Pubkey,
    Bytes(usize),
}

impl Kind {
    fn same_type(self, other: Kind) -> bool {
        match (self, other) {
            (Kind::Bytes(_), Kind::Bytes(_)) => true,
            _ => self == other,
        }
    }
}

const SCALAR_READS: [u8; 10] = [
    READ_BOOL,
    READ_U8,
    READ_U16,
    READ_U32,
    READ_I32,
    READ_U64,
    READ_I64,
    READ_U128,
    READ_I128,
    READ_PUBKEY,
];

fn read_kind(kind: u8) -> (Kind, u32) {
    match kind {
        READ_BOOL => (Kind::Bool, 1),
        READ_U8 => (Kind::U64, 1),
        READ_U16 => (Kind::U64, 2),
        READ_U32 => (Kind::U64, 4),
        READ_I32 => (Kind::I64, 4),
        READ_U64 => (Kind::U64, 8),
        READ_I64 => (Kind::I64, 8),
        READ_U128 => (Kind::U128, 16),
        READ_I128 => (Kind::I128, 16),
        _ => (Kind::Pubkey, 32),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scope {
    Root,
    Rows,
    Count,
}

#[derive(Clone, Copy, Debug)]
struct Declared {
    reference: u8,
    flags: u8,
    min_len: u32,
}

#[derive(Default)]
struct Accounts {
    fixed: Vec<Declared>,
    row: Vec<Declared>,
    sysvar: Option<u8>,
}

impl Accounts {
    fn visible(&self, scope: Scope) -> Vec<Declared> {
        let mut all = self.fixed.clone();
        if scope == Scope::Rows {
            all.extend(self.row.iter().copied());
        }
        all
    }
}

#[derive(Clone, Default)]
struct Pool {
    w64: Vec<(u8, Kind, bool)>,
    w128: Vec<(u8, Kind, bool)>,
    pk: Vec<(u8, Kind, bool)>,
    bytes: Vec<(u8, usize, bool)>,
}

impl Pool {
    fn push(&mut self, reg: u8, kind: Kind) {
        self.push_tainted(reg, kind, false);
    }

    fn push_tainted(&mut self, reg: u8, kind: Kind, tainted: bool) {
        match kind {
            Kind::Bool | Kind::U64 | Kind::I64 => self.w64.push((reg, kind, tainted)),
            Kind::U128 | Kind::I128 => self.w128.push((reg, kind, tainted)),
            Kind::Pubkey => self.pk.push((reg, kind, tainted)),
            Kind::Bytes(len) => self.bytes.push((reg, len, tainted)),
        }
    }

    fn kind_in(&self, bank: u8, reg: u8) -> Option<Kind> {
        match bank {
            BANK_W64 => self.w64.iter().rev().find(|(r, _, _)| *r == reg).map(|(_, k, _)| *k),
            BANK_W128 => self.w128.iter().rev().find(|(r, _, _)| *r == reg).map(|(_, k, _)| *k),
            BANK_PK => self.pk.iter().rev().find(|(r, _, _)| *r == reg).map(|(_, k, _)| *k),
            BANK_BYTES => self
                .bytes
                .iter()
                .rev()
                .find(|(r, _, _)| *r == reg)
                .map(|(_, len, _)| Kind::Bytes(*len)),
            _ => None,
        }
    }

    fn is_tainted(&self, bank: u8, reg: u8) -> bool {
        match bank {
            BANK_W64 => self.w64.iter().rev().find(|(r, _, _)| *r == reg).is_some_and(|(_, _, t)| *t),
            BANK_W128 => self.w128.iter().rev().find(|(r, _, _)| *r == reg).is_some_and(|(_, _, t)| *t),
            BANK_PK => self.pk.iter().rev().find(|(r, _, _)| *r == reg).is_some_and(|(_, _, t)| *t),
            BANK_BYTES => self.bytes.iter().rev().find(|(r, _, _)| *r == reg).is_some_and(|(_, _, t)| *t),
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
struct Descriptor {
    index: u8,
    /// `(bank, reg, kind)` required by its data segments.
    registers: Vec<(u8, u8, Kind)>,
    rows: bool,
    vault_signed: bool,
    /// `(account_ref, group)` pairs requiring a dominating `GUARD_SIGNER_GROUP` if group != NONE.
    guarded_signers: Vec<(u8, u8)>,
}

struct Gen<'s, S: Source> {
    s: &'s mut S,
    b: ProgramBuilder,
    accounts: Accounts,
    fixed_inputs: Vec<(u8, Kind)>,
    row_inputs: Vec<(u8, Kind)>,
    groups: u8,
    cpis: usize,
    max_rows: usize,
    descriptors: Vec<Descriptor>,
    cpi_heavy: bool,
    invoked_root: bool,
    vault_mode: bool,
    vault_slot: Option<Declared>,
    emitted_vault_invoke: bool,
}

/// Builds a near-valid `BVM2` program from `s` (including Phase 2 `PolicyVault` programs ~20% of
/// the time). Returns `None` if it exceeds the payload limit.
pub fn program(s: &mut impl Source) -> Option<Vec<u8>> {
    let vault_mode = s.chance(1, 5);
    build_program(s, vault_mode)
}

/// Builds a near-valid Phase 2 `CAP_VAULT_ELIGIBLE` `PolicyVault` program from `s`.
pub fn vault_program(s: &mut impl Source) -> Option<Vec<u8>> {
    build_program(s, true)
}

fn build_program(s: &mut impl Source, vault_mode: bool) -> Option<Vec<u8>> {
    let mut g = Gen {
        s,
        b: ProgramBuilder::new(),
        accounts: Accounts::default(),
        fixed_inputs: Vec::new(),
        row_inputs: Vec::new(),
        groups: 0,
        cpis: 0,
        max_rows: 0,
        descriptors: Vec::new(),
        cpi_heavy: false,
        invoked_root: false,
        vault_mode,
        vault_slot: None,
        emitted_vault_invoke: false,
    };
    g.declare();
    g.body();
    g.b.build().ok()
}

impl<S: Source> Gen<'_, S> {
    fn sloppy(&mut self) -> bool {
        self.s.chance(1, SLOPPY)
    }

    fn room(&self) -> bool {
        self.b.regs_w64_count() < MAX_W64
            && self.b.regs_w128_count() < MAX_W128
            && self.b.regs_pk_count() < MAX_PK
            && self.b.regs_bytes_count() < MAX_BYTES
            && self.b.pc() < MAX_CODE_WORDS
    }

    fn declare(&mut self) {
        if self.s.chance(1, 4) {
            self.b.flags(PROGRAM_FLAG_EMIT_EVENT);
        }
        if self.s.chance(1, 3) {
            let r = self.b.account(
                ACCOUNT_STRICT_READONLY,
                Some(INSTRUCTIONS_SYSVAR_ID),
                None,
                0,
            );
            self.accounts.sysvar = Some(r);
            self.accounts.fixed.push(Declared {
                reference: r,
                flags: ACCOUNT_STRICT_READONLY,
                min_len: 0,
            });
        }
        self.cpi_heavy = self.s.chance(1, 3);
        let programs = self.s.below(3) + usize::from(self.cpi_heavy || self.vault_mode);
        for index in 0..programs {
            let key = if index == 0 && self.s.chance(1, 2) {
                SYSTEM_PROGRAM_ADDRESS
            } else {
                [0x40 + index as u8; 32]
            };
            let flags = ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY;
            let r = self.b.account(flags, Some(key), None, 0);
            self.accounts.fixed.push(Declared {
                reference: r,
                flags,
                min_len: 0,
            });
            if self.s.chance(1, 4) {
                let alias_flags = [
                    ACCOUNT_STRICT_READONLY,
                    ACCOUNT_WRITABLE,
                    ACCOUNT_SIGNER,
                    ACCOUNT_DYNAMIC_WRITABLE,
                ][self.s.below(4)];
                let alias = self.b.account(alias_flags, Some(key), None, 0);
                self.accounts.fixed.push(Declared {
                    reference: alias,
                    flags: alias_flags,
                    min_len: 0,
                });
            }
        }
        // In vault mode, declare a fixed ACCOUNT_VAULT_SIGNER slot (never combined with SIGNER/EXEC).
        if self.vault_mode {
            let writability = [
                ACCOUNT_WRITABLE,
                ACCOUNT_WRITABLE,
                ACCOUNT_STRICT_READONLY,
                ACCOUNT_DYNAMIC_WRITABLE,
                0u8,
            ][self.s.below(5)];
            let vflags = ACCOUNT_VAULT_SIGNER | writability;
            let v = self
                .b
                .account(vflags, None, Some(SYSTEM_PROGRAM_ADDRESS), 0);
            let decl = Declared {
                reference: v,
                flags: vflags,
                min_len: 0,
            };
            self.vault_slot = Some(decl);
            self.accounts.fixed.push(decl);
        }
        // Always ensure at least 1 signer + 1 strict-readonly data account.
        let signer_owner = self.vault_mode.then_some(SYSTEM_PROGRAM_ADDRESS);
        let signer = self
            .b
            .account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, signer_owner, 0);
        self.accounts.fixed.push(Declared {
            reference: signer,
            flags: ACCOUNT_SIGNER | ACCOUNT_WRITABLE,
            min_len: 0,
        });
        for _ in 0..1 + self.s.below(4) {
            let (flags, min_len, owner_a, owner_b, disc) = self.data_account();
            let disc_ref = disc.as_ref().map(|(off, bytes)| (*off, bytes.as_slice()));
            let r = self
                .b
                .account_full(flags, None, owner_a, owner_b, min_len, disc_ref);
            self.accounts.fixed.push(Declared {
                reference: r,
                flags,
                min_len,
            });
        }

        if self.s.chance(1, 2) {
            let stride = 1 + self.s.below(3);
            for _ in 0..stride {
                let (mut flags, min_len, owner_a, owner_b, disc) = self.data_account();
                if !self.vault_mode && self.s.chance(1, 5) {
                    flags |= ACCOUNT_EXECUTABLE;
                }
                let disc_ref = disc.as_ref().map(|(off, bytes)| (*off, bytes.as_slice()));
                let r = self
                    .b
                    .row_account_full(flags, None, owner_a, owner_b, min_len, disc_ref);
                self.accounts.row.push(Declared {
                    reference: r,
                    flags,
                    min_len,
                });
            }
            let max_room = (64usize.saturating_sub(self.accounts.fixed.len())) / stride;
            let max = (1 + self.s.below(5)).min(max_room.max(1)) as u8;
            let min = self.s.below(max as usize + 1) as u8;
            self.b.batch(max, min);
            self.max_rows = max as usize;
        }

        for _ in 0..self.s.below(5) {
            let (ty, kind, max_len) = self.input_type();
            let idx = self.b.input(ty, max_len);
            self.fixed_inputs.push((idx, kind));
        }
        if !self.accounts.row.is_empty() {
            for _ in 0..self.s.below(3) {
                let (ty, kind, max_len) = self.input_type();
                let idx = self.b.row_input(ty, max_len);
                self.row_inputs.push((idx, kind));
            }
        }

        self.groups = self.s.below(3) as u8;
        self.b.account_groups(self.groups);
    }

    #[allow(clippy::type_complexity)]
    fn data_account(&mut self) -> (u8, u32, Option<[u8; 32]>, Option<[u8; 32]>, Option<(u16, Vec<u8>)>) {
        // Mutually exclusive writability modes.
        let writability = [
            0u8,
            ACCOUNT_WRITABLE,
            ACCOUNT_DYNAMIC_WRITABLE,
            ACCOUNT_STRICT_READONLY,
            ACCOUNT_STRICT_READONLY,
        ][self.s.below(5)];
        let signer = if self.s.chance(1, 4) { ACCOUNT_SIGNER } else { 0 };
        let flags = writability | signer;
        let min_len = [0u32, 8, 32, 64, 165][self.s.below(5)];
        let (owner_a, owner_b) = match self.s.below(if self.vault_mode { 3 } else { 4 }) {
            0 => (Some(TOKEN_PROGRAM_ADDRESS), Some(TOKEN_2022_PROGRAM_ADDRESS)),
            1 => (Some(TOKEN_PROGRAM_ADDRESS), None),
            2 => (Some([0x77; 32]), None),
            _ => (None, None),
        };
        let disc = if min_len >= 8 && self.s.chance(1, 3) {
            let len = 1 + self.s.below(8);
            let bytes = (0..len).map(|_| self.s.byte()).collect();
            Some((0u16, bytes))
        } else {
            None
        };
        (flags, min_len, owner_a, owner_b, disc)
    }

    fn input_type(&mut self) -> (u8, Kind, u16) {
        match self.s.below(10) {
            0 => (INPUT_BOOL, Kind::Bool, 0),
            1 => (INPUT_U8, Kind::U64, 0),
            2 => (INPUT_U16, Kind::U64, 0),
            3 => (INPUT_U32, Kind::U64, 0),
            4 => (INPUT_I32, Kind::I64, 0),
            5 => (INPUT_U64, Kind::U64, 0),
            6 => (INPUT_I64, Kind::I64, 0),
            7 => (INPUT_U128, Kind::U128, 0),
            8 => (INPUT_PUBKEY, Kind::Pubkey, 0),
            _ => {
                let max_len = 4 + self.s.below(45) as u16;
                (INPUT_BYTES, Kind::Bytes(max_len as usize), max_len)
            }
        }
    }

    fn body(&mut self) {
        let mut pool = Pool::default();

        // Seed all 4 register banks at slot 0.. (unconditionally initialized before loops).
        let seed_u64 = self.b.const_u64(self.s.word() % 1_000);
        let seed_i64 = self.b.const_i64((self.s.word() as i32) as i64);
        let seed_bool = self.b.const_bool(true);
        let seed_u128 = self.b.const_u128(self.s.word() as u128);
        let seed_i128 = self.b.const_i128((self.s.word() as i32) as i128);
        let seed_pk = self.b.const_pubkey([self.s.byte(); 32]);
        let seed_bytes_raw: Vec<u8> = (0..16).map(|_| self.s.byte()).collect();
        let seed_bytes = self.b.const_bytes(&seed_bytes_raw);

        pool.push(seed_u64, Kind::U64);
        pool.push(seed_i64, Kind::I64);
        pool.push(seed_bool, Kind::Bool);
        pool.push(seed_u128, Kind::U128);
        pool.push(seed_i128, Kind::I128);
        pool.push(seed_pk, Kind::Pubkey);
        pool.push(seed_bytes, Kind::Bytes(seed_bytes_raw.len()));

        let root_ops = 1 + self.s.below(7);
        for _ in 0..root_ops {
            self.operation(Scope::Root, &mut pool, 1);
        }
        if self.vault_mode && !self.emitted_vault_invoke && self.room() {
            self.invoke_vault(Scope::Root, &mut pool, 1);
        }

        // Snapshot carried boundary BEFORE any IF/ELSE (all regs allocated above are
        // unconditionally initialized!).
        self.b.mark_carry_limits();
        let carry_pool = pool.clone();

        if self.s.chance(1, 2) && self.room() {
            self.emit_if(Scope::Root, &pool, 1);
        }

        let batched = !self.accounts.row.is_empty();
        let loops = if batched {
            1 + self.s.below(2)
        } else {
            self.s.below(3)
        };
        let forced = self.s.below(loops.max(1));
        for index in 0..loops {
            let rows = batched && (index == forced || self.s.chance(1, 2));
            self.emit_loop(rows, &carry_pool, seed_u64, seed_bytes);
        }

        if self.s.chance(1, 3) && self.room() {
            let count = 1 + self.s.below(3);
            let parts = self.parts(&carry_pool, count, false);
            self.b.set_return_data(&parts);
        }
    }

    fn emit_if(&mut self, scope: Scope, pool: &Pool, passes: usize) {
        let Some(cond) = self.pick_w64_clean(pool, Kind::Bool) else {
            return;
        };
        let mut then_pool = pool.clone();
        if self.s.chance(1, 2) {
            let if_pc = self.b.push_word(ballista_common::template::pack_b4(
                ballista_common::template::OP_IF,
                cond,
                0,
                0,
            ));
            let start = self.b.pc();
            for _ in 0..1 + self.s.below(3) {
                self.operation(scope, &mut then_pool, passes);
            }
            if self.b.pc() == start {
                self.b.require(cond);
            }
            let endif_pc = self.b.push_word(ballista_common::template::pack_b4(
                ballista_common::template::OP_ENDIF,
                0,
                0,
                0,
            ));
            let skip = (endif_pc + 1 - if_pc) as u16;
            let [s0, s1] = skip.to_le_bytes();
            self.b.code_mut()[if_pc] = ballista_common::template::pack_b4(
                ballista_common::template::OP_IF,
                cond,
                s0,
                s1,
            );
        } else {
            let mut else_pool = pool.clone();
            let cpis_before = self.cpis;
            let if_pc = self.b.push_word(ballista_common::template::pack_b4(
                ballista_common::template::OP_IF,
                cond,
                0,
                0,
            ));
            let start_then = self.b.pc();
            for _ in 0..1 + self.s.below(3) {
                self.operation(scope, &mut then_pool, passes);
            }
            if self.b.pc() == start_then {
                self.b.require(cond);
            }
            let cpis_then = self.cpis;
            let else_pc = self.b.push_word(ballista_common::template::pack_b4(
                ballista_common::template::OP_ELSE,
                0,
                0,
                0,
            ));
            let if_skip = (else_pc + 1 - if_pc) as u16;
            let [i0, i1] = if_skip.to_le_bytes();
            self.b.code_mut()[if_pc] = ballista_common::template::pack_b4(
                ballista_common::template::OP_IF,
                cond,
                i0,
                i1,
            );
            self.cpis = cpis_before;
            let start_else = self.b.pc();
            for _ in 0..1 + self.s.below(3) {
                self.operation(scope, &mut else_pool, passes);
            }
            if self.b.pc() == start_else {
                self.b.require(cond);
            }
            self.cpis = cpis_then.max(self.cpis);
            let endif_pc = self.b.push_word(ballista_common::template::pack_b4(
                ballista_common::template::OP_ENDIF,
                0,
                0,
                0,
            ));
            let else_skip = (endif_pc + 1 - else_pc) as u16;
            let [e0, e1] = else_skip.to_le_bytes();
            self.b.code_mut()[else_pc] = ballista_common::template::pack_b4(
                ballista_common::template::OP_ELSE,
                0,
                e0,
                e1,
            );
        }
    }

    fn emit_loop(&mut self, rows: bool, carry_pool: &Pool, seed_u64: u8, seed_bytes: u8) {
        if !self.room() {
            return;
        }
        self.b.reset_scratch_to_carry_limits();
        let (scope, passes, repeat_hdr) = if rows {
            (Scope::Rows, self.max_rows.max(1), None)
        } else {
            let max = if self.cpi_heavy {
                [2usize, 4, 8, 12, 16, 20][self.s.below(6)]
            } else {
                1 + self.s.below(5)
            };
            let count = self.pick_w64_clean(carry_pool, Kind::U64).unwrap_or(seed_u64);
            (Scope::Count, max, Some((count, max as u8)))
        };

        let hdr_pc = match repeat_hdr {
            Some((count, max_passes)) => self.b.push_words2(
                ballista_common::template::pack_b4(
                    ballista_common::template::OP_REPEAT,
                    count,
                    max_passes,
                    0,
                ),
                0,
            ),
            None => self.b.push_word(ballista_common::template::pack_b4(
                ballista_common::template::OP_FOREACH,
                0,
                0,
                0,
            )),
        };
        let body_start = self.b.pc();
        let mut inner = carry_pool.clone();
        for _ in 0..1 + self.s.below(5) {
            self.operation(scope, &mut inner, passes);
        }
        if self.room() {
            let step = self.b.loop_index();
            inner.push(step, Kind::U64);
            // Update carried `seed_u64` in place.
            let sum = self.b.alu64(ALU64_ADD_U64, seed_u64, step);
            self.b.mov(BANK_W64, seed_u64, sum);
            if self.s.chance(1, 3) && self.room() {
                let cond = self.b.cmp64_imm(CMP_GT, step, 0);
                let same = self.b.select(BANK_BYTES, cond, seed_bytes, seed_bytes);
                self.b.mov(BANK_BYTES, seed_bytes, same);
            }
            if self.s.chance(1, 3) && self.room() {
                let stop = self.b.cmp64_imm(CMP_GTE, step, 2);
                self.b.break_if(stop);
            }
            if self.s.chance(1, 3) && self.room() {
                self.emit_if(scope, &inner, passes);
            }
        }
        if self.b.pc() == body_start {
            let ok = self.b.const_bool(true);
            self.b.require(ok);
        }
        let body_words = (self.b.pc() - body_start) as u16;
        let [b0, b1] = body_words.to_le_bytes();
        match repeat_hdr {
            Some(_) => {
                self.b.code_mut()[hdr_pc + 1] = ballista_common::template::pack_b4(b0, b1, 0, 0);
            }
            None => {
                self.b.code_mut()[hdr_pc] = ballista_common::template::pack_b4(
                    ballista_common::template::OP_FOREACH,
                    0,
                    b0,
                    b1,
                );
            }
        }
    }

    // ---- Operand helpers ---------------------------------------------------------------------

    fn pick_w64(&mut self, pool: &Pool, wanted: Kind) -> Option<u8> {
        if self.sloppy() {
            return Some(self.s.below(self.b.regs_w64_count() as usize + 1) as u8);
        }
        let matching: Vec<u8> = pool
            .w64
            .iter()
            .filter(|(_, k, _)| *k == wanted)
            .map(|(r, _, _)| *r)
            .collect();
        self.s.pick(&matching)
    }

    fn pick_w64_clean(&mut self, pool: &Pool, wanted: Kind) -> Option<u8> {
        if !self.vault_mode {
            return self.pick_w64(pool, wanted);
        }
        if self.sloppy() {
            return Some(self.s.below(self.b.regs_w64_count() as usize + 1) as u8);
        }
        let matching: Vec<u8> = pool
            .w64
            .iter()
            .filter(|(_, k, tainted)| *k == wanted && !*tainted)
            .map(|(r, _, _)| *r)
            .collect();
        self.s.pick(&matching)
    }

    fn pick_w128(&mut self, pool: &Pool, wanted: Kind) -> Option<u8> {
        if self.sloppy() {
            return Some(self.s.below(self.b.regs_w128_count() as usize + 1) as u8);
        }
        let matching: Vec<u8> = pool
            .w128
            .iter()
            .filter(|(_, k, _)| *k == wanted)
            .map(|(r, _, _)| *r)
            .collect();
        self.s.pick(&matching)
    }

    fn pick_pk(&mut self, pool: &Pool) -> Option<u8> {
        if self.sloppy() {
            return Some(self.s.below(self.b.regs_pk_count() as usize + 1) as u8);
        }
        let matching: Vec<u8> = pool.pk.iter().map(|(r, _, _)| *r).collect();
        self.s.pick(&matching)
    }

    fn pick_bytes(&mut self, pool: &Pool) -> Option<(u8, usize)> {
        if self.sloppy() {
            return Some((self.s.below(self.b.regs_bytes_count() as usize + 1) as u8, 16));
        }
        let matching: Vec<(u8, usize)> = pool.bytes.iter().map(|&(r, len, _)| (r, len)).collect();
        self.s.pick(&matching)
    }

    fn account(&mut self, scope: Scope, accepts: impl Fn(&Declared) -> bool) -> Option<Declared> {
        if self.sloppy() {
            let reference = if self.s.chance(1, 2) {
                self.s.below(self.accounts.fixed.len() + 1) as u8
            } else {
                ITERATION_ACCOUNT_BIT | self.s.below(self.accounts.row.len() + 1) as u8
            };
            return Some(Declared {
                reference,
                flags: 0,
                min_len: 0,
            });
        }
        let cands: Vec<Declared> = self
            .accounts
            .visible(scope)
            .into_iter()
            .filter(|d| accepts(d))
            .collect();
        self.s.pick(&cands)
    }

    fn part(&mut self, pool: &Pool, max_width: usize) -> Segment {
        if self.s.chance(1, 3) {
            let len = 1 + self.s.below(max_width.clamp(1, 8));
            let bytes: Vec<u8> = (0..len).map(|_| self.s.byte()).collect();
            return Segment::Literal(self.b.blob(&bytes));
        }
        match self.s.below(6) {
            0 => {
                if let Some(r) = self.pick_w64(pool, Kind::U64) {
                    let kind = [DATA_REG_U8, DATA_REG_U16, DATA_REG_U32, DATA_REG_U64][self.s.below(4)];
                    return Segment::Register(kind, r);
                }
            }
            1 => {
                if let Some(r) = self.pick_w64(pool, Kind::I64) {
                    let kind = if self.s.chance(1, 2) { DATA_REG_I32 } else { DATA_REG_I64 };
                    return Segment::Register(kind, r);
                }
            }
            2 if max_width >= 16 => {
                if let Some(r) = self.pick_w128(pool, Kind::U128) {
                    return Segment::Register(DATA_REG_U128, r);
                }
                if let Some(r) = self.pick_w128(pool, Kind::I128) {
                    return Segment::Register(DATA_REG_I128, r);
                }
            }
            3 if max_width >= 32 => {
                if let Some(r) = self.pick_pk(pool) {
                    return Segment::Register(DATA_REG_PUBKEY, r);
                }
            }
            4 => {
                if let Some(r) = self.pick_w64(pool, Kind::Bool) {
                    return Segment::Register(DATA_REG_BOOL, r);
                }
            }
            _ => {
                let fits: Vec<(u8, usize)> = pool
                    .bytes
                    .iter()
                    .filter(|(_, len, _)| *len <= max_width)
                    .map(|&(r, len, _)| (r, len))
                    .collect();
                if let Some((r, _)) = self.s.pick(&fits) {
                    return Segment::Register(DATA_REG_BYTES, r);
                }
            }
        }
        let len = 1 + self.s.below(max_width.clamp(1, 8));
        let bytes: Vec<u8> = (0..len).map(|_| self.s.byte()).collect();
        Segment::Literal(self.b.blob(&bytes))
    }

    fn parts(&mut self, pool: &Pool, count: usize, tagged: bool) -> Vec<Segment> {
        let mut out = Vec::with_capacity(count + 1);
        if tagged {
            let mut tag: Vec<u8> = (0..4 + self.s.below(4)).map(|_| self.s.byte()).collect();
            if tag.starts_with(b"BEV") && !self.sloppy() {
                tag[0] = b'X';
            }
            out.push(Segment::Literal(self.b.blob(&tag)));
        }
        for _ in 0..count {
            out.push(self.part(pool, 64));
        }
        out
    }

    fn parts_tainted(&self, pool: &Pool, parts: &[Segment]) -> bool {
        parts.iter().any(|part| match *part {
            Segment::Literal(_) => false,
            Segment::Register(kind, reg) => {
                let bank = match kind {
                    DATA_REG_U8 | DATA_REG_U16 | DATA_REG_U32 | DATA_REG_I32 | DATA_REG_U64
                    | DATA_REG_I64 | DATA_REG_BOOL => BANK_W64,
                    DATA_REG_U128 | DATA_REG_I128 => BANK_W128,
                    DATA_REG_PUBKEY => BANK_PK,
                    DATA_REG_BYTES => BANK_BYTES,
                    _ => return false,
                };
                pool.is_tainted(bank, reg)
            }
        })
    }

    fn parts_width(&self, pool: &Pool, parts: &[Segment]) -> usize {
        parts
            .iter()
            .map(|part| match *part {
                Segment::Literal((_, len)) => len as usize,
                Segment::Register(kind, reg) => match kind {
                    DATA_REG_U8 | DATA_REG_BOOL => 1,
                    DATA_REG_U16 => 2,
                    DATA_REG_U32 | DATA_REG_I32 => 4,
                    DATA_REG_U64 | DATA_REG_I64 => 8,
                    DATA_REG_U128 | DATA_REG_I128 => 16,
                    DATA_REG_PUBKEY => 32,
                    DATA_REG_BYTES => match pool.kind_in(BANK_BYTES, reg) {
                        Some(Kind::Bytes(len)) => len,
                        _ => 0,
                    },
                    _ => 0,
                },
            })
            .sum()
    }

    // ---- Operations --------------------------------------------------------------------------

    fn operation(&mut self, scope: Scope, pool: &mut Pool, passes: usize) {
        if !self.room() {
            return;
        }
        if self.cpi_heavy && self.s.chance(1, 2) {
            if self.vault_mode && self.s.chance(1, 2) {
                self.invoke_vault(scope, pool, passes);
            } else {
                self.invoke(scope, pool, passes);
            }
            return;
        }
        let choices = if self.vault_mode { 32 } else { 24 };
        match self.s.below(choices) {
            0 => self.constant(pool),
            1 => self.load_input(scope, pool),
            2 => self.account_meta(scope, pool),
            3 | 4 => self.account_read(scope, pool),
            5 => self.alu64(pool),
            6 => self.alu128(pool),
            7 => self.mul_div_or_pow10(pool),
            8 => self.signed_delta(pool),
            9 => self.comparisons(pool),
            10 => self.select_or_move(pool),
            11 | 12 => self.invoke(scope, pool, passes),
            13 => self.pda(scope, pool, passes),
            14 => self.introspect(pool),
            15 => self.bytes_ops(pool),
            16 => self.crypto_ops(pool),
            17 => self.guard_group(scope, passes),
            18 => self.emit(pool),
            19 => {
                if let Some(cond) = self.pick_w64(pool, Kind::Bool) {
                    self.b.require(cond);
                }
            }
            20 => {
                if let Some(acct) = self.account(scope, |_| true) {
                    self.b.revalidate_account(acct.reference);
                }
            }
            21 => self.capture_return_data(scope, pool),
            22 => self.clock(pool),
            23 => {
                if scope != Scope::Root {
                    let r = self.b.loop_index();
                    pool.push(r, Kind::U64);
                }
            }
            24 => self.grant_meta(pool),
            25 | 26 => self.read_bound_param(pool),
            27 => self.read_grant_state(pool),
            28 => self.write_grant_state(pool),
            29 => self.dutch_bounty(pool),
            _ => self.invoke_vault(scope, pool, passes),
        }
    }

    fn constant(&mut self, pool: &mut Pool) {
        match self.s.below(7) {
            0 => {
                let r = self.b.const_bool(self.s.chance(1, 2));
                pool.push(r, Kind::Bool);
            }
            1 => {
                let r = self.b.const_u64(self.s.word() >> self.s.below(64));
                pool.push(r, Kind::U64);
            }
            2 => {
                let r = self.b.const_i64((self.s.word() as i64) >> self.s.below(64));
                pool.push(r, Kind::I64);
            }
            3 => {
                let r = self.b.const_pubkey([self.s.byte(); 32]);
                pool.push(r, Kind::Pubkey);
            }
            4 => {
                let r = self.b.const_u128(self.s.word() as u128);
                pool.push(r, Kind::U128);
            }
            5 => {
                let r = self.b.const_i128((self.s.word() as i64) as i128);
                pool.push(r, Kind::I128);
            }
            _ => {
                let bytes: Vec<u8> = (0..1 + self.s.below(32)).map(|_| self.s.byte()).collect();
                let r = self.b.const_bytes(&bytes);
                pool.push(r, Kind::Bytes(bytes.len()));
            }
        }
    }

    fn load_input(&mut self, scope: Scope, pool: &mut Pool) {
        let mut all = self.fixed_inputs.clone();
        if scope == Scope::Rows {
            all.extend(self.row_inputs.iter().copied());
        }
        if let Some((idx, kind)) = self.s.pick(&all) {
            let r = self.b.load_input(idx);
            pool.push(r, kind);
        }
    }

    fn account_meta(&mut self, scope: Scope, pool: &mut Pool) {
        if self.groups > 0 && self.s.chance(1, 5) {
            let g = self.s.below(self.groups as usize) as u8;
            let r = self.b.group_len(g);
            pool.push(r, Kind::U64);
            return;
        }
        let Some(acct) = self.account(scope, |_| true) else {
            return;
        };
        let (r, kind) = match self.s.below(6) {
            0 => (self.b.account_key(acct.reference), Kind::Pubkey),
            1 => (self.b.account_owner(acct.reference), Kind::Pubkey),
            2 => (self.b.account_lamports(acct.reference), Kind::U64),
            3 => (self.b.account_data_len(acct.reference), Kind::U64),
            4 => (self.b.account_is_empty(acct.reference), Kind::Bool),
            _ => (self.b.account_is_writable(acct.reference), Kind::Bool),
        };
        pool.push(r, kind);
    }

    fn account_read(&mut self, scope: Scope, pool: &mut Pool) {
        if self.s.chance(1, 4) {
            // READ_BYTES on a STRICT_READONLY account.
            let Some(acct) = self.account(scope, |d| {
                d.flags & ACCOUNT_STRICT_READONLY != 0 && d.min_len >= 4
            }) else {
                return;
            };
            let len = (1 + self.s.below(acct.min_len.min(32) as usize)) as u16;
            let dyn_off = self.s.chance(1, 2);
            let (r, max_len, tainted) = if dyn_off {
                let Some(off) = self.pick_w64(pool, Kind::U64) else {
                    return;
                };
                let t = pool.is_tainted(BANK_W64, off);
                if self.s.chance(1, 2) {
                    (self.b.read_account_bytes_dyn(acct.reference, off, Ok(off)), 1_024, t)
                } else {
                    (
                        self.b.read_account_bytes_dyn(acct.reference, off, Err(len)),
                        len as usize,
                        t,
                    )
                }
            } else {
                let max_off = acct.min_len.saturating_sub(len as u32) as usize;
                let off = self.s.below(max_off + 1) as u16;
                (self.b.read_account_bytes(acct.reference, off, len), len as usize, false)
            };
            pool.push_tainted(r, Kind::Bytes(max_len), tainted);
            return;
        }

        let kind = SCALAR_READS[self.s.below(SCALAR_READS.len())];
        let (ty, width) = read_kind(kind);
        let dyn_off = self.s.chance(1, 3);
        let Some(acct) = self.account(scope, |d| dyn_off || d.min_len >= width) else {
            return;
        };
        let (r, tainted) = if dyn_off {
            let Some(off) = self.pick_w64(pool, Kind::U64) else {
                return;
            };
            let t = pool.is_tainted(BANK_W64, off);
            (self.b.read_account_scalar_dyn(kind, acct.reference, off), t)
        } else {
            let room = acct.min_len.saturating_sub(width) as usize;
            let mut off = self.s.below(room + 1) as u16;
            if self.sloppy() {
                off = off.saturating_add(1 + self.s.below(4) as u16);
            }
            (self.b.read_account_scalar(kind, acct.reference, off), false)
        };
        pool.push_tainted(r, ty, tainted);
    }

    fn alu64(&mut self, pool: &mut Pool) {
        match self.s.below(4) {
            0 => {
                let Some(a) = self.pick_w64(pool, Kind::U64) else {
                    return;
                };
                let ops = [
                    ALU64_ADD_U64,
                    ALU64_SUB_U64,
                    ALU64_MUL_U64,
                    ALU64_DIV_U64,
                    ALU64_REM_U64,
                    ALU64_MIN_U64,
                    ALU64_MAX_U64,
                    ALU64_SHL_U64,
                    ALU64_SHR_U64,
                    ALU64_BIT_AND_U64,
                    ALU64_BIT_OR_U64,
                    ALU64_BIT_XOR_U64,
                ];
                let op = ops[self.s.below(ops.len())];
                let (r, tainted) = if self.s.chance(1, 2) {
                    let b = self.pick_w64(pool, Kind::U64).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                    (self.b.alu64(op, a, b), t)
                } else {
                    let t = pool.is_tainted(BANK_W64, a);
                    (self.b.alu64_imm(op, a, (self.s.word() % 64) as u32), t)
                };
                pool.push_tainted(r, Kind::U64, tainted);
            }
            1 => {
                let Some(a) = self.pick_w64(pool, Kind::I64) else {
                    return;
                };
                let ops = [
                    ALU64_ADD_I64,
                    ALU64_SUB_I64,
                    ALU64_MUL_I64,
                    ALU64_DIV_I64,
                    ALU64_REM_I64,
                    ALU64_MIN_I64,
                    ALU64_MAX_I64,
                ];
                let op = ops[self.s.below(ops.len())];
                let (r, tainted) = if self.s.chance(1, 2) {
                    let b = self.pick_w64(pool, Kind::I64).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                    (self.b.alu64(op, a, b), t)
                } else {
                    let t = pool.is_tainted(BANK_W64, a);
                    (self.b.alu64_imm(op, a, self.s.word() as u32), t)
                };
                pool.push_tainted(r, Kind::I64, tainted);
            }
            2 => {
                let Some(a) = self.pick_w64(pool, Kind::Bool) else {
                    return;
                };
                let (r, tainted) = match self.s.below(3) {
                    0 => (self.b.alu64_unary(ALU64_BOOL_NOT, a), pool.is_tainted(BANK_W64, a)),
                    1 => {
                        let b = self.pick_w64(pool, Kind::Bool).unwrap_or(a);
                        let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                        (self.b.alu64(ALU64_BOOL_AND, a, b), t)
                    }
                    _ => {
                        let b = self.pick_w64(pool, Kind::Bool).unwrap_or(a);
                        let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                        (self.b.alu64(ALU64_BOOL_OR, a, b), t)
                    }
                };
                pool.push_tainted(r, Kind::Bool, tainted);
            }
            _ => match self.s.below(4) {
                0 => {
                    if let Some(a) = self.pick_w64(pool, Kind::U64) {
                        let t = pool.is_tainted(BANK_W64, a);
                        let r = self.b.alu64_unary(ALU64_CAST_U64_TO_I64, a);
                        pool.push_tainted(r, Kind::I64, t);
                    }
                }
                1 => {
                    if let Some(a) = self.pick_w64(pool, Kind::I64) {
                        let t = pool.is_tainted(BANK_W64, a);
                        let r = self.b.alu64_unary(ALU64_CAST_I64_TO_U64, a);
                        pool.push_tainted(r, Kind::U64, t);
                    }
                }
                2 => {
                    if let Some(a) = self.pick_w64(pool, Kind::I64) {
                        let t = pool.is_tainted(BANK_W64, a);
                        let r = self.b.alu64_unary(ALU64_NEG_I64, a);
                        pool.push_tainted(r, Kind::I64, t);
                    }
                }
                _ => {
                    if let Some(a) = self.pick_w64(pool, Kind::I64) {
                        let t = pool.is_tainted(BANK_W64, a);
                        let r = self.b.alu64_unary(ALU64_ABS_I64, a);
                        pool.push_tainted(r, Kind::U64, t);
                    }
                }
            },
        }
    }

    fn alu128(&mut self, pool: &mut Pool) {
        match self.s.below(4) {
            0 => {
                let Some(a) = self.pick_w128(pool, Kind::U128) else {
                    return;
                };
                let ops = [
                    ALU128_ADD_U128,
                    ALU128_SUB_U128,
                    ALU128_MUL_U128,
                    ALU128_DIV_U128,
                    ALU128_MIN_U128,
                    ALU128_MAX_U128,
                    ALU128_BIT_AND_U128,
                ];
                let op = ops[self.s.below(ops.len())];
                let (r, tainted) = if self.s.chance(1, 2) {
                    let b = self.pick_w128(pool, Kind::U128).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W128, a) || pool.is_tainted(BANK_W128, b);
                    (self.b.alu128(op, a, b), t)
                } else {
                    let t = pool.is_tainted(BANK_W128, a);
                    (self.b.alu128_imm(op, a, self.s.word() as u32), t)
                };
                pool.push_tainted(r, Kind::U128, tainted);
            }
            1 => {
                let Some(a) = self.pick_w128(pool, Kind::U128) else {
                    return;
                };
                let op = if self.s.chance(1, 2) { ALU128_SHL_U128 } else { ALU128_SHR_U128 };
                let (r, tainted) = if self.s.chance(1, 2) {
                    let Some(s) = self.pick_w64(pool, Kind::U64) else {
                        return;
                    };
                    let t = pool.is_tainted(BANK_W128, a) || pool.is_tainted(BANK_W64, s);
                    (self.b.alu128(op, a, s), t)
                } else {
                    let t = pool.is_tainted(BANK_W128, a);
                    (self.b.alu128_imm(op, a, (self.s.word() % 128) as u32), t)
                };
                pool.push_tainted(r, Kind::U128, tainted);
            }
            2 => {
                let Some(a) = self.pick_w128(pool, Kind::I128) else {
                    return;
                };
                match self.s.below(3) {
                    0 => {
                        let b = self.pick_w128(pool, Kind::I128).unwrap_or(a);
                        let t = pool.is_tainted(BANK_W128, a) || pool.is_tainted(BANK_W128, b);
                        let r = self.b.alu128(ALU128_ADD_I128, a, b);
                        pool.push_tainted(r, Kind::I128, t);
                    }
                    1 => {
                        let t = pool.is_tainted(BANK_W128, a);
                        let r = self.b.alu128_unary(ALU128_NEG_I128, a);
                        pool.push_tainted(r, Kind::I128, t);
                    }
                    _ => {
                        let t = pool.is_tainted(BANK_W128, a);
                        let r = self.b.alu128_unary(ALU128_ABS_I128, a);
                        pool.push_tainted(r, Kind::U128, t);
                    }
                }
            }
            _ => match self.s.below(3) {
                0 => {
                    if let Some(a) = self.pick_w64(pool, Kind::U64) {
                        let t = pool.is_tainted(BANK_W64, a);
                        let r = self.b.alu128_unary(ALU128_CAST_U64_TO_U128, a);
                        pool.push_tainted(r, Kind::U128, t);
                    }
                }
                1 => {
                    if let Some(a) = self.pick_w128(pool, Kind::U128) {
                        let t = pool.is_tainted(BANK_W128, a);
                        let r = self.b.alu128_unary(ALU128_CAST_U128_TO_U64, a);
                        pool.push_tainted(r, Kind::U64, t);
                    }
                }
                _ => {
                    if let Some(a) = self.pick_w128(pool, Kind::I128) {
                        let t = pool.is_tainted(BANK_W128, a);
                        let r = self.b.alu128_unary(ALU128_CAST_I128_TO_I64, a);
                        pool.push_tainted(r, Kind::I64, t);
                    }
                }
            },
        }
    }

    fn mul_div_or_pow10(&mut self, pool: &mut Pool) {
        match self.s.below(3) {
            0 => {
                if let Some(a) = self.pick_w64(pool, Kind::U64) {
                    let b = self.pick_w64(pool, Kind::U64).unwrap_or(a);
                    let c = self.pick_w64(pool, Kind::U64).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W64, a)
                        || pool.is_tainted(BANK_W64, b)
                        || pool.is_tainted(BANK_W64, c);
                    let flags = if self.s.chance(1, 2) { MUL_DIV_FLAG_ROUND_UP } else { 0 };
                    let r = self.b.mul_div(flags, a, b, c);
                    pool.push_tainted(r, Kind::U64, t);
                }
            }
            1 => {
                if let Some(a) = self.pick_w128(pool, Kind::U128) {
                    let b = self.pick_w128(pool, Kind::U128).unwrap_or(a);
                    let c = self.pick_w128(pool, Kind::U128).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W128, a)
                        || pool.is_tainted(BANK_W128, b)
                        || pool.is_tainted(BANK_W128, c);
                    let flags = MUL_DIV_FLAG_IS_U128
                        | if self.s.chance(1, 2) { MUL_DIV_FLAG_ROUND_UP } else { 0 };
                    let r = self.b.mul_div(flags, a, b, c);
                    pool.push_tainted(r, Kind::U128, t);
                }
            }
            _ => {
                if let Some(exp) = self.pick_w64(pool, Kind::U64) {
                    let t = pool.is_tainted(BANK_W64, exp);
                    let u64_out = self.s.chance(1, 2);
                    let r = self.b.pow10(u64_out, exp);
                    pool.push_tainted(r, if u64_out { Kind::U64 } else { Kind::U128 }, t);
                }
            }
        }
    }

    fn signed_delta(&mut self, pool: &mut Pool) {
        match self.s.below(4) {
            0 => {
                if let Some(a) = self.pick_w64(pool, Kind::U64) {
                    let b = self.pick_w64(pool, Kind::U64).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                    let r = self.b.signed_delta(DELTA_U64_TO_I64, a, b);
                    pool.push_tainted(r, Kind::I64, t);
                }
            }
            1 => {
                if let Some(a) = self.pick_w64(pool, Kind::U64) {
                    let b = self.pick_w64(pool, Kind::U64).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                    let r = self.b.signed_delta(DELTA_U64_TO_I128, a, b);
                    pool.push_tainted(r, Kind::I128, t);
                }
            }
            2 => {
                if let Some(a) = self.pick_w64(pool, Kind::I64) {
                    let b = self.pick_w64(pool, Kind::I64).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                    let r = self.b.signed_delta(DELTA_I64_TO_I128, a, b);
                    pool.push_tainted(r, Kind::I128, t);
                }
            }
            _ => {
                if let Some(a) = self.pick_w128(pool, Kind::U128) {
                    let b = self.pick_w128(pool, Kind::U128).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W128, a) || pool.is_tainted(BANK_W128, b);
                    let r = self.b.signed_delta(DELTA_U128_TO_I128, a, b);
                    pool.push_tainted(r, Kind::I128, t);
                }
            }
        }
    }

    fn comparisons(&mut self, pool: &mut Pool) {
        match self.s.below(5) {
            0 => {
                if let Some(a) = self.pick_w64(pool, Kind::U64) {
                    let cc = self.s.below(6) as u8;
                    let (r, t) = if self.s.chance(1, 2) {
                        let b = self.pick_w64(pool, Kind::U64).unwrap_or(a);
                        let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                        (self.b.cmp64(cc, a, b), t)
                    } else {
                        let t = pool.is_tainted(BANK_W64, a);
                        (self.b.cmp64_imm(cc, a, self.s.word() as u32), t)
                    };
                    pool.push_tainted(r, Kind::Bool, t);
                }
            }
            1 => {
                if let Some(a) = self.pick_w64(pool, Kind::I64) {
                    let sub = (self.s.below(6) as u8) | CMP_FLAG_SIGNED;
                    let b = self.pick_w64(pool, Kind::I64).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                    let r = self.b.cmp64(sub, a, b);
                    pool.push_tainted(r, Kind::Bool, t);
                }
            }
            2 => {
                if let Some(a) = self.pick_w64(pool, Kind::Bool) {
                    let sub = (self.s.below(2) as u8) | CMP_FLAG_BOOL;
                    let b = self.pick_w64(pool, Kind::Bool).unwrap_or(a);
                    let t = pool.is_tainted(BANK_W64, a) || pool.is_tainted(BANK_W64, b);
                    let r = self.b.cmp64(sub, a, b);
                    pool.push_tainted(r, Kind::Bool, t);
                }
            }
            3 => {
                if let Some(a) = self.pick_w128(pool, Kind::U128) {
                    let cc = self.s.below(6) as u8;
                    let (r, t) = if self.s.chance(1, 2) {
                        let b = self.pick_w128(pool, Kind::U128).unwrap_or(a);
                        let t = pool.is_tainted(BANK_W128, a) || pool.is_tainted(BANK_W128, b);
                        (self.b.cmp128(cc, a, b), t)
                    } else {
                        let t = pool.is_tainted(BANK_W128, a);
                        (self.b.cmp128_imm(cc, a, self.s.word() as u32), t)
                    };
                    pool.push_tainted(r, Kind::Bool, t);
                }
            }
            _ => {
                if self.s.chance(1, 2) {
                    if let Some(a) = self.pick_pk(pool) {
                        let b = self.pick_pk(pool).unwrap_or(a);
                        let t = pool.is_tainted(BANK_PK, a) || pool.is_tainted(BANK_PK, b);
                        let r = self.b.eq_fixed(false, self.s.chance(1, 2), a, b);
                        pool.push_tainted(r, Kind::Bool, t);
                    }
                } else if let Some((a, _)) = self.pick_bytes(pool) {
                    let (b, _) = self.pick_bytes(pool).unwrap_or((a, 0));
                    let t = pool.is_tainted(BANK_BYTES, a) || pool.is_tainted(BANK_BYTES, b);
                    let r = self.b.eq_fixed(true, self.s.chance(1, 2), a, b);
                    pool.push_tainted(r, Kind::Bool, t);
                }
            }
        }
    }

    fn select_or_move(&mut self, pool: &mut Pool) {
        if self.s.chance(1, 2) {
            let Some(cond) = self.pick_w64(pool, Kind::Bool) else {
                return;
            };
            let ct = pool.is_tainted(BANK_W64, cond);
            match self.s.below(4) {
                0 => {
                    if let Some(t) = self.pick_w64(pool, Kind::U64) {
                        let f = self.pick_w64(pool, Kind::U64).unwrap_or(t);
                        let tainted =
                            ct || pool.is_tainted(BANK_W64, t) || pool.is_tainted(BANK_W64, f);
                        let r = self.b.select(BANK_W64, cond, t, f);
                        pool.push_tainted(r, Kind::U64, tainted);
                    }
                }
                1 => {
                    if let Some(t) = self.pick_w128(pool, Kind::U128) {
                        let f = self.pick_w128(pool, Kind::U128).unwrap_or(t);
                        let tainted =
                            ct || pool.is_tainted(BANK_W128, t) || pool.is_tainted(BANK_W128, f);
                        let r = self.b.select(BANK_W128, cond, t, f);
                        pool.push_tainted(r, Kind::U128, tainted);
                    }
                }
                2 => {
                    if let Some(t) = self.pick_pk(pool) {
                        let f = self.pick_pk(pool).unwrap_or(t);
                        let tainted =
                            ct || pool.is_tainted(BANK_PK, t) || pool.is_tainted(BANK_PK, f);
                        let r = self.b.select(BANK_PK, cond, t, f);
                        pool.push_tainted(r, Kind::Pubkey, tainted);
                    }
                }
                _ => {
                    if let Some((t, tl)) = self.pick_bytes(pool) {
                        let (f, fl) = self.pick_bytes(pool).unwrap_or((t, tl));
                        let tainted = ct
                            || pool.is_tainted(BANK_BYTES, t)
                            || pool.is_tainted(BANK_BYTES, f);
                        let r = self.b.select(BANK_BYTES, cond, t, f);
                        pool.push_tainted(r, Kind::Bytes(tl.max(fl)), tainted);
                    }
                }
            }
        } else if let Some(src) = self.pick_w64(pool, Kind::U64) {
            let tainted = pool.is_tainted(BANK_W64, src);
            let dst = self.b.alloc_w64();
            self.b.mov(BANK_W64, dst, src);
            pool.push_tainted(dst, Kind::U64, tainted);
        }
    }

    fn invoke(&mut self, scope: Scope, pool: &mut Pool, passes: usize) {
        self.invoke_with_mode(scope, pool, passes, false);
    }

    fn invoke_vault(&mut self, scope: Scope, pool: &mut Pool, passes: usize) {
        if self.vault_slot.is_none() {
            return;
        }
        self.invoke_with_mode(scope, pool, passes, true);
    }

    fn invoke_with_mode(
        &mut self,
        scope: Scope,
        pool: &mut Pool,
        passes: usize,
        vault_signed: bool,
    ) {
        if self.cpis + passes > MAX_CPIS && !self.sloppy() {
            return;
        }
        let cpi = match self.reinvoke(scope, pool, passes, vault_signed) {
            Some(idx) => idx,
            None => match self.descriptor(scope, pool, passes, vault_signed) {
                Some(idx) => idx,
                None => return,
            },
        };
        if self.vault_mode && !self.sloppy() {
            if let Some(desc) = self.descriptors.iter().find(|d| d.index == cpi) {
                let pairs = desc.guarded_signers.clone();
                if !pairs.is_empty() {
                    let valid_bits = if scope == Scope::Rows {
                        self.accounts.fixed.len() + self.accounts.row.len()
                    } else {
                        self.accounts.fixed.len()
                    };
                    let valid_mask = if valid_bits >= 64 {
                        u64::MAX
                    } else {
                        (1u64 << valid_bits) - 1
                    };
                    for (signer_ref, group) in pairs {
                        let gflags = if self.s.chance(1, 2) {
                            GUARD_FLAG_REQUIRE_SORTED_UNIQUE
                        } else {
                            0
                        };
                        self.b.guard_signer_group(
                            gflags,
                            group,
                            signer_ref,
                            self.s.word() & valid_mask,
                        );
                    }
                }
            }
        }
        let guard = self
            .s
            .chance(1, 3)
            .and_then_some(|| self.pick_w64_clean(pool, Kind::Bool));
        if vault_signed {
            self.b.invoke_vault_signed(cpi, guard);
            self.emitted_vault_invoke = true;
        } else {
            self.b.invoke(cpi, guard);
        }
        self.cpis += passes;
        if scope == Scope::Root {
            self.invoked_root = true;
        }
    }

    fn reinvoke(
        &mut self,
        scope: Scope,
        pool: &Pool,
        passes: usize,
        vault_signed: bool,
    ) -> Option<u8> {
        if self.descriptors.is_empty() || !self.s.chance(1, 4) {
            return None;
        }
        let reachable: Vec<u8> = self
            .descriptors
            .iter()
            .filter(|d| {
                d.vault_signed == vault_signed
                    && (!d.rows || scope == Scope::Rows)
                    && (!self.vault_mode || passes <= 8 || d.guarded_signers.is_empty())
                    && d.registers.iter().all(|&(bank, reg, wanted)| {
                        pool.kind_in(bank, reg).is_some_and(|held| match (held, wanted) {
                            (Kind::Bytes(h), Kind::Bytes(w)) => h == w,
                            _ => held.same_type(wanted),
                        })
                    })
            })
            .map(|d| d.index)
            .collect();
        if self.sloppy() {
            let all: Vec<u8> = self.descriptors.iter().map(|d| d.index).collect();
            return self.s.pick(&all);
        }
        self.s.pick(&reachable)
    }

    fn descriptor(
        &mut self,
        scope: Scope,
        pool: &Pool,
        passes: usize,
        vault_signed: bool,
    ) -> Option<u8> {
        if self.b.cpis_mut().len() >= 60 {
            return None;
        }
        let prog = self.account(scope, |d| d.flags & ACCOUNT_EXECUTABLE != 0)?;
        let mut records: Vec<(u8, u8)> = Vec::new();
        if vault_signed {
            let vslot = self.vault_slot?;
            let mut vflags = ACCOUNT_VAULT_SIGNER;
            if vslot.flags & ACCOUNT_WRITABLE != 0 && self.s.chance(2, 3) {
                vflags |= ACCOUNT_WRITABLE;
            } else if vslot.flags & ACCOUNT_DYNAMIC_WRITABLE != 0 && self.s.chance(2, 3) {
                vflags |= ACCOUNT_DYNAMIC_WRITABLE;
            }
            records.push((vslot.reference, vflags));
        }
        for _ in 0..self.s.below(5) {
            let acct = match records.last() {
                Some(&(reference, _)) if self.s.chance(1, 6) => self
                    .accounts
                    .visible(scope)
                    .into_iter()
                    .find(|d| d.reference == reference),
                _ => self.account(scope, |_| true),
            };
            let Some(acct) = acct else {
                break;
            };
            let mut flags = 0u8;
            if vault_signed && acct.flags & ACCOUNT_VAULT_SIGNER != 0 && self.s.chance(1, 2) {
                flags |= ACCOUNT_VAULT_SIGNER;
            } else if acct.flags & ACCOUNT_SIGNER != 0 && self.s.chance(1, 2) {
                flags |= ACCOUNT_SIGNER;
            }
            if acct.flags & ACCOUNT_WRITABLE != 0 && self.s.chance(2, 3) {
                flags |= ACCOUNT_WRITABLE;
            } else if acct.flags & ACCOUNT_DYNAMIC_WRITABLE != 0 && self.s.chance(2, 3) {
                flags |= ACCOUNT_DYNAMIC_WRITABLE;
            }
            if self.sloppy() {
                flags = self.s.below(64) as u8;
            }
            records.push((acct.reference, flags));
        }
        let parts: Vec<Segment> = (0..self.s.below(4)).map(|_| self.part(pool, 64)).collect();
        let allow_group = self.groups > 0 && (!self.vault_mode || passes <= 8);
        let group = if allow_group && self.s.chance(1, 3) {
            self.s.below(self.groups as usize) as u8
        } else {
            NO_INDEX
        };
        let width = self.parts_width(pool, &parts);
        let cpi = self.b.cpi_with_group(prog.reference, &records, &parts, group);
        let declared = if self.sloppy() {
            (width as u16) ^ 1
        } else {
            width as u16
        };
        self.b.set_cpi_max_data_len(cpi, declared);
        let registers: Vec<(u8, u8, Kind)> = parts
            .iter()
            .filter_map(|part| match *part {
                Segment::Register(kind, reg) => {
                    let bank = match kind {
                        DATA_REG_U8 | DATA_REG_U16 | DATA_REG_U32 | DATA_REG_I32 | DATA_REG_U64
                        | DATA_REG_I64 | DATA_REG_BOOL => BANK_W64,
                        DATA_REG_U128 | DATA_REG_I128 => BANK_W128,
                        DATA_REG_PUBKEY => BANK_PK,
                        DATA_REG_BYTES => BANK_BYTES,
                        _ => return None,
                    };
                    pool.kind_in(bank, reg).map(|k| (bank, reg, k))
                }
                Segment::Literal(_) => None,
            })
            .collect();
        let rows = prog.reference & ITERATION_ACCOUNT_BIT != 0
            || records
                .iter()
                .any(|(r, _)| r & ITERATION_ACCOUNT_BIT != 0);
        let mut guarded_signers = Vec::new();
        if group != NO_INDEX {
            for &(acct_ref, flags) in &records {
                if (flags & (ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER)) != 0
                    && !guarded_signers.contains(&(acct_ref, group))
                {
                    guarded_signers.push((acct_ref, group));
                }
            }
        }
        self.descriptors.push(Descriptor {
            index: cpi,
            registers,
            rows,
            vault_signed,
            guarded_signers,
        });
        Some(cpi)
    }

    fn pda(&mut self, scope: Scope, pool: &mut Pool, passes: usize) {
        // Avoid blowing the 400k WC-CU budget inside high-pass loops.
        if passes > 8 && !self.sloppy() {
            return;
        }
        let Some(prog) = self.account(scope, |d| d.flags & ACCOUNT_EXECUTABLE != 0) else {
            return;
        };
        let seeds: Vec<Segment> = (0..1 + self.s.below(3)).map(|_| self.part(pool, 32)).collect();
        let mut tainted = self.parts_tainted(pool, &seeds);
        let r = if self.s.chance(1, 2) {
            self.b.derive_pda(prog.reference, &seeds)
        } else {
            let Some(bump) = self.pick_w64(pool, Kind::U64) else {
                return;
            };
            tainted |= pool.is_tainted(BANK_W64, bump);
            self.b.create_pda(prog.reference, bump, &seeds)
        };
        pool.push_tainted(r, Kind::Pubkey, tainted);
    }

    fn introspect(&mut self, pool: &mut Pool) {
        let Some(sysvar) = self.accounts.sysvar else {
            return;
        };
        let sysvar = if self.sloppy() {
            self.s.below(self.accounts.fixed.len() + 1) as u8
        } else {
            sysvar
        };
        let Some(ix) = self.pick_w64(pool, Kind::U64) else {
            return;
        };
        let pos = self.pick_w64(pool, Kind::U64).unwrap_or(ix);
        let ix_t = pool.is_tainted(BANK_W64, ix);
        let pos_t = pool.is_tainted(BANK_W64, pos);
        let (r, kind, tainted) = match self.s.below(9) {
            0 => (self.b.ix_meta(IX_META_COUNT, sysvar, 0, 0), Kind::U64, false),
            1 => (self.b.ix_meta(IX_META_CURRENT_IDX, sysvar, 0, 0), Kind::U64, false),
            2 => (self.b.ix_meta(IX_META_PROGRAM, sysvar, ix, 0), Kind::Pubkey, ix_t),
            3 => (self.b.ix_meta(IX_META_ACCT_COUNT, sysvar, ix, 0), Kind::U64, ix_t),
            4 => (self.b.ix_meta(IX_META_ACCT_KEY, sysvar, ix, pos), Kind::Pubkey, ix_t || pos_t),
            5 => (self.b.ix_meta(IX_META_ACCT_FLAGS, sysvar, ix, pos), Kind::U64, ix_t || pos_t),
            6 => (self.b.ix_meta(IX_META_DATA_LEN, sysvar, ix, 0), Kind::U64, ix_t),
            7 => {
                let k = SCALAR_READS[self.s.below(SCALAR_READS.len())];
                let (ty, _) = read_kind(k);
                (self.b.ix_read_scalar(k, sysvar, ix, pos), ty, ix_t || pos_t)
            }
            _ => {
                let len = 1 + self.s.below(32) as u16;
                (
                    self.b.ix_read_bytes(sysvar, ix, pos, len),
                    Kind::Bytes(len as usize),
                    ix_t || pos_t,
                )
            }
        };
        pool.push_tainted(r, kind, tainted);
    }

    fn bytes_ops(&mut self, pool: &mut Pool) {
        let Some((src, max_len)) = self.pick_bytes(pool) else {
            return;
        };
        let src_t = pool.is_tainted(BANK_BYTES, src);
        match self.s.below(4) {
            0 => {
                let k = SCALAR_READS[self.s.below(SCALAR_READS.len())];
                let (ty, _) = read_kind(k);
                let r = self.b.read_bytes(k, src, self.s.below(8) as u16);
                pool.push_tainted(r, ty, src_t);
            }
            1 => {
                if let Some(off) = self.pick_w64(pool, Kind::U64) {
                    let t = src_t || pool.is_tainted(BANK_W64, off);
                    let k = SCALAR_READS[self.s.below(SCALAR_READS.len())];
                    let (ty, _) = read_kind(k);
                    let r = self.b.read_bytes_dyn(k, src, off);
                    pool.push_tainted(r, ty, t);
                }
            }
            2 => {
                if self.s.chance(1, 2) {
                    let sl = (self.s.below(max_len.min(16) + 1)) as u16;
                    let r = self.b.slice_bytes(src, 0, sl);
                    pool.push_tainted(r, Kind::Bytes(max_len.min(sl as usize)), src_t);
                } else if let Some(off) = self.pick_w64(pool, Kind::U64) {
                    let len = self.pick_w64(pool, Kind::U64).unwrap_or(off);
                    let t =
                        src_t || pool.is_tainted(BANK_W64, off) || pool.is_tainted(BANK_W64, len);
                    let r = self.b.slice_bytes_dyn(src, off, len);
                    pool.push_tainted(r, Kind::Bytes(max_len), t);
                }
            }
            _ => {
                let r = self.b.bytes_len(src);
                pool.push_tainted(r, Kind::U64, src_t);
            }
        }
    }

    fn crypto_ops(&mut self, pool: &mut Pool) {
        if self.s.chance(1, 2) {
            let count = 1 + self.s.below(3);
            let parts = self.parts(pool, count, false);
            let t = self.parts_tainted(pool, &parts);
            let r = self.b.sha256(&parts);
            pool.push_tainted(r, Kind::Pubkey, t);
        } else if let (Some(leaf), Some(root), Some((proof, _))) =
            (self.pick_pk(pool), self.pick_pk(pool), self.pick_bytes(pool))
        {
            let t = pool.is_tainted(BANK_PK, leaf)
                || pool.is_tainted(BANK_PK, root)
                || pool.is_tainted(BANK_BYTES, proof);
            let r = self.b.verify_merkle(self.s.chance(1, 2), leaf, root, proof);
            pool.push_tainted(r, Kind::Bool, t);
        }
    }

    fn guard_group(&mut self, scope: Scope, passes: usize) {
        if self.groups == 0 || (passes > 8 && !self.sloppy()) {
            return;
        }
        let g = if self.sloppy() {
            self.s.below(self.groups as usize + 2) as u8
        } else {
            self.s.below(self.groups as usize) as u8
        };
        let Some(signer) = self
            .account(scope, |d| d.flags & (ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER) != 0)
            .or_else(|| self.account(scope, |_| true))
        else {
            return;
        };
        let mut flags = 0u8;
        if self.s.chance(1, 2) {
            flags |= GUARD_FLAG_REQUIRE_SORTED_UNIQUE;
        }
        if self.s.chance(1, 4) {
            flags |= GUARD_FLAG_ALLOW_SIGNER_WRITABLE;
        }
        let valid_bits = if scope == Scope::Rows {
            self.accounts.fixed.len() + self.accounts.row.len()
        } else {
            self.accounts.fixed.len()
        };
        let valid_mask = if valid_bits >= 64 {
            u64::MAX
        } else {
            (1u64 << valid_bits) - 1
        };
        let mask = self.s.word() & valid_mask;
        self.b.guard_signer_group(flags, g, signer.reference, mask);
    }

    fn capture_return_data(&mut self, scope: Scope, pool: &mut Pool) {
        let prog = if self.invoked_root && scope == Scope::Root && self.s.chance(1, 2) {
            None
        } else {
            let Some(p) = self.account(scope, |d| d.flags & ACCOUNT_EXECUTABLE != 0) else {
                return;
            };
            Some(p.reference)
        };
        let r = self.b.capture_return_data(prog);
        pool.push(r, Kind::Bytes(1_024));
    }

    fn clock(&mut self, pool: &mut Pool) {
        let sub = [CLOCK_SLOT, CLOCK_UNIX_TIMESTAMP, CLOCK_EPOCH][self.s.below(3)];
        let r = self.b.clock(sub);
        let kind = if sub == CLOCK_UNIX_TIMESTAMP {
            Kind::I64
        } else {
            Kind::U64
        };
        pool.push_tainted(r, kind, true);
    }

    fn grant_meta(&mut self, pool: &mut Pool) {
        let (r, kind) = match self.s.below(7) {
            0 => (self.b.grant_owner(), Kind::Pubkey),
            1 => (self.b.grant_delegate(), Kind::Pubkey),
            2 => (self.b.grant_caller(), Kind::Pubkey),
            3 => (self.b.grant_ready_slot(), Kind::U64),
            4 => (self.b.grant_expiry_ts(), Kind::I64),
            5 => (self.b.grant_runs_used(), Kind::U64),
            _ => (self.b.grant_max_runs(), Kind::U64),
        };
        pool.push(r, kind);
    }

    fn read_bound_param(&mut self, pool: &mut Pool) {
        if self.s.chance(1, 3) {
            let len = (1 + self.s.below(32)) as u16;
            let dyn_off = self.s.chance(1, 2);
            let (r, max_len, tainted) = if dyn_off {
                let Some(off) = self.pick_w64(pool, Kind::U64) else {
                    return;
                };
                let t = pool.is_tainted(BANK_W64, off);
                if self.s.chance(1, 2) {
                    (self.b.read_bound_param_bytes_dyn(off, Ok(off)), 1_024, t)
                } else {
                    (self.b.read_bound_param_bytes_dyn(off, Err(len)), len as usize, t)
                }
            } else {
                let off = self.s.below(1_024 - len as usize + 1) as u16;
                (self.b.read_bound_param_bytes(off, len), len as usize, false)
            };
            pool.push_tainted(r, Kind::Bytes(max_len), tainted);
            return;
        }
        let kind = SCALAR_READS[self.s.below(SCALAR_READS.len())];
        let (ty, width) = read_kind(kind);
        let (r, tainted) = if self.s.chance(1, 3) {
            let Some(off) = self.pick_w64(pool, Kind::U64) else {
                return;
            };
            let t = pool.is_tainted(BANK_W64, off);
            (self.b.read_bound_param_scalar_dyn(kind, off), t)
        } else {
            let off = self.s.below(1_024 - width as usize + 1) as u16;
            (self.b.read_bound_param_scalar(kind, off), false)
        };
        pool.push_tainted(r, ty, tainted);
    }

    fn read_grant_state(&mut self, pool: &mut Pool) {
        let kind = SCALAR_READS[self.s.below(SCALAR_READS.len())];
        let (ty, width) = read_kind(kind);
        let off = self.s.below(128 - width as usize + 1) as u16;
        let r = self.b.read_grant_state(kind, off);
        // Conservatively mark grant-state reads tainted in vault_mode so loop fixpoint taint
        // laundering can never trigger an unintended clock branch.
        pool.push_tainted(r, ty, self.vault_mode);
    }

    fn write_grant_state(&mut self, pool: &mut Pool) {
        let kind = SCALAR_READS[self.s.below(SCALAR_READS.len())];
        let (ty, width) = read_kind(kind);
        let src = match ty {
            Kind::Bool | Kind::U64 | Kind::I64 => self.pick_w64(pool, ty),
            Kind::U128 | Kind::I128 => self.pick_w128(pool, ty),
            Kind::Pubkey => self.pick_pk(pool),
            Kind::Bytes(_) => None,
        };
        let Some(src) = src else {
            return;
        };
        let off = self.s.below(128 - width as usize + 1) as u16;
        self.b.write_grant_state(kind, off, src);
    }

    fn dutch_bounty(&mut self, pool: &mut Pool) {
        let Some(min_r) = self.pick_w64(pool, Kind::U64) else {
            return;
        };
        let max_r = self.pick_w64(pool, Kind::U64).unwrap_or(min_r);
        let dur_r = self.pick_w64(pool, Kind::U64).unwrap_or(min_r);
        let explicit = if self.s.chance(1, 2) {
            Some(self.pick_w64(pool, Kind::U64).unwrap_or(min_r))
        } else {
            None
        };
        let r = self.b.dutch_bounty(min_r, max_r, dur_r, explicit);
        pool.push_tainted(r, Kind::U64, true);
    }

    fn emit(&mut self, pool: &mut Pool) {
        let count = self.s.below(4);
        let parts = self.parts(pool, count, true);
        self.b.emit_data(&parts);
    }
}

trait BoolExt {
    fn and_then_some<T>(self, f: impl FnOnce() -> Option<T>) -> Option<T>;
}

impl BoolExt for bool {
    fn and_then_some<T>(self, f: impl FnOnce() -> Option<T>) -> Option<T> {
        if self { f() } else { None }
    }
}
