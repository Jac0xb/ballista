//! Random `BVM2` templates that the verifier accepts by construction, covering every opcode family
//! the executor runs: typed 4-bank registers (`w64`, `w128`, `pk`, `bytes`), narrow inputs,
//! 2-owner + discriminator account constraints, `DYNAMIC_WRITABLE`, `STRICT_READONLY`, structured
//! `IF`/`ELSE`/`ENDIF`, `FOREACH`/`REPEAT` + `BREAK_IF` with `carry_limit_*` partitioning,
//! `SIGNED_DELTA`, `REVALIDATE_ACCOUNT`, `READ_BYTES`/`SLICE_BYTES`, `CAPTURE_RETURN_DATA`,
//! `SHA256`, `VERIFY_MERKLE`, `GUARD_SIGNER_GROUP`, PDAs, introspection, outputs, and invocations
//! of the System program, probe program, Token program, and Ballista itself.

use ballista_common::instruction::{RunFlags, IX_RUN};
use ballista_common::template::*;

use crate::source::Gen;

/// The probe program's operations, chosen by the first byte of its instruction data.
pub mod probe {
    pub const NOOP: u8 = 0;
    pub const SET_RETURN: u8 = 1;
    pub const WRITE_FIRST: u8 = 2;
    pub const RESIZE_FIRST: u8 = 3;
    pub const FAIL: u8 = 4;
    pub const INVOKE: u8 = 5;
    pub const TRANSFER: u8 = 6;
    pub const FAIL_BASE: u32 = 0x0fee_d000;
}

/// A program a template can call or derive a PDA with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Program {
    System,
    Probe,
    Ballista,
    Token,
    ProbeCopy,
}

pub const ALL_PROGRAMS: [Program; 5] = [
    Program::System,
    Program::Probe,
    Program::Ballista,
    Program::Token,
    Program::ProbeCopy,
];

/// Addresses the generators know about. The harness creates every one of these accounts.
#[derive(Clone, Debug)]
pub struct World {
    pub ballista: [u8; 32],
    pub probe: [u8; 32],
    pub token: [u8; 32],
    pub probe_copy: [u8; 32],
    pub users: Vec<[u8; 32]>,
    pub probe_data: Vec<[u8; 32]>,
}

impl World {
    pub fn new(ballista: [u8; 32], probe: [u8; 32], token: [u8; 32]) -> Self {
        let tagged = |tag: u8, index: u8| {
            let mut address = [tag; 32];
            address[0] = index;
            address[31] = 0x5a;
            address
        };
        let mut probe_copy = probe;
        probe_copy[31] ^= 0xff;
        Self {
            ballista,
            probe,
            token,
            probe_copy,
            users: (0..6).map(|index| tagged(0xa1, index)).collect(),
            probe_data: (0..4).map(|index| tagged(0xb2, index)).collect(),
        }
    }

    pub fn program(&self, program: Program) -> [u8; 32] {
        match program {
            Program::System => SYSTEM_PROGRAM_ADDRESS,
            Program::Probe => self.probe,
            Program::Ballista => self.ballista,
            Program::Token => self.token,
            Program::ProbeCopy => self.probe_copy,
        }
    }
}

/// What a declared account is for, which tells the account generator what to supply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    Plain,
    Program(Program),
    Sysvar,
    NestedTemplate,
}

/// One declared `AccountConstraint` v2 slot.
#[derive(Clone, Debug)]
pub struct Slot {
    pub flags: u8,
    pub address: Option<[u8; 32]>,
    pub owner_a: Option<[u8; 32]>,
    pub owner_b: Option<[u8; 32]>,
    pub min_len: u32,
    pub disc: Option<(u16, Vec<u8>)>,
    pub role: Role,
}

#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub input_type: u8,
    pub max_len: u16,
}

/// Recorded `GUARD_SIGNER_GROUP` configuration so scenario generation supplies realistic groups.
#[derive(Clone, Debug)]
pub struct GuardPlan {
    pub group: usize,
    pub signer_slot: usize,
    pub flags: u8,
    pub allowed_mask: u64,
}

/// A generated `BVM2` template and everything the account and invariant checks need to know.
#[derive(Clone, Debug)]
pub struct TemplatePlan {
    pub bytes: Vec<u8>,
    pub fixed: Vec<Slot>,
    pub row: Vec<Slot>,
    pub batch_max: usize,
    pub batch_min: usize,
    pub inputs: Vec<Input>,
    pub row_inputs: Vec<Input>,
    pub groups: usize,
    pub guards: Vec<GuardPlan>,
    pub emit_tags: Vec<Vec<u8>>,
    pub sets_return_data: bool,
    pub emits_event: bool,
    pub calls: Vec<Program>,
    pub reads_clock: bool,
    pub fell_back: bool,
    pub friendly: bool,
}

impl TemplatePlan {
    pub fn stride(&self) -> usize {
        self.row.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Bool,
    U64,
    I64,
    U128,
    I128,
    Pubkey,
    Bytes(u16),
}

impl Ty {
    fn bank(self) -> u8 {
        match self {
            Ty::Bool | Ty::U64 | Ty::I64 => BANK_W64,
            Ty::U128 | Ty::I128 => BANK_W128,
            Ty::Pubkey => BANK_PK,
            Ty::Bytes(_) => BANK_BYTES,
        }
    }

    fn from_input_type(input_type: u8, max_len: u16) -> Ty {
        match input_type {
            INPUT_BOOL => Ty::Bool,
            INPUT_U8 | INPUT_U16 | INPUT_U32 | INPUT_U64 => Ty::U64,
            INPUT_I32 | INPUT_I64 => Ty::I64,
            INPUT_U128 => Ty::U128,
            INPUT_PUBKEY => Ty::Pubkey,
            _ => Ty::Bytes(max_len),
        }
    }

    fn from_read_kind(kind: u8) -> Ty {
        match kind {
            READ_BOOL => Ty::Bool,
            READ_U8 | READ_U16 | READ_U32 | READ_U64 => Ty::U64,
            READ_I32 | READ_I64 => Ty::I64,
            READ_U128 => Ty::U128,
            READ_I128 => Ty::I128,
            READ_PUBKEY => Ty::Pubkey,
            _ => Ty::Bytes(0),
        }
    }

    fn encoding(self, g: &mut Gen) -> (u8, usize) {
        match self {
            Ty::Bool => (DATA_REG_BOOL, 1),
            Ty::U64 => {
                let (kind, width) = [
                    (DATA_REG_U8, 1),
                    (DATA_REG_U16, 2),
                    (DATA_REG_U32, 4),
                    (DATA_REG_U64, 8),
                ][g.below(4)];
                (kind, width)
            }
            Ty::I64 => {
                if g.chance(1, 3) {
                    (DATA_REG_I32, 4)
                } else {
                    (DATA_REG_I64, 8)
                }
            }
            Ty::U128 => (DATA_REG_U128, 16),
            Ty::I128 => (DATA_REG_I128, 16),
            Ty::Pubkey => (DATA_REG_PUBKEY, 32),
            Ty::Bytes(len) => (DATA_REG_BYTES, len as usize),
        }
    }

