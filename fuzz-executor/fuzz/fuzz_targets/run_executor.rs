//! Coverage-guided native fuzzing of the `BVM2` bytecode executor.
#![no_main]

use ballista::processor::execute::{self, RunOrigin};
use ballista_common::instruction::{RunFlags, IX_RUN};
use ballista_common::template::ProgramView;
use ballista_fuzz_gen::scenario::{generate_scenario, Kind};
use ballista_fuzz_gen::source::{ByteSource, Gen};
use ballista_fuzz_gen::template::{generate_template, World};
use libfuzzer_sys::fuzz_target;
use pinocchio::account::{AccountView, RuntimeAccount, NOT_BORROWED};
use solana_address::Address;

const BALLISTA: [u8; 32] = [11; 32];
const PROBE: [u8; 32] = [12; 32];
const TOKEN: [u8; 32] = [13; 32];

struct AccountBuf {
    words: Vec<u64>,
}

impl AccountBuf {
    fn new(
        address: [u8; 32],
        owner: [u8; 32],
        lamports: u64,
        signer: bool,
        writable: bool,
        executable: bool,
        data: &[u8],
    ) -> Self {
        let header = core::mem::size_of::<RuntimeAccount>();
        let mut words = vec![0u64; (header + data.len()).div_ceil(8)];
        let account = RuntimeAccount {
            borrow_state: NOT_BORROWED,
            is_signer: u8::from(signer),
            is_writable: u8::from(writable),
            executable: u8::from(executable),
            padding: [0; 4],
            address: Address::new_from_array(address),
            owner: Address::new_from_array(owner),
            lamports,
            data_len: data.len() as u64,
        };
        unsafe {
            core::ptr::write(words.as_mut_ptr().cast::<RuntimeAccount>(), account);
            core::ptr::copy_nonoverlapping(
                data.as_ptr(),
                words.as_mut_ptr().cast::<u8>().add(header),
                data.len(),
            );
        }
        Self { words }
    }

    fn view(&mut self) -> AccountView {
        unsafe { AccountView::new_unchecked(self.words.as_mut_ptr().cast()) }
    }
}

fn valid_sysvar_data() -> Vec<u8> {
    let mut data = 1u16.to_le_bytes().to_vec();
    data.extend_from_slice(&4u16.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&BALLISTA);
    data.extend_from_slice(&2u16.to_le_bytes());
    data.push(IX_RUN);
    data.push(0);
    data.extend_from_slice(&0u16.to_le_bytes());
    data
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 8 {
        return;
    }
    let world = World::new(BALLISTA, PROBE, TOKEN);
    let mut source = ByteSource::new(data);
    let mut gen = Gen::new(&mut source);
    let plan = generate_template(&mut gen, &world);

    let program = match ProgramView::parse(&plan.bytes) {
        Ok(program) if program.verify(&BALLISTA, 0, None).is_ok() => program,
        _ => return,
    };

    let (template_addr, _) = Address::find_program_address(
        &[b"template", &[0x11; 32], &1u16.to_le_bytes()],
        &Address::new_from_array(BALLISTA),
    );
    let scenario = generate_scenario(&mut gen, &world, &plan, template_addr.to_bytes());

    let mut bufs: Vec<AccountBuf> = Vec::with_capacity(scenario.slots.len());
    for &index in &scenario.slots {
        let spec = &scenario.pool[index];
        let data = if matches!(spec.kind, Kind::Sysvar) {
            valid_sysvar_data()
        } else {
            spec.data.clone()
        };
        bufs.push(AccountBuf::new(
            spec.address,
            spec.owner,
            spec.lamports,
            spec.signer,
            spec.writable,
            spec.executable,
            &data,
        ));
    }
    let accounts: Vec<AccountView> = bufs.iter_mut().map(|buf| buf.view()).collect();
    let input = scenario.run_data.get(2..).unwrap_or(&[]);
    let _ = execute::run(
        &program,
        RunFlags::NONE,
        input,
        &accounts,
        RunOrigin::Stored {
            address: &template_addr,
            writable: scenario.pool[scenario.template].writable,
        },
    );
});
