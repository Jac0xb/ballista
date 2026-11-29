//! Author Ballista templates from Rust with the shared `BVM2` `ProgramBuilder`.
//!
//! ```bash
//! cargo run -p ballista-sdk --example author_template
//! ```
//!
//! The builder emits the same `BVM2` bytecode as the declarative Rust and TypeScript compilers.

use ballista_sdk::{
    ballista_common::template::{
        ProgramView, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_WRITABLE, ALU64_ADD_U64,
        BANK_W64, CMP_LTE, DATA_REG_U64, INPUT_U64,
    },
    create_template_instruction, find_template_pda, template_hash, ProgramBuilder, Segment, ID,
    SYSTEM_PROGRAM_ID,
};
use solana_program::pubkey::Pubkey;

fn main() {
    let transfer = sol_transfer_template();
    let payroll = budgeted_payroll_template();
    let creator = Pubkey::new_unique();

    for (name, payload) in [("sol-transfer", transfer), ("budgeted-payroll", payroll)] {
        let program = ProgramView::parse(&payload).expect("payload parses");
        let manifest = program
            .verify(
                &ID.to_bytes(),
                0,
                Some(&|data| solana_sha256_hasher::hashv(data).to_bytes()),
            )
            .expect("payload verifies");
        let (template, bump) = find_template_pda(&creator, 1);
        let create = create_template_instruction(creator, 1, false, &payload);
        println!("{name}");
        println!("  bytes            {}", payload.len());
        println!("  sha256           {}", hex(&template_hash(&payload)));
        println!("  code words       {}", program.code.len());
        println!("  w64 registers    {}", program.header.regs_w64());
        println!("  expanded cpis    {}", manifest.max_expanded_cpis);
        println!("  worst-case cu    {}", manifest.worst_case_vm_cu());
        println!("  template pda     {template} (bump {bump})");
        println!("  create ix bytes  {}", create.data.len());
        println!("  payload hex      {}", hex(&payload));
    }
}

/// Transfer `lamports` from a signing sender to a recipient through the System Program.
fn sol_transfer_template() -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    // Fixed accounts, in the order callers must pass them after the template account.
    let system = builder.account(
        ACCOUNT_EXECUTABLE,
        Some(SYSTEM_PROGRAM_ID.to_bytes()),
        None,
        0,
    );
    let sender = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let recipient = builder.account(ACCOUNT_WRITABLE, None, None, 0);
    // Typed run inputs, in the order callers must encode them.
    let lamports_input = builder.input(INPUT_U64, 0);

    let lamports = builder.load_input(lamports_input);
    let discriminator = builder.blob(&[2, 0, 0, 0]); // SystemInstruction::Transfer
    let transfer = builder.cpi(
        system,
        &[
            (sender, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (recipient, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(discriminator),
            Segment::Register(DATA_REG_U64, lamports),
        ],
    );
    builder.invoke(transfer, None);
    builder.build().expect("transfer template builds")
}

/// Pay every row account `amount`, then require the total stays within `budget`. The running total
/// lives below `carry_limit_w64`, so it survives across iterations and after the loop.
fn budgeted_payroll_template() -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    let system = builder.account(
        ACCOUNT_EXECUTABLE,
        Some(SYSTEM_PROGRAM_ID.to_bytes()),
        None,
        0,
    );
    let treasury = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let recipient = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
    builder.batch(30, 1); // up to 30 rows, at least one

    let amount_input = builder.input(INPUT_U64, 0);
    let budget_input = builder.input(INPUT_U64, 0);
    let amount = builder.load_input(amount_input);
    let budget = builder.load_input(budget_input);
    let total = builder.const_u64(0);
    builder.mark_carry_limits();

    let discriminator = builder.blob(&[2, 0, 0, 0]);
    let transfer = builder.cpi(
        system,
        &[
            (treasury, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (recipient, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(discriminator),
            Segment::Register(DATA_REG_U64, amount),
        ],
    );
    builder.for_each(|body| {
        body.invoke(transfer, None);
        let sum = body.alu64(ALU64_ADD_U64, total, amount);
        body.mov(BANK_W64, total, sum);
    });
    let within_budget = builder.cmp64(CMP_LTE, total, budget);
    builder.require(within_budget);
    builder.build().expect("payroll template builds")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
