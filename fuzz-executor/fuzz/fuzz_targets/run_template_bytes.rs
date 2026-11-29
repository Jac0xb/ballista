//! Coverage-guided native fuzzing of the `BVM2` executor on raw template bytes.
#![no_main]

use ballista::processor::execute::{self, GrantExecContext, GrantOrigin, RunOrigin};
use ballista_common::instruction::{RunFlags, IX_RUN};
use ballista_common::template::*;
use ballista_fuzz_gen::source::{Gen, SplitMix64};
use libfuzzer_sys::fuzz_target;
use pinocchio::account::{AccountView, RuntimeAccount, NOT_BORROWED};
use solana_address::Address;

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
    data.extend_from_slice(&BALLISTA_PROGRAM_ADDRESS);
    data.extend_from_slice(&2u16.to_le_bytes());
    data.push(IX_RUN);
    data.push(0);
    data.extend_from_slice(&0u16.to_le_bytes());
    data
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ *byte as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn synthesize(
    program: &ProgramView,
    constraint: &AccountConstraint,
    index: usize,
    vault_addr: Option<[u8; 32]>,
    g: &mut Gen,
) -> AccountBuf {
    let pubkey = |i: u8| program.pubkeys.get(i as usize).map(|r| r.bytes);
    let mut address = [0u8; 32];
    address[0] = 0xf0;
    address[1..9].copy_from_slice(&(index as u64).to_le_bytes());
    let address = if constraint.address_index != NO_INDEX {
        pubkey(constraint.address_index).unwrap_or(address)
    } else if (constraint.flags & ACCOUNT_VAULT_SIGNER) != 0 {
        vault_addr.unwrap_or(address)
    } else {
        address
    };
    let owner = if constraint.owner_a_index != NO_INDEX {
        pubkey(constraint.owner_a_index).unwrap_or([0; 32])
    } else {
        [0; 32]
    };
    let mut data = if address == INSTRUCTIONS_SYSVAR_ID {
        valid_sysvar_data()
    } else {
        const MAX_SYNTHESIZED: usize = 16 * 1024;
        let len = constraint.min_data_len().min(MAX_SYNTHESIZED) + g.below(24);
        g.bytes(len)
    };
    if constraint.disc_len() > 0 && address != INSTRUCTIONS_SYSVAR_ID {
        let start = constraint.disc_offset();
        let end = start + constraint.disc_len();
        if end <= data.len() {
            let bstart = constraint.disc_blob_offset();
            if let Some(expected) = program.blob.get(bstart..bstart + constraint.disc_len()) {
                data[start..end].copy_from_slice(expected);
            }
        }
    }
    let honest = !g.chance(1, 10);
    let writable = honest
        && ((constraint.flags & ACCOUNT_WRITABLE) != 0
            || ((constraint.flags & ACCOUNT_DYNAMIC_WRITABLE) != 0 && g.chance(1, 2)));
    AccountBuf::new(
        address,
        owner,
        1_000_000_000,
        honest && constraint.flags & ACCOUNT_SIGNER != 0,
        writable,
        constraint.flags & ACCOUNT_EXECUTABLE != 0,
        &data,
    )
}

