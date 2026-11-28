//! Random runs of a generated `BVM2` template: the accounts the caller passes, with duplicates,
//! flags, owners, and discriminators chosen to mostly satisfy the template's declarations and
//! sometimes not; the run data (`IX_RUN | RunFlags::NONE | groups | inputs`); and the
//! transaction's other instructions.

use ballista_common::instruction::{RunFlags, IX_RUN};
use ballista_common::template::*;

use crate::source::Gen;
use crate::template::{probe, Program, Role, Slot, TemplatePlan, World, ALL_PROGRAMS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Program(Program),
    Sysvar,
    Template,
    User,
    ProbeData,
    TokenData,
}

#[derive(Clone, Debug)]
pub struct AccountSpec {
    pub address: [u8; 32],
    pub owner: [u8; 32],
    pub lamports: u64,
    pub data: Vec<u8>,
    pub executable: bool,
    pub signer: bool,
    pub writable: bool,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub struct Extra {
    pub accounts: Vec<usize>,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Scenario {
    pub pool: Vec<AccountSpec>,
    pub template: usize,
    pub slots: Vec<usize>,
    /// The whole instruction data, starting with `[IX_RUN, RunFlags::NONE]`.
    pub run_data: Vec<u8>,
    pub iterations: usize,
    pub group_lengths: Vec<u8>,
    pub before: Vec<Extra>,
    pub after: Vec<Extra>,
    pub wrap: Option<u8>,
    pub mutation: Option<&'static str>,
}

impl Scenario {
    pub fn address(&self, index: usize) -> [u8; 32] {
        self.pool[index].address
    }
}

#[derive(Clone, Debug)]
enum Value {
    Bool(u8),
    U8(u8),
    U16(u16),
    U32(u32),
    I32(i32),
    U64(u64),
    I64(i64),
    U128(u128),
    Pubkey([u8; 32]),
    Bytes(Vec<u8>),
}

impl Value {
    fn encode(&self, output: &mut Vec<u8>) {
        match self {
            Value::Bool(b) | Value::U8(b) => output.push(*b),
            Value::U16(v) => output.extend_from_slice(&v.to_le_bytes()),
            Value::U32(v) => output.extend_from_slice(&v.to_le_bytes()),
            Value::I32(v) => output.extend_from_slice(&v.to_le_bytes()),
            Value::U64(v) => output.extend_from_slice(&v.to_le_bytes()),
            Value::I64(v) => output.extend_from_slice(&v.to_le_bytes()),
            Value::U128(v) => output.extend_from_slice(&v.to_le_bytes()),
            Value::Pubkey(v) => output.extend_from_slice(v),
            Value::Bytes(bytes) => {
                output.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
                output.extend_from_slice(bytes);
            }
        }
    }
}

struct ScenarioGen<'a, 'g> {
    g: &'a mut Gen<'g>,
    world: &'a World,
    plan: &'a TemplatePlan,
    template_address: [u8; 32],
    pool: Vec<AccountSpec>,
}

pub fn generate_scenario(
    g: &mut Gen,
    world: &World,
    plan: &TemplatePlan,
    template_address: [u8; 32],
) -> Scenario {
    let mut generator = ScenarioGen {
        g,
        world,
        plan,
        template_address,
        pool: Vec::new(),
    };
    generator.run()
}

impl ScenarioGen<'_, '_> {
    fn add(&mut self, spec: AccountSpec) -> usize {
        if let Some(existing) = self.find(&spec.address) {
            return existing;
        }
        self.pool.push(spec);
        self.pool.len() - 1
    }

    fn find(&self, address: &[u8; 32]) -> Option<usize> {
        self.pool.iter().position(|spec| &spec.address == address)
    }

    fn fresh_address(&mut self) -> [u8; 32] {
        let mut address = [0u8; 32];
        for byte in address.iter_mut() {
            *byte = self.g.u8();
        }
        address[0] = 0xf0 | (address[0] & 0x0f);
        address[31] = 0xe7;
        while self.find(&address).is_some() {
            address[1] = address[1].wrapping_add(1);
        }
        address
    }

    fn lamports(&mut self) -> u64 {
        match self.g.below(6) {
            0 => 0,
            1 => self.g.below(10_000) as u64,
            2 => 1_000_000 + self.g.below(10_000_000) as u64,
            _ => 10_000_000_000,
        }
    }

    fn data(&mut self, len: usize) -> Vec<u8> {
        if self.plan.friendly {
            (0..len)
                .map(|_| if self.g.chance(1, 4) { self.g.below(16) as u8 } else { 0 })
                .collect()
        } else {
            self.g.bytes(len)
        }
    }

    fn base_pool(&mut self) {
        for program in ALL_PROGRAMS {
            self.add(AccountSpec {
                address: self.world.program(program),
                owner: [0; 32],
                lamports: 1,
                data: Vec::new(),
                executable: true,
                signer: false,
                writable: false,
                kind: Kind::Program(program),
            });
        }
        self.add(AccountSpec {
            address: INSTRUCTIONS_SYSVAR_ID,
            owner: [0; 32],
            lamports: 0,
            data: Vec::new(),
            executable: false,
            signer: false,
            writable: false,
            kind: Kind::Sysvar,
        });
        self.add(AccountSpec {
            address: self.template_address,
            owner: self.world.ballista,
            lamports: 0,
            data: Vec::new(),
            executable: false,
            signer: false,
            writable: false,
            kind: Kind::Template,
        });
        for user in self.world.users.clone() {
            let lamports = self.lamports();
            let len = if self.g.chance(1, 5) { self.g.range(1, 100) } else { 0 };
            let data = self.data(len);
            self.add(AccountSpec {
                address: user,
                owner: SYSTEM_PROGRAM_ADDRESS,
                lamports,
                data,
                executable: false,
                signer: false,
                writable: false,
                kind: Kind::User,
            });
        }
        for account in self.world.probe_data.clone() {
            let len = self.g.range(0, 140);
            let data = self.data(len);
            let lamports = 2_000_000 + self.g.below(1000) as u64;
            self.add(AccountSpec {
                address: account,
                owner: self.world.probe,
                lamports,
                data,
                executable: false,
                signer: false,
                writable: false,
                kind: Kind::ProbeData,
            });
        }
    }

    fn fresh(&mut self, owner: [u8; 32], min_len: usize, disc: Option<&(u16, Vec<u8>)>) -> usize {
        let address = self.fresh_address();
        let len = min_len + if self.g.chance(1, 2) { 0 } else { self.g.below(48) };
        let mut data = self.data(len);
        if let Some((off, bytes)) = disc {
            let start = *off as usize;
            if start + bytes.len() <= data.len() {
                data[start..start + bytes.len()].copy_from_slice(bytes);
            }
        }
        let kind = if owner == self.world.probe {
            Kind::ProbeData
        } else if owner == self.world.token || owner == TOKEN_2022_PROGRAM_ADDRESS {
            Kind::TokenData
        } else {
            Kind::User
        };
        let lamports = if len == 0 {
            self.lamports()
        } else {
            2_000_000 + self.g.below(5000) as u64
        };
        self.add(AccountSpec {
            address,
            owner,
            lamports,
            data,
            executable: false,
            signer: false,
            writable: false,
            kind,
        })
    }

    fn program_index(&self, program: Program) -> usize {
        self.find(&self.world.program(program)).expect("in base pool")
    }

    fn is_ballista_pda(&self, index: usize) -> bool {
        matches!(self.pool[index].kind, Kind::Template)
            || self.pool[index].owner == self.world.ballista
    }

    fn grant(&mut self, index: usize, flags: u8) {
        let spec = &self.pool[index];
        let program_or_sysvar = matches!(spec.kind, Kind::Program(_) | Kind::Sysvar);
        if flags & ACCOUNT_SIGNER != 0 && !program_or_sysvar && !self.is_ballista_pda(index) {
            self.pool[index].signer = true;
        }
        if flags & ACCOUNT_WRITABLE != 0 && !program_or_sysvar {
            self.pool[index].writable = true;
        } else if flags & ACCOUNT_DYNAMIC_WRITABLE != 0 && !program_or_sysvar && self.g.chance(1, 2) {
            self.pool[index].writable = true;
        }
    }

    fn satisfies(&self, index: usize, slot: &Slot) -> bool {
        let spec = &self.pool[index];
        let fixed_role = matches!(spec.kind, Kind::Program(_) | Kind::Sysvar);
        let owner_ok = match (slot.owner_a, slot.owner_b) {
            (None, _) => true,
            (Some(a), None) => spec.owner == a,
            (Some(a), Some(b)) => spec.owner == a || spec.owner == b,
        };
        let disc_ok = match &slot.disc {
            None => true,
            Some((off, bytes)) => spec
                .data
                .get(*off as usize..*off as usize + bytes.len())
                .is_some_and(|s| s == bytes.as_slice()),
        };
        slot.address.is_none_or(|addr| spec.address == addr)
            && (slot.flags & ACCOUNT_EXECUTABLE == 0 || spec.executable)
            && owner_ok
            && spec.data.len() >= slot.min_len as usize
            && disc_ok
            && (slot.flags & ACCOUNT_SIGNER == 0 || !(fixed_role || self.is_ballista_pda(index)))
            && (slot.flags & ACCOUNT_WRITABLE == 0 || !fixed_role)
    }

    fn satisfy(&mut self, slot: &Slot, assigned: &[usize]) -> usize {
        if !assigned.is_empty() && self.g.chance(1, 8) {
            let candidates: Vec<usize> = assigned
                .iter()
                .copied()
                .filter(|&i| self.satisfies(i, slot))
                .collect();
            if let Some(index) = self.g.pick(&candidates) {
                self.grant(index, slot.flags);
                return index;
            }
        }
        if !self.plan.friendly && !assigned.is_empty() && self.g.chance(1, 40) {
            let index = assigned[self.g.below(assigned.len())];
            self.grant(index, slot.flags);
            return index;
        }
        let index = if let Some(address) = slot.address {
            match self.find(&address) {
                Some(index) => index,
                None => self.fresh(
                    slot.owner_a.unwrap_or(SYSTEM_PROGRAM_ADDRESS),
                    slot.min_len as usize,
                    slot.disc.as_ref(),
                ),
            }
        } else if slot.flags & ACCOUNT_EXECUTABLE != 0 {
            let program = if slot.role == Role::Program(Program::Probe) && self.g.chance(7, 8) {
                if self.g.chance(1, 2) { Program::Probe } else { Program::ProbeCopy }
            } else {
                ALL_PROGRAMS[self.g.below(ALL_PROGRAMS.len())]
            };
            self.program_index(program)
        } else {
            let owner = match (slot.owner_a, slot.owner_b) {
                (Some(a), Some(b)) => if self.g.chance(1, 2) { a } else { b },
                (Some(a), None) => a,
                (None, _) => match self.g.below(4) {
                    0 => self.world.probe,
                    _ => SYSTEM_PROGRAM_ADDRESS,
                },
            };
            if owner == self.world.ballista {
                self.find(&self.template_address).expect("in base pool")
            } else {
                self.fresh(owner, slot.min_len as usize, slot.disc.as_ref())
            }
        };
        self.grant(index, slot.flags);
        index
    }

    fn value(&mut self, input_type: u8, max_len: u16) -> Value {
        match input_type {
            INPUT_BOOL => Value::Bool(if !self.plan.friendly && self.g.chance(1, 40) {
                2
            } else {
                self.g.below(2) as u8
            }),
            INPUT_U8 => Value::U8(if self.plan.friendly { self.g.below(64) as u8 } else { self.g.u8() }),
            INPUT_U16 => Value::U16(if self.plan.friendly { self.g.below(500) as u16 } else { self.g.u64() as u16 }),
            INPUT_U32 => Value::U32(if self.plan.friendly { self.g.below(1000) as u32 } else { self.g.u64() as u32 }),
            INPUT_I32 => Value::I32(if self.plan.friendly { self.g.below(200) as i32 - 100 } else { self.g.u64() as i32 }),
            INPUT_U64 => Value::U64(if self.plan.friendly { self.g.below(1000) as u64 } else { self.g.interesting_u64() }),
            INPUT_I64 => Value::I64(if self.plan.friendly { self.g.below(2001) as i64 - 1000 } else { self.g.interesting_i64() }),
            INPUT_U128 => Value::U128(if self.plan.friendly { self.g.below(1000) as u128 } else { self.g.interesting_u128() }),
            INPUT_PUBKEY => {
                if self.g.chance(2, 3) {
                    let index = self.g.below(self.pool.len());
                    Value::Pubkey(self.pool[index].address)
                } else {
                    let mut key = [0u8; 32];
                    key[0] = self.g.u8();
                    Value::Pubkey(key)
                }
            }
            _ => {
                let len = if !self.plan.friendly && self.g.chance(1, 40) {
                    max_len as usize + 1
                } else {
                    self.g.below(max_len as usize + 1)
                };
                Value::Bytes(self.g.bytes(len))
            }
        }
    }

    fn run(&mut self) -> Scenario {
        self.base_pool();
        let plan = self.plan;
        let inputs: Vec<Value> = plan
            .inputs
            .iter()
            .map(|inp| self.value(inp.input_type, inp.max_len))
            .collect();

        let mut runtime: Vec<usize> = Vec::with_capacity(plan.fixed.len());
        for slot in &plan.fixed {
            let assigned = runtime.clone();
            let index = match &slot.role {
                Role::Program(program) => {
                    let mut index = self.program_index(*program);
                    if !plan.friendly && slot.address.is_none() && self.g.chance(1, 6) {
                        let other = ALL_PROGRAMS[self.g.below(ALL_PROGRAMS.len())];
                        index = self.program_index(other);
                    }
                    index
                }
                Role::Sysvar => self.find(&INSTRUCTIONS_SYSVAR_ID).expect("in base pool"),
                Role::NestedTemplate => {
                    if self.g.chance(2, 3) {
                        self.find(&self.template_address).expect("in base pool")
                    } else {
                        self.satisfy(slot, &assigned)
                    }
                }
                Role::Plain => self.satisfy(slot, &assigned),
            };
            runtime.push(index);
        }

        let iterations = if plan.batch_max == 0 {
            0
        } else if plan.friendly || self.g.chance(9, 10) {
            self.g.range(plan.batch_min, plan.batch_max)
        } else {
            self.g.below(plan.batch_max + 2)
        };
        let mut row_values = Vec::new();
        for _ in 0..iterations {
            for slot in &plan.row {
                let assigned = runtime.clone();
                let index = self.satisfy(slot, &assigned);
                runtime.push(index);
            }
            for inp in &plan.row_inputs {
                row_values.push(self.value(inp.input_type, inp.max_len));
            }
        }

        let mut group_lengths = Vec::new();
        let max_extra = MAX_RUNTIME_ACCOUNTS.saturating_sub(1 + runtime.len());
        let mut remaining_extra = max_extra;
        for group in 0..plan.groups {
            let len = self.g.below(4).min(remaining_extra);
            remaining_extra -= len;
            group_lengths.push(len as u8);
            let mut members = Vec::with_capacity(len);
            let needs_sorted = plan
                .guards
                .iter()
                .any(|gd| gd.group == group && (gd.flags & GUARD_FLAG_REQUIRE_SORTED_UNIQUE) != 0);
            for _ in 0..len {
                let idx = if self.g.chance(1, 2) {
                    self.fresh(SYSTEM_PROGRAM_ADDRESS, 0, None)
                } else {
                    self.g.below(self.pool.len())
                };
                let flags = if self.g.chance(1, 2) { ACCOUNT_WRITABLE } else { 0 };
                self.grant(idx, flags);
                members.push(idx);
            }
            if needs_sorted && plan.friendly {
                members.sort_by_key(|&i| self.pool[i].address);
                members.dedup_by_key(|i| self.pool[*i].address);
                *group_lengths.last_mut().unwrap() = members.len() as u8;
            }
            runtime.extend(members);
        }

        let mut run_data = vec![IX_RUN, RunFlags::NONE.raw()];
        run_data.extend_from_slice(&group_lengths);
        for value in inputs.iter().chain(row_values.iter()) {
            value.encode(&mut run_data);
        }

        // Stray privileges: transaction may mark accounts writable/signer beyond template requirements.
        for _ in 0..self.g.below(3) {
            let index = self.g.below(self.pool.len());
            let flags = if self.g.chance(1, 2) { ACCOUNT_WRITABLE } else { ACCOUNT_SIGNER };
            self.grant(index, flags);
        }

        let template = self.find(&self.template_address).expect("in base pool");
        if self.g.chance(1, 10) {
            self.pool[template].writable = true;
        }

        let mut mutation = None;
        if !plan.friendly && self.g.chance(1, 10) {
            mutation = Some(self.mutate(&mut runtime, &mut run_data));
        }

        let before = (0..self.g.below(3)).map(|_| self.extra()).collect();
        let after = (0..self.g.below(3)).map(|_| self.extra()).collect();
        let wrap = self
            .g
            .chance(1, 10)
            .then(|| if self.g.chance(1, 2) { 0 } else { self.g.u8() });

        Scenario {
            pool: std::mem::take(&mut self.pool),
            template,
            slots: runtime,
            run_data,
            iterations,
            group_lengths,
            before,
            after,
            wrap,
            mutation,
        }
    }

    fn mutate(&mut self, runtime: &mut Vec<usize>, run_data: &mut Vec<u8>) -> &'static str {
        match self.g.below(8) {
            0 if run_data.len() > 2 => {
                let at = 2 + self.g.below(run_data.len() - 2);
                run_data[at] ^= 1 << self.g.below(8);
                "flipped a bit of the run data"
            }
            1 if run_data.len() > 2 => {
                let cut = 1 + self.g.below((run_data.len() - 2).min(4));
                run_data.truncate(run_data.len() - cut);
                "truncated the run data"
            }
            2 => {
                let extra = self.g.range(1, 3);
                run_data.extend(self.g.bytes(extra));
                "appended to the run data"
            }
            3 if !runtime.is_empty() => {
                runtime.pop();
                "dropped the last runtime account"
            }
            4 => {
                let index = self.g.below(self.pool.len());
                runtime.push(index);
                "added a runtime account"
            }
            5 if !runtime.is_empty() => {
                let at = self.g.below(runtime.len());
                let index = self.g.below(self.pool.len());
                runtime[at] = index;
                "replaced a runtime account"
            }
            6 => {
                let signers: Vec<usize> = (0..self.pool.len())
                    .filter(|i| self.pool[*i].signer)
                    .collect();
                match self.g.pick(&signers) {
                    Some(index) => {
                        self.pool[index].signer = false;
                        "withheld a signature"
                    }
                    None => "nothing to withhold",
                }
            }
            _ => {
                let writable: Vec<usize> = (0..self.pool.len())
                    .filter(|i| self.pool[*i].writable)
                    .collect();
                match self.g.pick(&writable) {
                    Some(index) => {
                        self.pool[index].writable = false;
                        "made a writable account read-only"
                    }
                    None => "nothing to demote",
                }
            }
        }
    }

    fn extra(&mut self) -> Extra {
        let mut accounts = Vec::new();
        for _ in 0..self.g.below(4) {
            let index = self.g.below(self.pool.len());
            if matches!(self.pool[index].kind, Kind::Program(_) | Kind::Sysvar) {
                continue;
            }
            if self.g.chance(1, 4) {
                self.grant(index, ACCOUNT_WRITABLE);
            }
            accounts.push(index);
        }
        let op = [
            probe::NOOP,
            probe::WRITE_FIRST,
            probe::RESIZE_FIRST,
            probe::TRANSFER,
        ][self.g.weighted(&[6, 1, 1, 1])];
        let mut data = vec![op];
        let len = self.g.below(12);
        data.extend(self.g.bytes(len));
        Extra { accounts, data }
    }
}