    fn full_encoding(self) -> Option<u8> {
        match self {
            Ty::Bool => Some(DATA_REG_BOOL),
            Ty::U64 => Some(DATA_REG_U64),
            Ty::I64 => Some(DATA_REG_I64),
            Ty::U128 => Some(DATA_REG_U128),
            Ty::I128 => Some(DATA_REG_I128),
            Ty::Pubkey => Some(DATA_REG_PUBKEY),
            Ty::Bytes(len) if len <= 64 => Some(DATA_REG_BYTES),
            Ty::Bytes(_) => None,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Root,
    Rows,
    Count,
}

#[derive(Clone, Debug, Default)]
struct BankState {
    w64: Vec<Option<Ty>>,
    w128: Vec<Option<Ty>>,
    pk: Vec<Option<Ty>>,
    bytes: Vec<Option<Ty>>,
}

impl BankState {
    fn new() -> Self {
        Self {
            w64: vec![None; MAX_REGS_W64],
            w128: vec![None; MAX_REGS_W128],
            pk: vec![None; MAX_REGS_PK],
            bytes: vec![None; MAX_REGS_BYTES],
        }
    }

    fn slice(&self, bank: u8) -> &[Option<Ty>] {
        match bank {
            BANK_W64 => &self.w64,
            BANK_W128 => &self.w128,
            BANK_PK => &self.pk,
            BANK_BYTES => &self.bytes,
            _ => &[],
        }
    }

    fn slice_mut(&mut self, bank: u8) -> &mut [Option<Ty>] {
        match bank {
            BANK_W64 => &mut self.w64,
            BANK_W128 => &mut self.w128,
            BANK_PK => &mut self.pk,
            BANK_BYTES => &mut self.bytes,
            _ => &mut [],
        }
    }

    fn set(&mut self, reg: u8, ty: Ty) {
        let bank = ty.bank();
        let s = self.slice_mut(bank);
        if (reg as usize) < s.len() {
            s[reg as usize] = Some(ty);
        }
    }

    fn clear_above(&mut self, limits: [u8; 4]) {
        for r in limits[0] as usize..self.w64.len() {
            self.w64[r] = None;
        }
        for r in limits[1] as usize..self.w128.len() {
            self.w128[r] = None;
        }
        for r in limits[2] as usize..self.pk.len() {
            self.pk[r] = None;
        }
        for r in limits[3] as usize..self.bytes.len() {
            self.bytes[r] = None;
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Config {
    pub limits: bool,
}

impl Config {
    pub fn limits() -> Self {
        Self { limits: true }
    }
}

struct TemplateGen<'a, 'g> {
    g: &'a mut Gen<'g>,
    world: &'a World,
    limits: bool,
    word_limit: usize,
    b: ProgramBuilder,
    plan: TemplatePlan,
    banks: BankState,
    carry_limits: [u8; 4],
    carry_marked: bool,
    scope: Scope,
    if_depth: usize,
    passes: usize,
    cpi_budget: usize,
    loops: usize,
    has_invoked_unconditionally: bool,
}

pub fn generate_template(g: &mut Gen, world: &World) -> TemplatePlan {
    generate_template_with(g, world, &Config::default())
}

pub fn generate_template_with(g: &mut Gen, world: &World, config: &Config) -> TemplatePlan {
    let mut generator = TemplateGen {
        g,
        world,
        limits: config.limits,
        word_limit: if config.limits { 420 } else { 220 },
        b: ProgramBuilder::new(),
        plan: TemplatePlan {
            bytes: Vec::new(),
            fixed: Vec::new(),
            row: Vec::new(),
            batch_max: 0,
            batch_min: 0,
            inputs: Vec::new(),
            row_inputs: Vec::new(),
            groups: 0,
            guards: Vec::new(),
            emit_tags: Vec::new(),
            sets_return_data: false,
            emits_event: false,
            calls: Vec::new(),
            reads_clock: false,
            fell_back: false,
            friendly: false,
        },
        banks: BankState::new(),
        carry_limits: [0; 4],
        carry_marked: false,
        scope: Scope::Root,
        if_depth: 0,
        passes: 1,
        cpi_budget: MAX_EXPANDED_CPIS,
        loops: 0,
        has_invoked_unconditionally: false,
    };
    generator.run();
    let plan = generator.plan;
    match ProgramView::parse(&plan.bytes)
        .and_then(|p| p.verify(&world.ballista, 0, None))
    {
        Ok(_) => plan,
        Err(_) => minimal_plan(),
    }
}

fn minimal_plan() -> TemplatePlan {
    let mut builder = ProgramBuilder::new();
    let flag = builder.const_bool(true);
    builder.require(flag);
    let bytes = builder.build().expect("minimal template builds");
    TemplatePlan {
        bytes,
        fixed: Vec::new(),
        row: Vec::new(),
        batch_max: 0,
        batch_min: 0,
        inputs: Vec::new(),
        row_inputs: Vec::new(),
        groups: 0,
        guards: Vec::new(),
        emit_tags: Vec::new(),
        sets_return_data: false,
        emits_event: false,
        calls: Vec::new(),
        reads_clock: false,
        fell_back: true,
        friendly: false,
    }
}

impl TemplateGen<'_, '_> {
    fn run(&mut self) {
        self.plan.friendly = self.g.chance(1, 2);
        self.declare_accounts();
        self.declare_inputs();
        if self.g.chance(1, 3) {
            self.plan.emits_event = true;
            self.b.flags(PROGRAM_FLAG_EMIT_EVENT);
        }

        if self.g.chance(1, 3) {
            self.edge_arithmetic();
        }

        // Pre-loop root statements (define Zone 0 registers).
        let pre_stmts = self.g.range(2, 6);
        for _ in 0..pre_stmts {
            self.statement();
        }

        // Occasionally emit a root IF/ELSE branch before loops.
        if self.g.chance(1, 2) && self.room(24) {
            self.emit_if();
        }

        // Freeze carry limits before emitting any loops so Zone 0 (0..carry_limit) and Zone 1
        // (carry_limit..regs) are cleanly separated.
        self.mark_carry_limits();

        let mut foreach_left = usize::from(self.plan.batch_max > 0);
        let loop_slots = self.g.range(1, 3);
        for i in 0..loop_slots {
            let last = i + 1 == loop_slots;
            if self.loops < MAX_LOOPS && self.room(32) {
                if foreach_left > 0 && (last || self.g.chance(1, 2)) {
                    self.emit_loop(true);
                    foreach_left -= 1;
                } else if self.g.chance(1, 2) {
                    let foreach = self.plan.batch_max > 0 && self.g.chance(1, 3);
                    self.emit_loop(foreach);
                }
            }
        }
        if foreach_left > 0 && self.room(12) {
            self.emit_loop(true);
        }

        // Post-loop root statements (may read Zone 0 carried values and allocate fresh Zone 1).
        for _ in 0..self.g.below(3) {
            self.statement();
        }

        // Log some Zone 0 / live values so the reference model compares computed values too.
        if self.g.chance(1, 2) {
            let live = self.live_regs_sample(4);
            self.emit_registers(&live);
        }

        if self.limits {
            self.spend_cpi_budget();
        }

        if self.g.chance(1, 3) && self.room(8) {
            self.emit_output(false);
        }

        // Ensure at least one instruction exists.
        if self.b.pc() == 0 {
            let truth = self.b.const_bool(true);
            self.define(truth, Ty::Bool);
            self.b.require(truth);
        }

        self.plan.bytes = self.b.build().expect("generated BVM2 template builds");
    }

    fn mark_carry_limits(&mut self) {
        if !self.carry_marked {
            self.b.mark_carry_limits();
            self.carry_limits = [
                self.b.regs_w64_count(),
                self.b.regs_w128_count(),
                self.b.regs_pk_count(),
                self.b.regs_bytes_count(),
            ];
            self.carry_marked = true;
        }
    }

    fn reset_loop_scratch(&mut self) {
        self.b.reset_scratch_to_carry_limits();
        self.banks.clear_above(self.carry_limits);
    }

    fn room(&self, words: usize) -> bool {
        self.b.pc() + words + 12 <= self.word_limit
            && self.b.regs_w64_count() as usize + 8 <= MAX_REGS_W64
            && self.b.regs_w128_count() as usize + 4 <= MAX_REGS_W128
            && self.b.regs_pk_count() as usize + 4 <= MAX_REGS_PK
            && self.b.regs_bytes_count() as usize + 4 <= MAX_REGS_BYTES
    }

    fn define(&mut self, reg: u8, ty: Ty) -> u8 {
        self.banks.set(reg, ty);
        reg
    }

    fn regs_of(&self, bank: u8, pred: impl Fn(Ty) -> bool) -> Vec<(u8, Ty)> {
        self.banks
            .slice(bank)
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.filter(|ty| pred(*ty)).map(|ty| (i as u8, ty)))
            .collect()
    }

    fn all_live(&self) -> Vec<(u8, Ty)> {
        let mut out = Vec::new();
        for bank in [BANK_W64, BANK_W128, BANK_PK, BANK_BYTES] {
            for (i, slot) in self.banks.slice(bank).iter().enumerate() {
                if let Some(ty) = *slot {
                    out.push((i as u8, ty));
                }
            }
        }
        out
    }

    fn live_regs_sample(&mut self, limit: usize) -> Vec<(u8, Ty)> {
        let mut all = self.all_live();
        all.reverse();
        all.truncate(limit);
        all
    }

    fn need(&mut self, ty: Ty) -> u8 {
        let existing = self.regs_of(ty.bank(), |cand| match (cand, ty) {
            (Ty::Bytes(_), Ty::Bytes(_)) => true,
            _ => cand == ty,
        });
        if !existing.is_empty() && self.g.chance(3, 4) {
            return existing[self.g.below(existing.len())].0;
        }
        self.constant(ty)
    }

    fn small_u64(&mut self, bound: usize) -> u8 {
        let value = self.g.below(bound) as u64;
        let reg = self.b.const_u64(value);
        self.define(reg, Ty::U64)
    }

    fn constant(&mut self, ty: Ty) -> u8 {
        let friendly = self.plan.friendly;
        let (reg, actual_ty) = match ty {
            Ty::Bool => (self.b.const_bool(self.g.chance(2, 3)), Ty::Bool),
            Ty::U64 => {
                let v = if friendly { self.g.below(1000) as u64 } else { self.g.interesting_u64() };
                (self.b.const_u64(v), Ty::U64)
            }
            Ty::I64 => {
                let v = if friendly { self.g.below(2001) as i64 - 1000 } else { self.g.interesting_i64() };
                (self.b.const_i64(v), Ty::I64)
            }
            Ty::U128 => {
                let v = if friendly { self.g.below(1000) as u128 } else { self.g.interesting_u128() };
                (self.b.const_u128(v), Ty::U128)
            }
            Ty::I128 => {
                let v = if friendly {
                    self.g.below(2001) as i128 - 1000
                } else {
                    self.g.interesting_i64() as i128
                };
                (self.b.const_i128(v), Ty::I128)
            }
            Ty::Pubkey => {
                let pk = self.interesting_pubkey();
                (self.b.const_pubkey(pk), Ty::Pubkey)
            }
            Ty::Bytes(_) => {
                let len = self.g.range(0, 24);
                let bytes = self.g.bytes(len);
                (self.b.const_bytes(&bytes), Ty::Bytes(len as u16))
            }
        };
        self.define(reg, actual_ty)
    }

    fn interesting_pubkey(&mut self) -> [u8; 32] {
        let world = self.world;
        match self.g.below(6) {
            0 => world.users[self.g.below(world.users.len())],
            1 => world.probe_data[self.g.below(world.probe_data.len())],
            2 => world.program(ALL_PROGRAMS[self.g.below(4)]),
            3 => [0; 32],
            _ => {
                let mut key = [0u8; 32];
                key[0] = self.g.u8();
                key[1] = self.g.u8();
                key
            }
        }
    }

    fn random_type(&mut self) -> Ty {
        match self.g.weighted(&[2, 5, 2, 2, 1, 2, 2]) {
            0 => Ty::Bool,
            1 => Ty::U64,
            2 => Ty::I64,
            3 => Ty::U128,
            4 => Ty::I128,
            5 => Ty::Pubkey,
            _ => Ty::Bytes(0),
        }
    }

    // ---- declarations -------------------------------------------------------------------------

    fn fixed(&mut self, slot: Slot) -> usize {
        let disc_ref = slot.disc.as_ref().map(|(off, b)| (*off, b.as_slice()));
        let reference = self.b.account_full(
            slot.flags,
            slot.address,
            slot.owner_a,
            slot.owner_b,
            slot.min_len,
            disc_ref,
        );
        self.plan.fixed.push(slot);
        debug_assert_eq!(reference as usize, self.plan.fixed.len() - 1);
        reference as usize
    }

    fn slot_of_role(&self, role: &Role) -> Option<usize> {
        self.plan.fixed.iter().position(|slot| &slot.role == role)
    }

    fn declare_accounts(&mut self) {
        let world = self.world;
        let mut programs = Vec::new();
        if self.limits || self.g.chance(2, 3) {
            programs.push(Program::Probe);
        }
        if self.g.chance(1, 2) {
            programs.push(Program::System);
        }
        if self.g.chance(1, 8) {
            programs.push(Program::Token);
        }
        if self.g.chance(1, 10) {
            programs.push(Program::Ballista);
        }
        for program in programs {
            let address = (program == Program::System || self.g.chance(7, 8))
                .then(|| world.program(program));
            let sro = if self.g.chance(1, 2) { ACCOUNT_STRICT_READONLY } else { 0 };
            self.fixed(Slot {
                flags: ACCOUNT_EXECUTABLE | sro,
                address,
                owner_a: None,
                owner_b: None,
                min_len: 0,
                disc: None,
                role: Role::Program(program),
            });
        }
        if self.g.chance(1, 4) {
            self.fixed(Slot {
                flags: ACCOUNT_STRICT_READONLY,
                address: Some(INSTRUCTIONS_SYSVAR_ID),
                owner_a: None,
                owner_b: None,
                min_len: 0,
                disc: None,
                role: Role::Sysvar,
            });
        }
        for _ in 0..self.g.range(1, 4) {
            let slot = self.random_slot(false);
            self.fixed(slot);
        }
        if self.slot_of_role(&Role::Program(Program::Ballista)).is_some() {
            let owner_a = self.g.chance(1, 2).then_some(world.ballista);
            self.fixed(Slot {
                flags: 0,
                address: None,
                owner_a,
                owner_b: None,
                min_len: 0,
                disc: None,
                role: Role::NestedTemplate,
            });
        }

        if self.g.chance(2, 5) || (self.limits && self.g.chance(1, 2)) {
            let stride = if self.limits { self.g.range(1, 2) } else { self.g.range(1, 3) };
            let program_row = self.limits && self.g.chance(1, 2);
            for position in 0..stride {
                let slot = if program_row && position == 0 {
                    Slot {
                        flags: ACCOUNT_EXECUTABLE,
                        address: None,
                        owner_a: None,
                        owner_b: None,
                        min_len: 0,
                        disc: None,
                        role: Role::Program(Program::Probe),
                    }
                } else {
                    self.random_slot(true)
                };
                let disc_ref = slot.disc.as_ref().map(|(off, b)| (*off, b.as_slice()));
                let reference = self.b.row_account_full(
                    slot.flags,
                    slot.address,
                    slot.owner_a,
                    slot.owner_b,
                    slot.min_len,
                    disc_ref,
                );
                debug_assert_eq!(reference & !ITERATION_ACCOUNT_BIT, self.plan.row.len() as u8);
                self.plan.row.push(slot);
            }
            // Total runtime accounts <= 64 (plus leave room for groups).
            let max_room = (MAX_RUNTIME_ACCOUNTS.saturating_sub(self.plan.fixed.len() + 4)) / stride;
            let max = if self.limits && self.g.chance(1, 2) {
                self.g.range(1, max_room.clamp(1, 24))
            } else {
                self.g.range(1, max_room.clamp(1, 5))
            };
            let min = self.g.below(max + 1);
            self.plan.batch_max = max;
            self.plan.batch_min = min;
            self.b.batch(max as u8, min as u8);
        }

        if self.g.chance(1, 3) {
            self.plan.groups = self.g.range(1, 2);
            self.b.account_groups(self.plan.groups as u8);
        }
    }

    fn random_slot(&mut self, row: bool) -> Slot {
        let world = self.world;
        let mut flags = 0u8;
        if self.g.chance(1, 3) {
            flags |= ACCOUNT_SIGNER;
        }
        // Mutually exclusive writability modes: WRITABLE, DYNAMIC_WRITABLE, STRICT_READONLY, or plain RO.
        match self.g.weighted(&[4, 2, 3, 2]) {
            0 => flags |= ACCOUNT_WRITABLE,
            1 => flags |= ACCOUNT_DYNAMIC_WRITABLE,
            2 => flags |= ACCOUNT_STRICT_READONLY,
            _ => {}
        }
        let address = (!row && self.g.chance(1, 10)).then(|| {
            let mut pool = world.users.clone();
            pool.extend(world.probe_data.iter().copied());
            pool[self.g.below(pool.len())]
        });
        let mut owner_a = self.g.chance(2, 5).then(|| match self.g.below(4) {
            0 | 1 => world.probe,
            2 => SYSTEM_PROGRAM_ADDRESS,
            _ => world.token,
        });
        let mut owner_b = if owner_a.is_some() && self.g.chance(1, 4) {
            let alt = match self.g.below(3) {
                0 => TOKEN_2022_PROGRAM_ADDRESS,
                1 => world.probe,
                _ => SYSTEM_PROGRAM_ADDRESS,
            };
            (Some(alt) != owner_a).then_some(alt)
        } else {
            None
        };
        let mut min_len = if self.g.chance(1, 2) { 0 } else { self.g.range(8, 96) as u32 };
        let mut disc = if min_len >= 16 && self.g.chance(1, 5) {
            let dlen = self.g.range(1, 8);
            let doff = self.g.below((min_len as usize - dlen + 1).min(8)) as u16;
            Some((doff, self.g.bytes(dlen)))
        } else {
            None
        };

        if let Some(addr) = address {
            let natural = if world.probe_data.contains(&addr) {
                world.probe
            } else {
                SYSTEM_PROGRAM_ADDRESS
            };
            owner_a = owner_a.map(|_| natural);
            owner_b = None;
            min_len = 0;
            disc = None;
        }
        Slot {
            flags,
            address,
            owner_a,
            owner_b,
            min_len,
            disc,
            role: Role::Plain,
        }
    }

    fn declare_inputs(&mut self) {
        for _ in 0..self.g.range(1, 5) {
            let input = self.random_input();
            self.b.input(input.input_type, input.max_len);
            self.plan.inputs.push(input);
        }
        if self.plan.batch_max > 0 {
            for _ in 0..self.g.range(0, 2) {
                let input = self.random_input();
                self.b.row_input(input.input_type, input.max_len);
                self.plan.row_inputs.push(input);
            }
        }
    }

    fn random_input(&mut self) -> Input {
        let types = [
            INPUT_BOOL,
            INPUT_U8,
            INPUT_U16,
            INPUT_U32,
            INPUT_I32,
            INPUT_U64,
            INPUT_I64,
            INPUT_U128,
            INPUT_PUBKEY,
            INPUT_BYTES,
        ];
        let input_type = types[self.g.weighted(&[2, 2, 2, 2, 2, 4, 2, 2, 2, 3])];
        let max_len = if input_type == INPUT_BYTES {
            self.g.range(8, 64) as u16
        } else {
            0
        };
        Input { input_type, max_len }
    }

    // ---- edge arithmetic ----------------------------------------------------------------------

    fn edge_arithmetic(&mut self) {
        let (k, mut j) = (self.g.below(4) as u64, self.g.below(4) as u64);
        if self.plan.friendly {
            j = j.min(k);
        }
        let op_choice = self.g.below(3);
        match self.g.below(3) {
            0 => {
                let (sub, a, b) = match op_choice {
                    0 => (ALU64_ADD_U64, u64::MAX - k, j),
                    1 => (ALU64_SUB_U64, k, j),
                    _ => (
                        ALU64_MUL_U64,
                        (1u64 << 32) + if self.plan.friendly { k.min(1) } else { k },
                        (1u64 << 32) - 1,
                    ),
                };
                let ra = self.b.const_u64(a);
                let rb = self.b.const_u64(b);
                self.define(ra, Ty::U64);
                self.define(rb, Ty::U64);
                let res = self.b.alu64(sub, ra, rb);
                self.define(res, Ty::U64);
            }
            1 => {
                let (sub, a, b) = match op_choice {
                    0 => (ALU128_ADD_U128, u128::MAX - k as u128, j as u128),
                    1 => (ALU128_SUB_U128, k as u128, j as u128),
                    _ => (
                        ALU128_MUL_U128,
                        (1u128 << 64) + if self.plan.friendly { k.min(1) } else { k } as u128,
                        (1u128 << 64) - 1,
                    ),
                };
                let ra = self.b.const_u128(a);
                let rb = self.b.const_u128(b);
                self.define(ra, Ty::U128);
                self.define(rb, Ty::U128);
                let res = self.b.alu128(sub, ra, rb);
                self.define(res, Ty::U128);
            }
            _ => {
                let (sub, a, b) = match op_choice {
                    0 => (ALU64_ADD_I64, i64::MAX - k as i64, j as i64),
                    1 => (ALU64_SUB_I64, i64::MIN + k as i64, j as i64),
                    _ => (
                        ALU64_MUL_I64,
                        (1i64 << 32) + if self.plan.friendly { k.min(1) } else { k } as i64,
                        (1i64 << 31) - 1,
                    ),
                };
                let ra = self.b.const_i64(a);
                let rb = self.b.const_i64(b);
                self.define(ra, Ty::I64);
                self.define(rb, Ty::I64);
                let res = self.b.alu64(sub, ra, rb);
                self.define(res, Ty::I64);
            }
        }
    }

    // ---- accounts in scope --------------------------------------------------------------------

    fn accounts(&self) -> Vec<(u8, Slot)> {
        let mut out: Vec<(u8, Slot)> = self
            .plan
            .fixed
            .iter()
            .enumerate()
            .map(|(i, s)| (i as u8, s.clone()))
            .collect();
        if self.scope == Scope::Rows {
            for (i, s) in self.plan.row.iter().enumerate() {
                out.push((ITERATION_ACCOUNT_BIT | i as u8, s.clone()));
            }
        }
        out
    }

    fn program_slot(&self, program: Program) -> Option<u8> {
        self.slot_of_role(&Role::Program(program)).map(|i| i as u8)
    }

    // ---- statements ---------------------------------------------------------------------------

    fn statement(&mut self) {
        if !self.room(6) {
            return;
        }
        let invoke_weight = if self.limits { 9 } else { 5 };
        let guard_weight = if self.plan.groups > 0 && self.passes <= 4 { 3 } else { 0 };
        let if_weight = if self.if_depth < 2 && self.room(20) { 2 } else { 0 };
        match self.g.weighted(&[16, 2, invoke_weight, 2, guard_weight, 2, if_weight]) {
            0 => self.value(),
            1 => self.require(),
            2 => self.invoke(),
            3 => self.emit_output(true),
            4 => self.guard_signer_group(),
            5 => self.revalidate_account(),
            _ => self.emit_if(),
        }
    }

    fn require(&mut self) {
        let cond = if self.g.chance(4, 5) {
            let r = self.b.const_bool(true);
            self.define(r, Ty::Bool)
        } else {
            self.need(Ty::Bool)
        };
        self.b.require(cond);
    }

    fn revalidate_account(&mut self) {
        let accts = self.accounts();
        let Some((acct, _)) = self.g.pick(&accts) else { return };
        self.b.revalidate_account(acct);
    }

    fn guard_signer_group(&mut self) {
        if self.plan.groups == 0 || !self.room(6) {
            return;
        }
        let signers: Vec<usize> = self
            .plan
            .fixed
            .iter()
            .enumerate()
            .filter(|(_, s)| s.flags & ACCOUNT_SIGNER != 0)
            .map(|(i, _)| i)
            .collect();
        let Some(signer_slot) = self.g.pick(&signers) else { return };
        let group = self.g.below(self.plan.groups);
        let mut allowed_mask = 0u64;
        for i in 0..self.plan.fixed.len().min(64) {
            if i != signer_slot && self.g.chance(1, 3) {
                allowed_mask |= 1u64 << i;
            }
        }
        let mut flags = 0u8;
        if self.g.chance(1, 3) {
            flags |= GUARD_FLAG_REQUIRE_SORTED_UNIQUE;
        }
        if self.g.chance(1, 3) {
            flags |= GUARD_FLAG_ALLOW_SIGNER_WRITABLE;
        }
        self.b.guard_signer_group(flags, group as u8, signer_slot as u8, allowed_mask);
        self.plan.guards.push(GuardPlan {
            group,
            signer_slot,
            flags,
            allowed_mask,
        });
    }

    fn emit_if(&mut self) {
        if self.if_depth >= MAX_IF_DEPTH || !self.room(16) {
            return;
        }
        let cond = self.need(Ty::Bool);
        let saved = self.banks.clone();
        self.if_depth += 1;
        let has_else = self.g.chance(2, 3);
        if has_else {
            let if_pc = self.b.push_word(pack_b4(OP_IF, cond, 0, 0));
            let n_then = self.g.range(1, 2);
            for _ in 0..n_then {
                self.value();
            }
            if self.b.pc() == if_pc + 1 {
                let t = self.b.const_bool(true);
                self.define(t, Ty::Bool);
                self.b.require(t);
            }
            let else_pc = self.b.push_word(pack_b4(OP_ELSE, 0, 0, 0));
            let if_skip = (else_pc + 1 - if_pc) as u16;
            let [i0, i1] = if_skip.to_le_bytes();
            self.b.code_mut()[if_pc] = pack_b4(OP_IF, cond, i0, i1);

            self.banks = saved.clone();
            let n_else = self.g.range(1, 2);
            for _ in 0..n_else {
                self.value();
            }
            if self.b.pc() == else_pc + 1 {
                let t = self.b.const_bool(true);
                self.define(t, Ty::Bool);
                self.b.require(t);
            }
            let endif_pc = self.b.push_word(pack_b4(OP_ENDIF, 0, 0, 0));
            let else_skip = (endif_pc + 1 - else_pc) as u16;
            let [e0, e1] = else_skip.to_le_bytes();
            self.b.code_mut()[else_pc] = pack_b4(OP_ELSE, 0, e0, e1);
        } else {
            let if_pc = self.b.push_word(pack_b4(OP_IF, cond, 0, 0));
            let n_then = self.g.range(1, 2);
            for _ in 0..n_then {
                self.value();
            }
            if self.b.pc() == if_pc + 1 {
                let t = self.b.const_bool(true);
                self.define(t, Ty::Bool);
                self.b.require(t);
            }
            let endif_pc = self.b.push_word(pack_b4(OP_ENDIF, 0, 0, 0));
            let skip = (endif_pc + 1 - if_pc) as u16;
            let [s0, s1] = skip.to_le_bytes();
            self.b.code_mut()[if_pc] = pack_b4(OP_IF, cond, s0, s1);
        }
        self.if_depth -= 1;
        // Restore pre-IF bank knowledge (conservatively ignoring branch-local defs).
        self.banks = saved;
    }

    fn value(&mut self) {
        if !self.room(6) {
            return;
        }
        let group_weight = if self.plan.groups > 0 { 4 } else { 0 };
        let pda_weight = if self.passes <= 4 { 2 } else { 0 };
        let choice = self.g.weighted(&[
            5, // 0: constant
            4, // 1: load_input
            4, // 2: account_meta
            3, // 3: read_account_scalar (static)
            2, // 4: read_account_scalar (dynamic)
            2, // 5: read_account_bytes
            3, // 6: bytes ops (read_bytes, slice_bytes, bytes_len)
            6, // 7: alu64 / alu128 / imm
            4, // 8: cmp64 / cmp128 / eq_fixed
            2, // 9: signed_delta
            2, // 10: select
            3, // 11: mul_div / pow10
            pda_weight, // 12: pda
            2, // 13: introspect
            2, // 14: clock
            2, // 15: sha256 / verify_merkle
            2, // 16: mov
            group_weight, // 17: group_len
        ]);
        match choice {
            0 => {
                let ty = self.random_type();
                self.constant(ty);
            }
            1 => self.load_input(),
            2 => self.account_meta(),
            3 => self.read_account_fixed(),
            4 => self.read_account_dynamic(),
            5 => self.read_account_bytes(),
            6 => self.bytes_ops(),
            7 => self.alu(),
            8 => self.compare(),
            9 => self.signed_delta(),
            10 => self.select(),
            11 => self.mul_div_or_pow10(),
            12 => self.pda(),
            13 => self.introspect(),
            14 => self.clock(),
            15 => self.crypto(),
            16 => self.mov(),
            _ => self.group_len(),
        }
    }

    fn load_input(&mut self) {
        let mut choices: Vec<(u8, Input)> = self
            .plan
            .inputs
            .iter()
            .enumerate()
            .map(|(i, inp)| (i as u8, *inp))
            .collect();
        if self.scope == Scope::Rows {
            for (i, inp) in self.plan.row_inputs.iter().enumerate() {
                choices.push((ITERATION_INPUT_BIT | i as u8, *inp));
            }
        }
        if let Some((reference, inp)) = self.g.pick(&choices) {
            let reg = self.b.load_input(reference);
            self.define(reg, Ty::from_input_type(inp.input_type, inp.max_len));
        }
    }

    fn account_meta(&mut self) {
        if self.scope != Scope::Root && self.g.chance(1, 5) {
            let r = self.b.loop_index();
            self.define(r, Ty::U64);
            return;
        }
        let accts = self.accounts();
        let Some((acct, _)) = self.g.pick(&accts) else { return };
        match self.g.below(6) {
            0 => {
                let r = self.b.account_key(acct);
                self.define(r, Ty::Pubkey);
            }
            1 => {
                let r = self.b.account_owner(acct);
                self.define(r, Ty::Pubkey);
            }
            2 => {
                let r = self.b.account_lamports(acct);
                self.define(r, Ty::U64);
            }
            3 => {
                let r = self.b.account_data_len(acct);
                self.define(r, Ty::U64);
            }
            4 => {
                let r = self.b.account_is_empty(acct);
                self.define(r, Ty::Bool);
            }
            _ => {
                let r = self.b.account_is_writable(acct);
                self.define(r, Ty::Bool);
            }
        }
    }

    fn read_account_fixed(&mut self) {
        let candidates: Vec<(u8, Slot)> = self
            .accounts()
            .into_iter()
            .filter(|(_, s)| s.min_len > 0)
            .collect();
        let Some((acct, slot)) = self.g.pick(&candidates) else { return };
        let fitting: Vec<u8> = SCALAR_READS
            .iter()
            .copied()
            .filter(|&k| read_scalar_spec(k).unwrap().1 <= slot.min_len as usize)
            .collect();
        let Some(kind) = self.g.pick(&fitting) else { return };
        let width = read_scalar_spec(kind).unwrap().1;
        let offset = self.g.below(slot.min_len as usize - width + 1) as u16;
        let r = self.b.read_account_scalar(kind, acct, offset);
        self.define(r, Ty::from_read_kind(kind));
    }

    fn read_account_dynamic(&mut self) {
        let candidates = self.accounts();
        let Some((acct, slot)) = self.g.pick(&candidates) else { return };
        let kind = SCALAR_READS[self.g.below(SCALAR_READS.len())];
        let width = read_scalar_spec(kind).unwrap().1;
        let offset = if self.plan.friendly && slot.min_len as usize >= width {
            self.small_u64(slot.min_len as usize - width + 1)
        } else {
            self.small_u64(slot.min_len as usize + 32)
        };
        let r = self.b.read_account_scalar_dyn(kind, acct, offset);
        self.define(r, Ty::from_read_kind(kind));
    }

    fn read_account_bytes(&mut self) {
        // BVM2 requires STRICT_READONLY (always valid even with CPIs).
        let candidates: Vec<(u8, Slot)> = self
            .accounts()
            .into_iter()
            .filter(|(_, s)| s.flags & ACCOUNT_STRICT_READONLY != 0)
            .collect();
        let Some((acct, slot)) = self.g.pick(&candidates) else { return };
        let len = self.g.range(1, 24) as u16;
        if slot.min_len >= len as u32 && self.g.chance(1, 2) {
            let offset = self.g.below((slot.min_len - len as u32) as usize + 1) as u16;
            let r = self.b.read_account_bytes(acct, offset, len);
            self.define(r, Ty::Bytes(len));
        } else {
            let offset = if self.plan.friendly && slot.min_len >= len as u32 {
                self.small_u64((slot.min_len - len as u32) as usize + 1)
            } else {
                self.small_u64(slot.min_len as usize + 16)
            };
            let r = self.b.read_account_bytes_dyn(acct, offset, Err(len));
            self.define(r, Ty::Bytes(len));
        }
    }

    fn bytes_ops(&mut self) {
        let bytes_regs = self.regs_of(BANK_BYTES, |_| true);
        let Some((src, Ty::Bytes(max_len))) = self.g.pick(&bytes_regs) else { return };
        match self.g.below(3) {
            0 => {
                let r = self.b.bytes_len(src);
                self.define(r, Ty::U64);
            }
            1 => {
                let kind = SCALAR_READS[self.g.below(SCALAR_READS.len())];
                let width = read_scalar_spec(kind).unwrap().1;
                if max_len as usize >= width && self.g.chance(2, 3) {
                    let off = self.g.below(max_len as usize - width + 1) as u16;
                    let r = self.b.read_bytes(kind, src, off);
                    self.define(r, Ty::from_read_kind(kind));
                } else {
                    let off = self.small_u64((max_len as usize).saturating_add(4));
                    let r = self.b.read_bytes_dyn(kind, src, off);
                    self.define(r, Ty::from_read_kind(kind));
                }
            }
            _ => {
                let slice_len = self.g.range(0, (max_len as usize).min(16)) as u16;
                let off = if max_len >= slice_len {
                    self.g.below((max_len - slice_len) as usize + 1) as u16
                } else {
                    0
                };
                let r = self.b.slice_bytes(src, off, slice_len);
                self.define(r, Ty::Bytes(max_len.min(slice_len)));
            }
        }
    }

    fn alu(&mut self) {
        match self.g.weighted(&[6, 3, 2, 2, 2]) {
            0 => {
                // u64 ALU (including IMM_RHS)
                let a = self.need(Ty::U64);
                let subs = [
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
                let sub = subs[self.g.below(subs.len())];
                let r = if self.g.chance(1, 3) {
                    let imm = match sub {
                        ALU64_DIV_U64 | ALU64_REM_U64 => (1 + self.g.below(16)) as u32,
                        ALU64_SHL_U64 | ALU64_SHR_U64 => self.g.below(65) as u32,
                        _ => self.g.below(256) as u32,
                    };
                    self.b.alu64_imm(sub, a, imm)
                } else {
                    let b = if matches!(sub, ALU64_SHL_U64 | ALU64_SHR_U64) {
                        self.small_u64(66)
                    } else {
                        self.need(Ty::U64)
                    };
                    self.b.alu64(sub, a, b)
                };
                self.define(r, Ty::U64);
            }
            1 => {
                // i64 ALU + NEG + ABS
                let a = self.need(Ty::I64);
                match self.g.below(9) {
                    0 => {
                        let r = self.b.alu64_unary(ALU64_NEG_I64, a);
                        self.define(r, Ty::I64);
                    }
                    1 => {
                        let r = self.b.alu64_unary(ALU64_ABS_I64, a);
                        self.define(r, Ty::U64);
                    }
                    n => {
                        let sub = [
                            ALU64_ADD_I64,
                            ALU64_SUB_I64,
                            ALU64_MUL_I64,
                            ALU64_DIV_I64,
                            ALU64_REM_I64,
                            ALU64_MIN_I64,
                            ALU64_MAX_I64,
                        ][n - 2];
                        let b = self.need(Ty::I64);
                        let r = self.b.alu64(sub, a, b);
                        self.define(r, Ty::I64);
                    }
                }
            }
            2 => {
                // Bool logic
                let a = self.need(Ty::Bool);
                let r = match self.g.below(3) {
                    0 => self.b.alu64_unary(ALU64_BOOL_NOT, a),
                    1 => {
                        let b = self.need(Ty::Bool);
                        self.b.alu64(ALU64_BOOL_AND, a, b)
                    }
                    _ => {
                        let b = self.need(Ty::Bool);
                        self.b.alu64(ALU64_BOOL_OR, a, b)
                    }
                };
                self.define(r, Ty::Bool);
            }
            3 => {
                // Casts between w64 and w128
                match self.g.below(6) {
                    0 => {
                        let a = self.need(Ty::U64);
                        let r = self.b.alu64_unary(ALU64_CAST_U64_TO_I64, a);
                        self.define(r, Ty::I64);
                    }
                    1 => {
                        let a = self.need(Ty::I64);
                        let r = self.b.alu64_unary(ALU64_CAST_I64_TO_U64, a);
                        self.define(r, Ty::U64);
                    }
                    2 => {
                        let a = self.need(Ty::U64);
                        let r = self.b.alu128_unary(ALU128_CAST_U64_TO_U128, a);
                        self.define(r, Ty::U128);
                    }
                    3 => {
                        let a = self.need(Ty::U128);
                        let r = self.b.alu128_unary(ALU128_CAST_U128_TO_U64, a);
                        self.define(r, Ty::U64);
                    }
                    4 => {
                        let a = self.need(Ty::I64);
                        let r = self.b.alu128_unary(ALU128_CAST_I64_TO_I128, a);
                        self.define(r, Ty::I128);
                    }
                    _ => {
                        let a = self.need(Ty::I128);
                        let r = self.b.alu128_unary(ALU128_CAST_I128_TO_I64, a);
                        self.define(r, Ty::I64);
                    }
                }
            }
            _ => {
                // u128 ALU
                let a = self.need(Ty::U128);
                let subs = [
                    ALU128_ADD_U128,
                    ALU128_SUB_U128,
                    ALU128_MUL_U128,
                    ALU128_DIV_U128,
                    ALU128_REM_U128,
                    ALU128_MIN_U128,
                    ALU128_MAX_U128,
                    ALU128_BIT_AND_U128,
                    ALU128_BIT_OR_U128,
                    ALU128_BIT_XOR_U128,
                ];
                let sub = subs[self.g.below(subs.len())];
                let r = if self.g.chance(1, 3) {
                    let imm = (1 + self.g.below(64)) as u32;
                    self.b.alu128_imm(sub, a, imm)
                } else {
                    let b = self.need(Ty::U128);
                    self.b.alu128(sub, a, b)
                };
                self.define(r, Ty::U128);
            }
        }
    }

    fn compare(&mut self) {
        let cc = self.g.below(6) as u8;
        match self.g.below(5) {
            0 => {
                let a = self.need(Ty::U64);
                let r = if self.g.chance(1, 3) {
                    self.b.cmp64_imm(cc, a, self.g.below(200) as u32)
                } else {
                    let b = self.need(Ty::U64);
                    self.b.cmp64(cc, a, b)
                };
                self.define(r, Ty::Bool);
            }
            1 => {
                let a = self.need(Ty::I64);
                let b = self.need(Ty::I64);
                let r = self.b.cmp64(cc | CMP_FLAG_SIGNED, a, b);
                self.define(r, Ty::Bool);
            }
            2 => {
                let a = self.need(Ty::U128);
                let b = self.need(Ty::U128);
                let r = self.b.cmp128(cc, a, b);
                self.define(r, Ty::Bool);
            }
            3 => {
                let a = self.need(Ty::Pubkey);
                let b = self.need(Ty::Pubkey);
                let r = self.b.eq_fixed(false, self.g.chance(1, 2), a, b);
                self.define(r, Ty::Bool);
            }
            _ => {
                let bytes_regs = self.regs_of(BANK_BYTES, |_| true);
                if let Some((a, _)) = self.g.pick(&bytes_regs) {
                    let (b, _) = self.g.pick(&bytes_regs).unwrap();
                    let r = self.b.eq_fixed(true, self.g.chance(1, 2), a, b);
                    self.define(r, Ty::Bool);
                }
            }
        }
    }

    fn signed_delta(&mut self) {
        match self.g.below(3) {
            0 => {
                let after = self.need(Ty::U64);
                let before = self.need(Ty::U64);
                let r = self.b.signed_delta(DELTA_U64_TO_I64, after, before);
                self.define(r, Ty::I64);
            }
            1 => {
                let after = self.need(Ty::U64);
                let before = self.need(Ty::U64);
                let r = self.b.signed_delta(DELTA_U64_TO_I128, after, before);
                self.define(r, Ty::I128);
            }
            _ => {
                let after = self.need(Ty::U128);
                let before = self.need(Ty::U128);
                let r = self.b.signed_delta(DELTA_U128_TO_I128, after, before);
                self.define(r, Ty::I128);
            }
        }
    }

    fn select(&mut self) {
        let cond = self.need(Ty::Bool);
        let all = self.all_live();
        let Some((t_reg, ty)) = self.g.pick(&all) else { return };
        let same = self.regs_of(ty.bank(), |c| match (c, ty) {
            (Ty::Bytes(_), Ty::Bytes(_)) => true,
            _ => c == ty,
        });
        let (f_reg, f_ty) = self.g.pick(&same).unwrap_or((t_reg, ty));
        let out_ty = match (ty, f_ty) {
            (Ty::Bytes(a), Ty::Bytes(b)) => Ty::Bytes(a.max(b)),
            _ => ty,
        };
        let r = self.b.select(ty.bank(), cond, t_reg, f_reg);
        self.define(r, out_ty);
    }

    fn mul_div_or_pow10(&mut self) {
        match self.g.below(3) {
            0 => {
                let a = self.need(Ty::U64);
                let b = self.need(Ty::U64);
                let c = self.need(Ty::U64);
                let flags = if self.g.chance(1, 2) { MUL_DIV_FLAG_ROUND_UP } else { 0 };
                let r = self.b.mul_div(flags, a, b, c);
                self.define(r, Ty::U64);
            }
            1 => {
                let a = self.need(Ty::U128);
                let b = self.need(Ty::U128);
                let c = self.need(Ty::U128);
                let flags = MUL_DIV_FLAG_IS_U128
                    | if self.g.chance(1, 2) { MUL_DIV_FLAG_ROUND_UP } else { 0 };
                let r = self.b.mul_div(flags, a, b, c);
                self.define(r, Ty::U128);
            }
            _ => {
                let u64_out = self.g.chance(1, 2);
                let bound = if self.plan.friendly {
                    if u64_out { 20 } else { 39 }
                } else {
                    44
                };
                let exp = self.small_u64(bound);
                let r = self.b.pow10(u64_out, exp);
                self.define(r, if u64_out { Ty::U64 } else { Ty::U128 });
            }
        }
    }

    fn part(&mut self, max_bytes_len: u16) -> (Segment, usize) {
        if self.g.chance(1, 4) {
            let len = self.g.range(1, 12);
            let bytes = self.g.bytes(len);
            return (Segment::Literal(self.b.blob(&bytes)), len);
        }
        let candidates: Vec<(u8, Ty)> = self
            .all_live()
            .into_iter()
            .filter(|(_, ty)| !matches!(ty, Ty::Bytes(l) if *l > max_bytes_len))
            .collect();
        let (reg, ty) = match self.g.pick(&candidates) {
            Some(pair) => pair,
            None => (self.constant(Ty::U64), Ty::U64),
        };
        let (kind, width) = ty.encoding(self.g);
        (Segment::Register(kind, reg), width)
    }

    fn pda(&mut self) {
        let progs: Vec<(u8, Slot)> = self
            .accounts()
            .into_iter()
            .filter(|(_, s)| s.flags & ACCOUNT_EXECUTABLE != 0)
            .collect();
        let Some((prog, _)) = self.g.pick(&progs) else { return };
        let mut seeds = Vec::new();
        for _ in 0..self.g.range(1, 3) {
            let (seg, width) = self.part(32);
            if width <= MAX_PDA_SEED_LEN {
                seeds.push(seg);
            }
        }
        if seeds.is_empty() {
            let lit = self.b.blob(b"seed");
            seeds.push(Segment::Literal(lit));
        }
        let r = if !self.plan.friendly && self.g.chance(1, 2) {
            let bump = self.small_u64(256);
            self.b.create_pda(prog, bump, &seeds)
        } else {
            self.b.derive_pda(prog, &seeds)
        };
        self.define(r, Ty::Pubkey);
    }

    fn introspect(&mut self) {
        let Some(sysvar) = self.slot_of_role(&Role::Sysvar) else { return };
        let sysvar = sysvar as u8;
        let ix = self.small_u64(4);
        match self.g.below(7) {
            0 => {
                let r = self.b.ix_meta(IX_META_COUNT, sysvar, 0, 0);
                self.define(r, Ty::U64);
            }
            1 => {
                let r = self.b.ix_meta(IX_META_CURRENT_IDX, sysvar, 0, 0);
                self.define(r, Ty::U64);
            }
            2 => {
                let r = self.b.ix_meta(IX_META_PROGRAM, sysvar, ix, 0);
                self.define(r, Ty::Pubkey);
            }
            3 => {
                let r = self.b.ix_meta(IX_META_ACCT_COUNT, sysvar, ix, 0);
                self.define(r, Ty::U64);
            }
            4 => {
                let pos = self.small_u64(4);
                let sub = if self.g.chance(1, 2) { IX_META_ACCT_KEY } else { IX_META_ACCT_FLAGS };
                let r = self.b.ix_meta(sub, sysvar, ix, pos);
                self.define(r, if sub == IX_META_ACCT_KEY { Ty::Pubkey } else { Ty::U64 });
            }
            5 => {
                let off = self.small_u64(16);
                let kind = SCALAR_READS[self.g.below(SCALAR_READS.len())];
                let r = self.b.ix_read_scalar(kind, sysvar, ix, off);
                self.define(r, Ty::from_read_kind(kind));
            }
            _ => {
                let off = self.small_u64(16);
                let len = self.g.range(1, 8) as u16;
                let r = self.b.ix_read_bytes(sysvar, ix, off, len);
                self.define(r, Ty::Bytes(len));
            }
        }
    }

    fn clock(&mut self) {
        self.plan.reads_clock = true;
        match self.g.below(3) {
            0 => {
                let r = self.b.clock(CLOCK_SLOT);
                self.define(r, Ty::U64);
            }
            1 => {
                let r = self.b.clock(CLOCK_UNIX_TIMESTAMP);
                self.define(r, Ty::I64);
            }
            _ => {
                let r = self.b.clock(CLOCK_EPOCH);
                self.define(r, Ty::U64);
            }
        }
    }

    fn crypto(&mut self) {
        if self.g.chance(1, 2) {
            let mut parts = Vec::new();
            for _ in 0..self.g.range(1, 3) {
                parts.push(self.part(32).0);
            }
            let r = self.b.sha256(&parts);
            self.define(r, Ty::Pubkey);
        } else {
            let leaf = self.need(Ty::Pubkey);
            let root = self.need(Ty::Pubkey);
            let proof = self.need(Ty::Bytes(64));
            let r = self.b.verify_merkle(self.g.chance(1, 2), leaf, root, proof);
            self.define(r, Ty::Bool);
        }
    }

    fn mov(&mut self) {
        let all = self.all_live();
        let Some((src, ty)) = self.g.pick(&all) else { return };
        let dst = self.b.alloc_for_bank(ty.bank());
        self.b.mov(ty.bank(), dst, src);
        self.define(dst, ty);
    }

    fn group_len(&mut self) {
        if self.plan.groups == 0 {
            return;
        }
        let g_idx = self.g.below(self.plan.groups) as u8;
        let r = self.b.group_len(g_idx);
        self.define(r, Ty::U64);
        if self.g.chance(3, 4) {
            self.emit_registers(&[(r, Ty::U64)]);
        }
    }

    // ---- invocations --------------------------------------------------------------------------

    fn call_accounts(&mut self, count: usize) -> Vec<(u8, u8)> {
        let accounts = self.accounts();
        let mut records = Vec::new();
        for _ in 0..count {
            let Some((reference, slot)) = self.g.pick(&accounts) else { break };
            let mut flags = 0u8;
            if slot.flags & ACCOUNT_SIGNER != 0 && self.g.chance(2, 3) {
                flags |= ACCOUNT_SIGNER;
            }
            if slot.flags & ACCOUNT_WRITABLE != 0 && self.g.chance(2, 3) {
                flags |= ACCOUNT_WRITABLE;
            } else if slot.flags & ACCOUNT_DYNAMIC_WRITABLE != 0 && self.g.chance(2, 3) {
                flags |= ACCOUNT_DYNAMIC_WRITABLE;
            }
            records.push((reference, flags));
        }
        records
    }

    fn invoke(&mut self) {
        if self.cpi_budget < self.passes || !self.room(8) {
            self.value();
            return;
        }
        let mut targets = Vec::new();
        for (program, weight) in [
            (Program::Probe, 6),
            (Program::System, 3),
            (Program::Token, 1),
            (Program::Ballista, 1),
        ] {
            if let Some(slot) = self.program_slot(program) {
                targets.push((program, slot, weight));
            }
        }
        if self.scope == Scope::Rows {
            for (offset, slot) in self.plan.row.iter().enumerate() {
                if slot.role == Role::Program(Program::Probe) {
                    targets.push((Program::Probe, ITERATION_ACCOUNT_BIT | offset as u8, 8));
                }
            }
        }
        if targets.is_empty() {
            self.value();
            return;
        }
        let weights: Vec<u32> = targets.iter().map(|(_, _, w)| *w).collect();
        let (program, program_slot, _) = targets[self.g.weighted(&weights)];
        let group = (self.plan.groups > 0 && self.g.chance(1, 2))
            .then(|| self.g.below(self.plan.groups) as u8);

        let mut segments = Vec::new();
        let mut max_len = 0usize;
        let mut sets_return = false;
        let accounts = match program {
            Program::Probe | Program::ProbeCopy => {
                let op = [
                    probe::NOOP,
                    probe::SET_RETURN,
                    probe::WRITE_FIRST,
                    probe::RESIZE_FIRST,
                    probe::FAIL,
                    probe::INVOKE,
                    probe::TRANSFER,
                ][self.g.weighted(&[
                    4,
                    6,
                    2,
                    1,
                    if self.plan.friendly { 0 } else { 1 },
                    1,
                    2,
                ])];
                let mut prefix = vec![op];
                if matches!(op, probe::RESIZE_FIRST | probe::FAIL | probe::TRANSFER | probe::INVOKE) {
                    prefix.push(self.g.u8());
                }
                max_len += prefix.len();
                segments.push(Segment::Literal(self.b.blob(&prefix)));
                for _ in 0..self.g.range(0, 3) {
                    let (seg, width) = self.part(64);
                    segments.push(seg);
                    max_len += width;
                }
                if op == probe::SET_RETURN && max_len > 1 {
                    sets_return = true;
                }
                let count = if self.limits && self.g.chance(1, 4) {
                    self.g.range(16, 48)
                } else {
                    self.g.range(0, 4)
                };
                self.call_accounts(count)
            }
            Program::System => {
                let accts = self.accounts();
                let from: Vec<u8> = accts
                    .iter()
                    .filter(|(_, s)| {
                        s.flags & (ACCOUNT_SIGNER | ACCOUNT_WRITABLE) == ACCOUNT_SIGNER | ACCOUNT_WRITABLE
                    })
                    .map(|(r, _)| *r)
                    .collect();
                let to: Vec<u8> = accts
                    .iter()
                    .filter(|(_, s)| s.flags & ACCOUNT_WRITABLE != 0)
                    .map(|(r, _)| *r)
                    .collect();
                match (self.g.pick(&from), self.g.pick(&to)) {
                    (Some(from), Some(to)) => {
                        let amount = self.small_u64(5_000);
                        segments.push(Segment::Literal(self.b.blob(&[2, 0, 0, 0])));
                        segments.push(Segment::Register(DATA_REG_U64, amount));
                        max_len = 12;
                        vec![
                            (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                            (to, ACCOUNT_WRITABLE),
                        ]
                    }
                    _ if self.plan.friendly => {
                        self.value();
                        return;
                    }
                    _ => {
                        let len = self.g.range(1, 8);
                        let bytes = self.g.bytes(len);
                        segments.push(Segment::Literal(self.b.blob(&bytes)));
                        max_len = len;
                        let count = self.g.range(0, 2);
                        self.call_accounts(count)
                    }
                }
            }
            Program::Token => {
                if self.g.chance(2, 3) {
                    segments.push(Segment::Literal(self.b.blob(&[21])));
                    max_len = 1;
                    sets_return = true;
                } else {
                    let len = self.g.range(1, 10);
                    let bytes = self.g.bytes(len);
                    segments.push(Segment::Literal(self.b.blob(&bytes)));
                    max_len = len;
                }
                let count = self.g.range(1, 2);
                self.call_accounts(count)
            }
            Program::Ballista => {
                segments.push(Segment::Literal(self.b.blob(&[IX_RUN, RunFlags::NONE.raw()])));
                max_len = 2;
                let nested = self.slot_of_role(&Role::NestedTemplate).expect("nested slot");
                let mut accounts = vec![(nested as u8, 0)];
                let count = self.g.range(0, 2);
                accounts.extend(self.call_accounts(count));
                accounts
            }
        };

        let cpi = self
            .b
            .cpi_with_group(program_slot, &accounts, &segments, group.unwrap_or(NO_INDEX));
        self.b.set_cpi_max_data_len(cpi, max_len as u16);
        let guard = self.g.chance(1, 4).then(|| self.need(Ty::Bool));
        self.b.invoke(cpi, guard);
        self.cpi_budget -= self.passes;
        if !self.plan.calls.contains(&program) {
            self.plan.calls.push(program);
        }
        if guard.is_none() && self.if_depth == 0 && self.scope == Scope::Root {
            self.has_invoked_unconditionally = true;
        }
        if sets_return && self.has_invoked_unconditionally && self.g.chance(1, 2) && self.room(4) {
            let expected = if self.g.chance(1, 2) { Some(program_slot) } else { None };
            let cap = self.b.capture_return_data(expected);
            self.define(cap, Ty::Bytes(MAX_RETURN_DATA_LEN as u16));
        }
    }

    fn emit_output(&mut self, emit: bool) {
        if !self.room(6) {
            return;
        }
        if !emit && (self.scope != Scope::Root || self.if_depth > 0 || self.plan.sets_return_data) {
            return;
        }
        let mut parts = Vec::new();
        if emit {
            let len = self.g.range(MIN_EMIT_TAG_LEN, 8);
            let mut tag = self.g.bytes(len);
            if tag.starts_with(&RUN_EVENT_TAG_FAMILY) {
                tag[0] ^= 0x80;
            }
            parts.push(Segment::Literal(self.b.blob(&tag)));
            self.plan.emit_tags.push(tag);
        }
        for _ in 0..self.g.range(usize::from(!emit), 3) {
            let (seg, _) = self.part(64);
            parts.push(seg);
        }
        if emit {
            self.b.emit_data(&parts);
        } else {
            self.b.set_return_data(&parts);
            self.plan.sets_return_data = true;
        }
    }

    fn emit_registers(&mut self, regs: &[(u8, Ty)]) {
        if regs.is_empty() || !self.room(4) {
            return;
        }
        let len = self.g.range(MIN_EMIT_TAG_LEN, 8);
        let mut tag = self.g.bytes(len);
        if tag.starts_with(&RUN_EVENT_TAG_FAMILY) {
            tag[0] ^= 0x80;
        }
        let mut parts = vec![Segment::Literal(self.b.blob(&tag))];
        for &(reg, ty) in regs {
            if let Some(kind) = ty.full_encoding() {
                parts.push(Segment::Register(kind, reg));
            }
        }
        self.plan.emit_tags.push(tag);
        self.b.emit_data(&parts);
    }

    // ---- loops --------------------------------------------------------------------------------

    fn emit_loop(&mut self, foreach: bool) {
        self.mark_carry_limits();
        let (passes, count_opt) = if foreach {
            (self.plan.batch_max, None)
        } else {
            let max = if self.limits && self.g.chance(1, 3) {
                self.g.range(1, 24)
            } else {
                self.g.range(1, 6)
            };
            let val = if self.plan.friendly {
                self.g.below(max + 1)
            } else {
                self.g.below(max + 2)
            } as u64;
            // Count register must be defined BEFORE resetting loop scratch (Zone 0 if carry_marked?
            // No, reading Zone 1 before loop entry is fine as long as it's evaluated at loop header!).
            let count = self.b.const_u64(val);
            self.define(count, Ty::U64);
            (max, Some((count, max as u8)))
        };

        // Pick up to two Zone-0 U64 registers initialized before the loop to carry-update inside.
        let carried: Vec<u8> = (0..self.carry_limits[0])
            .filter(|&r| self.banks.w64[r as usize] == Some(Ty::U64))
            .take(2)
            .collect();

        // Start loop header.
        let header_pc = match count_opt {
            None => self.b.push_word(pack_b4(OP_FOREACH, 0, 0, 0)),
            Some((count, max)) => self
                .b
                .push_words2(pack_b4(OP_REPEAT, count, max, 0), 0),
        };
        let body_start = self.b.pc();

        let saved_scope = self.scope;
        let saved_passes = self.passes;
        self.reset_loop_scratch();
        self.scope = if foreach { Scope::Rows } else { Scope::Count };
        self.passes = passes;

        let statements = if self.limits { self.g.range(1, 5) } else { self.g.range(1, 4) };
        for _ in 0..statements {
            if !self.room(8) {
                break;
            }
            self.statement();
        }

        // Update carried Zone-0 U64 registers with exact same type (U64 -> U64).
        for &reg in &carried {
            if !self.room(4) {
                break;
            }
            let step = self.small_u64(8);
            let sum = self.b.alu64(ALU64_ADD_U64, reg, step);
            self.define(sum, Ty::U64);
            self.b.mov(BANK_W64, reg, sum);
        }

        // Occasionally emit BREAK_IF inside the loop.
        if self.g.chance(1, 3) && self.room(4) {
            let idx = self.b.loop_index();
            self.define(idx, Ty::U64);
            let limit = self.g.range(1, passes.max(1)) as u32;
            let done = self.b.cmp64_imm(CMP_GTE, idx, limit);
            self.define(done, Ty::Bool);
            self.b.break_if(done);
        }

        // Ensure body is non-empty.
        if self.b.pc() == body_start {
            let t = self.b.const_bool(true);
            self.define(t, Ty::Bool);
            self.b.require(t);
        }

        let body_words = (self.b.pc() - body_start) as u16;
        let [b0, b1] = body_words.to_le_bytes();
        match count_opt {
            None => {
                self.b.code_mut()[header_pc] = pack_b4(OP_FOREACH, 0, b0, b1);
            }
            Some(_) => {
                self.b.code_mut()[header_pc + 1] = pack_b4(b0, b1, 0, 0);
            }
        }

        self.loops += 1;
        self.scope = saved_scope;
        self.passes = saved_passes;
        self.reset_loop_scratch();

        if !carried.is_empty() && self.g.chance(1, 2) {
            let pairs: Vec<(u8, Ty)> = carried.into_iter().map(|r| (r, Ty::U64)).collect();
            self.emit_registers(&pairs);
        }
    }

    fn spend_cpi_budget(&mut self) {
        let Some(probe) = self.program_slot(Program::Probe) else { return };
        if self.cpi_budget == 0 || self.loops >= MAX_LOOPS || !self.room(10) || !self.g.chance(3, 4) {
            return;
        }
        let max = self.cpi_budget.min(32);
        let value = if self.g.chance(7, 8) {
            self.g.below(4) as u64
        } else {
            self.g.below(max + 1) as u64
        };
        let count = self.b.const_u64(value);
        self.define(count, Ty::U64);
        let noop = self.b.blob(&[probe::NOOP]);
        let cpi = self.b.cpi(probe, &[], &[Segment::Literal(noop)]);
        self.b.set_cpi_max_data_len(cpi, 1);
        self.b.repeat(count, max as u8, |body| {
            body.invoke(cpi, None);
        });
        self.loops += 1;
        self.cpi_budget -= max;
        if !self.plan.calls.contains(&Program::Probe) {
            self.plan.calls.push(Program::Probe);
        }
    }
}