fn encode_input(descriptor: &InputDescriptor, g: &mut Gen, out: &mut Vec<u8>) {
    match descriptor.input_type {
        INPUT_BOOL => out.push(g.below(2) as u8),
        INPUT_U8 => out.push(g.u8()),
        INPUT_U16 => out.extend_from_slice(&(g.u64() as u16).to_le_bytes()),
        INPUT_U32 => out.extend_from_slice(&(g.u64() as u32).to_le_bytes()),
        INPUT_I32 => out.extend_from_slice(&(g.u64() as i32).to_le_bytes()),
        INPUT_U64 => out.extend_from_slice(&g.interesting_u64().to_le_bytes()),
        INPUT_I64 => out.extend_from_slice(&g.interesting_i64().to_le_bytes()),
        INPUT_U128 => out.extend_from_slice(&g.interesting_u128().to_le_bytes()),
        INPUT_PUBKEY => out.extend_from_slice(&g.bytes(32)),
        _ => {
            let len = g.below(descriptor.max_len() + 1);
            out.extend_from_slice(&(len as u16).to_le_bytes());
            out.extend_from_slice(&g.bytes(len));
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(program) = ProgramView::parse(data) else { return };
    let is_grant = match program.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None) {
        Ok(_) => false,
        Err(TemplateError::VaultPolicyNotEligible(_))
            if program
                .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
                .is_ok() =>
        {
            true
        }
        Err(_) => return,
    };

    let mut source = SplitMix64::new(fnv(data));
    let mut g = Gen::new(&mut source);
    let header = program.header;
    let fixed = header.fixed_account_count();
    let stride = header.batch_stride();

    let owner = [0x22u8; 32];
    let delegate = [0x33u8; 32];
    let salt: u16 = 1;
    let grant_id: u16 = 1;
    let ballista_id = Address::new_from_array(BALLISTA_PROGRAM_ADDRESS);
    let template_addr = Address::new_from_array([0x7e; 32]);
    let (vault_addr, vault_bump) = Address::find_program_address(
        &[VAULT_SEED, &owner, &salt.to_le_bytes()],
        &ballista_id,
    );
    let (grant_addr, grant_bump) = Address::find_program_address(
        &[GRANT_SEED, &owner, &salt.to_le_bytes(), &grant_id.to_le_bytes()],
        &ballista_id,
    );
    let vault_bytes = is_grant.then_some(vault_addr.to_bytes());

    let mut bufs = Vec::new();
    for index in 0..fixed {
        bufs.push(synthesize(
            &program,
            &program.accounts[index],
            index,
            vault_bytes,
            &mut g,
        ));
    }
    let iterations = if stride == 0 {
        0
    } else {
        g.range(header.batch_min_iterations(), header.batch_max_iterations())
    };
    for row in 0..iterations {
        for offset in 0..stride {
            let index = fixed + row * stride + offset;
            bufs.push(synthesize(
                &program,
                &program.accounts[fixed + offset],
                index,
                vault_bytes,
                &mut g,
            ));
        }
    }
    let mut run_data = Vec::new();
    for _ in 0..header.account_group_count() {
        let len = g.below(3);
        run_data.push(len as u8);
        for member in 0..len {
            let index = 0x1000 + bufs.len() + member;
            bufs.push(AccountBuf::new(
                [index as u8; 32],
                [0; 32],
                1,
                false,
                g.chance(1, 2),
                false,
                &[],
            ));
        }
    }
    let fixed_in = header.fixed_input_count().min(program.inputs.len());
    for descriptor in &program.inputs[..fixed_in] {
        encode_input(descriptor, &mut g, &mut run_data);
    }
    let row_inputs = program.inputs.get(fixed_in..).unwrap_or(&[]);
    for _ in 0..iterations {
        for descriptor in row_inputs {
            encode_input(descriptor, &mut g, &mut run_data);
        }
    }
    let accounts: Vec<AccountView> = bufs.iter_mut().map(|buf| buf.view()).collect();
    if is_grant {
        let state_len = g.below(MAX_GRANT_STATE_LEN + 1) as u8;
        let state_bytes = g.bytes(state_len as usize);
        let bp_len = g.below(129);
        let bound_params = g.bytes(bp_len);
        let grant_hdr = GrantAccountHeader::new(
            grant_bump,
            vault_bump,
            0,
            state_len,
            salt,
            grant_id,
            owner,
            template_addr.to_bytes(),
            [0x44; 32],
            delegate,
            EMPTY_BOUND_PARAMS_HASH,
            10,
            0,
            0,
        )
        .expect("valid grant header");
        let mut grant_data = Vec::with_capacity(GRANT_ACCOUNT_HEADER_LEN + state_len as usize);
        grant_data.extend_from_slice(grant_hdr.as_bytes());
        grant_data.extend_from_slice(&state_bytes);
        let mut grant_buf = AccountBuf::new(
            grant_addr.to_bytes(),
            BALLISTA_PROGRAM_ADDRESS,
            1_000_000_000,
            false,
            true,
            false,
            &grant_data,
        );
        let mut grant_view = grant_buf.view();
        let mut state_buf = [0u8; MAX_GRANT_STATE_LEN];
        state_buf[..state_len as usize].copy_from_slice(&state_bytes);
        let mut grant_ctx = GrantExecContext {
            owner,
            policy_template: template_addr.to_bytes(),
            delegate,
            caller: delegate,
            vault_addr: vault_addr.to_bytes(),
            salt_le: salt.to_le_bytes(),
            vault_bump: [vault_bump],
            max_runs: 10,
            runs_used_before: 0,
            expiry_ts: 0,
            ready_slot: 0,
            state_len,
            state_dirty: false,
            bound_params: &bound_params,
            state_buf,
        };
        let grant_origin = GrantOrigin {
            template: &template_addr,
            template_writable: false,
            grant: &grant_addr,
            vault: &vault_addr,
        };
        let _ = execute::run_grant(
            &program,
            RunFlags::NONE,
            &run_data,
            &accounts,
            RunOrigin::Grant(&grant_origin),
            &mut grant_view,
            &mut grant_ctx,
        );
    } else {
        let _ = execute::run(
            &program,
            RunFlags::NONE,
            &run_data,
            &accounts,
            RunOrigin::Stored {
                address: &template_addr,
                writable: false,
            },
        );
    }
});
