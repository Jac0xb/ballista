//! `jupiterDailyCapSwap` against the real programs: route `solToUsdc`, 1 SOL for USDC through
//! Meteora DLMM, gated by a `BVM2` zero-rent stateless SHA-256 Merkle allowlist committing
//! `(actor, callerCap)`, a global `MAX_SWAP_CAP` ceiling of 1.728 SOL, whole `routeArgs`
//! inspection, and `guardSignerGroup` over forwarded `actionAccounts`.
//!
//! Because the allowlist is a pinned 32-byte Merkle root inside the template (instead of BVM1's
//! rent-bearing `RegistryEntry` PDA), a caller's first swap pays zero extra rent beyond Jupiter's
//! own transaction.

use {
    ballista_protocol_tests::{
        snapshot::{Leg, LegInstructions, Snapshot, ROUTE_HEAD, SNAPSHOT_DIR},
        template::{examples, upload_immutable, Example, Run},
        tx::{
            self, assert_ballista_failure, assert_requirement_failed, Failure, Outcome,
        },
        wallet::{
            self, associated_token_address, fund, keypair, token_account, token_balance, SOL,
            TOKEN_ACCOUNT_LEN, WSOL_MINT,
        },
    },
    ballista_sdk::{
        ballista_common::template::ProgramView,
        template::{build_merkle_tree, hash_merkle_leaf_with_domain, MerkleMode, MerkleTree},
        CAP_ALL_PROGRAMS_PINNED, CAP_IMMUTABLE, CAP_NO_CLOCK, CAP_NO_SELF_REENTRY,
        SYSTEM_PROGRAM_ID, TOKEN_PROGRAM_ID,
    },
    litesvm::LiteSVM,
    solana_address::Address,
    solana_instruction::{AccountMeta, Instruction},
    solana_keypair::Keypair,
    solana_signer::Signer,
};

const TEMPLATE: &str = "jupiterDailyCapSwap";
const ROUTE: &str = "solToUsdc";
/// 150 USDC for SOL: a route that sells another mint than wrapped SOL.
const USDC_ROUTE: &str = "usdcToSol";
const TEMPLATE_ID: u16 = 13;
/// The template's global per-swap ceiling: 1.728 SOL in lamports.
const MAX_SWAP_CAP: u64 = 1_728_000_000;
/// Domain tag separating `(actor, callerCap)` allowlist leaves from internal Merkle nodes.
const ALLOWLIST_LEAF_DOMAIN: &[u8] = b"BVM2CAP1";
/// Placeholder root pinned in `fixtures/protocol-examples.json` for `jupiterDailyCapSwap`.
const PLACEHOLDER_ROOT: [u8; 32] = [0x42; 32];
/// The key of a caller other than the wallet the snapshot's routes were built for.
const SECOND_CALLER: &[u8; 32] = b"ballista-protocol-tests-caller-2";
/// The key of a caller not in the allowlist.
const OUTSIDER: &[u8; 32] = b"ballista-protocol-tests-outsider";
/// The key of a second wrapped-SOL account of the caller's, which the route never touches.
const DECOY: &[u8; 32] = b"ballista-protocol-tests-decoy-03";

/// Hashes `(actor, caller_cap)` with `ALLOWLIST_LEAF_DOMAIN` into a 32-byte Merkle leaf.
fn allowlist_leaf(actor: &Address, caller_cap: u64) -> [u8; 32] {
    let mut preimage = [0u8; 40];
    preimage[..32].copy_from_slice(actor.as_ref());
    preimage[32..40].copy_from_slice(&caller_cap.to_le_bytes());
    hash_merkle_leaf_with_domain(&preimage, ALLOWLIST_LEAF_DOMAIN)
}

/// Clones `example` with its placeholder `[0x42; 32]` allowlist root pubkey replaced in-place by
/// `root`, keeping every bytecode word and label PC identical to the fixture.
fn with_allowlist_root(example: &Example, root: [u8; 32]) -> Example {
    let view = ProgramView::parse(&example.payload).unwrap();
    let base = example.payload.as_ptr() as usize;
    let mut patched = example.clone();
    let mut replaced = 0usize;
    for record in view.pubkeys {
        if record.bytes == PLACEHOLDER_ROOT {
            let offset = (record.bytes.as_ptr() as usize) - base;
            patched.payload[offset..offset + 32].copy_from_slice(&root);
            replaced += 1;
        }
    }
    assert_eq!(
        replaced, 1,
        "expected exactly one placeholder allowlist root in pubkeys"
    );
    ProgramView::parse(&patched.payload).expect("patched payload parses");
    patched
}

/// A caller: its keypair, the leg built for it, its Merkle-committed cap, and its proof.
struct Caller {
    keypair: Keypair,
    leg: Leg,
    caller_cap: u64,
    proof: Vec<u8>,
}

impl Caller {
    fn address(&self) -> Address {
        self.keypair.pubkey()
    }
}

/// A fresh SVM with an allowlisted deployment of `jupiterDailyCapSwap` uploaded.
struct Cap {
    svm: LiteSVM,
    example: Example,
    template: Address,
    jupiter: Address,
    /// The route's leg as the snapshot holds it, built for [`wallet::wallet`].
    leg: Leg,
}

impl Cap {
    fn new(snapshot: &Snapshot, base: &Example, entries: &[(Address, u64)]) -> (Cap, MerkleTree) {
        let leaves: Vec<[u8; 32]> = entries
            .iter()
            .map(|(actor, cap)| allowlist_leaf(actor, *cap))
            .collect();
        let tree = build_merkle_tree(&leaves, MerkleMode::Sorted).unwrap();
        let example = with_allowlist_root(base, tree.root());
        let cap = Cap::from_example(snapshot, example);
        (cap, tree)
    }

    fn from_example(snapshot: &Snapshot, example: Example) -> Cap {
        let mut svm = snapshot.svm();
        let creator = keypair(b"ballista-protocol-tests-creator1");
        fund(&mut svm, &creator.pubkey(), 10 * SOL);
        let template = upload_immutable(&mut svm, &creator, TEMPLATE_ID, &example.payload);
        Cap {
            svm,
            example,
            template,
            jupiter: snapshot.named("jupiter"),
            leg: snapshot.route(ROUTE).legs[0].clone(),
        }
    }

    /// A caller holding 10 SOL on route `solToUsdc`.
    fn caller(&mut self, keypair: Keypair, caller_cap: u64, proof: Vec<u8>) -> Caller {
        let leg = self.leg.clone();
        self.caller_on(keypair, &leg, caller_cap, proof)
    }

    /// A caller holding 10 SOL with `leg` rebuilt for it (see [`rekeyed`]).
    fn caller_on(
        &mut self,
        keypair: Keypair,
        leg: &Leg,
        caller_cap: u64,
        proof: Vec<u8>,
    ) -> Caller {
        let address = keypair.pubkey();
        fund(&mut self.svm, &address, 10 * SOL);
        let leg = rekeyed(leg, &address);
        let head: Vec<Address> = leg.instructions.swap.accounts[..ROUTE_HEAD]
            .iter()
            .map(|meta| meta.pubkey)
            .collect();
        assert_eq!(
            head,
            [
                TOKEN_PROGRAM_ID,
                address,
                leg.source_token_account,
                leg.destination_token_account
            ]
        );
        Caller {
            keypair,
            leg,
            caller_cap,
            proof,
        }
    }

    fn run_builder<'a>(
        &'a self,
        caller: &Caller,
        source: Address,
        destination: Address,
        action_accounts: Vec<AccountMeta>,
        route_args: &[u8],
    ) -> Run<'a> {
        Run::new(self.template, &self.example)
            .account("actionProgram", self.jupiter, false, false)
            .account("tokenProgram", TOKEN_PROGRAM_ID, false, false)
            .account("actor", caller.address(), true, true)
            .account("sourceAta", source, true, false)
            .account("destinationAta", destination, true, false)
            .input_bytes("routeArgs", route_args)
            .input_u64("callerCap", caller.caller_cap)
            .input_bytes("allowlistProof", &caller.proof)
            .group("actionAccounts", action_accounts)
    }

    /// A run of `caller`'s leg, with `source` at `sourceAta` and `destination` at
    /// `destinationAta`.
    fn run(&self, caller: &Caller, source: Address, destination: Address) -> Instruction {
        let swap = &caller.leg.instructions.swap;
        self.run_builder(
            caller,
            source,
            destination,
            swap.accounts[ROUTE_HEAD..].to_vec(),
            &caller.leg.route.args,
        )
        .build()
    }

    /// Sends `run` in `route`'s place, between Jupiter's own setup and cleanup.
    fn send_ix(&mut self, caller: &Caller, run: Instruction) -> Result<Outcome, Failure> {
        let instructions = caller.leg.instructions.with_swap(run);
        tx::send(
            &mut self.svm,
            &caller.keypair,
            &[],
            &instructions,
            &caller.leg.lookup_tables,
        )
    }

    /// Sends `caller`'s run from its own source and destination accounts.
    fn act(&mut self, caller: &Caller) -> Result<Outcome, Failure> {
        let run = self.run(
            caller,
            caller.leg.source_token_account,
            caller.leg.destination_token_account,
        );
        self.send_ix(caller, run)
    }

    fn jupiter_ran(&self, failure: &Failure) -> bool {
        let invoked = format!("Program {} invoke", self.jupiter);
        failure.logs.iter().any(|line| line.starts_with(&invoked))
    }
}

/// `leg` rebuilt for `owner`: the wallet the snapshot's routes were built for, and its token
/// accounts for the leg's two mints, replaced by `owner` and `owner`'s wherever they appear.
fn rekeyed(leg: &Leg, owner: &Address) -> Leg {
    let wallet = wallet::wallet().pubkey();
    for (account, mint) in [
        (leg.source_token_account, leg.input_mint),
        (leg.destination_token_account, leg.output_mint),
    ] {
        assert_eq!(account, associated_token_address(&wallet, &mint));
    }
    let replacements = [
        (wallet, *owner),
        (
            leg.source_token_account,
            associated_token_address(owner, &leg.input_mint),
        ),
        (
            leg.destination_token_account,
            associated_token_address(owner, &leg.output_mint),
        ),
    ];
    let rekey = |instruction: &Instruction| Instruction {
        accounts: instruction
            .accounts
            .iter()
            .map(|meta| AccountMeta {
                pubkey: replacements
                    .iter()
                    .find(|(from, _)| *from == meta.pubkey)
                    .map_or(meta.pubkey, |(_, to)| *to),
                ..meta.clone()
            })
            .collect(),
        ..instruction.clone()
    };
    let instructions = &leg.instructions;
    Leg {
        instructions: LegInstructions {
            compute_budget: instructions.compute_budget.iter().map(rekey).collect(),
            setup: instructions.setup.iter().map(rekey).collect(),
            token_ledger: instructions.token_ledger.as_ref().map(rekey),
            swap: rekey(&instructions.swap),
            cleanup: instructions.cleanup.as_ref().map(rekey),
            other: instructions.other.iter().map(rekey).collect(),
        },
        source_token_account: replacements[1].1,
        destination_token_account: replacements[2].1,
        ..leg.clone()
    }
}

/// A wrapped-SOL token account of `owner`'s at `account`'s address, holding `amount`, made through
/// the System and Token programs as a wallet would make it.
fn wrapped_sol_account(
    svm: &mut LiteSVM,
    owner: &Keypair,
    account: &Keypair,
    amount: u64,
) -> Address {
    let address = account.pubkey();
    let rent = svm.minimum_balance_for_rent_exemption(TOKEN_ACCOUNT_LEN);
    let mut create = vec![0, 0, 0, 0];
    create.extend_from_slice(&(rent + amount).to_le_bytes());
    create.extend_from_slice(&u64::try_from(TOKEN_ACCOUNT_LEN).unwrap().to_le_bytes());
    create.extend_from_slice(TOKEN_PROGRAM_ID.as_ref());
    let mut initialize = vec![18];
    initialize.extend_from_slice(owner.pubkey().as_ref());
    let instructions = [
        Instruction {
            program_id: SYSTEM_PROGRAM_ID,
            accounts: vec![
                AccountMeta::new(owner.pubkey(), true),
                AccountMeta::new(address, true),
            ],
            data: create,
        },
        Instruction {
            program_id: TOKEN_PROGRAM_ID,
            accounts: vec![
                AccountMeta::new(address, false),
                AccountMeta::new_readonly(WSOL_MINT, false),
            ],
            data: initialize,
        },
    ];
    tx::send(svm, owner, &[account], &instructions, &[])
        .unwrap_or_else(|failure| panic!("making token account {address} failed: {failure:?}"));
    assert_eq!(token_balance(svm, &address), amount);
    address
}

/// Jupiter's own transaction for the leg, in a fresh SVM: the run's baseline. Returns its
/// outcome, the USDC it bought, and the lamports it cost the wallet, fee aside.
fn jupiter_alone(snapshot: &Snapshot, leg: &Leg) -> (Outcome, u64, u64) {
    let mut svm = snapshot.svm();
    let trader = wallet::wallet();
    fund(&mut svm, &trader.pubkey(), 10 * SOL);
    let outcome = tx::send(
        &mut svm,
        &trader,
        &[],
        &leg.instructions.all(),
        &leg.lookup_tables,
    )
    .unwrap_or_else(|failure| panic!("Jupiter's own transaction: {failure:?}"));
    let bought = token_balance(&svm, &leg.destination_token_account);
    let cost = 10 * SOL - svm.get_balance(&trader.pubkey()).unwrap() - outcome.fee;
    (outcome, bought, cost)
}

/// An allowlisted caller swaps 1 SOL for USDC with zero extra rent: the run fills identically to
/// Jupiter's own transaction and costs the caller zero lamports beyond Jupiter's own cost + fee.
/// Also verifies `RunChecked` pinning `CAP_ALL_PROGRAMS_PINNED | CAP_IMMUTABLE |
/// CAP_NO_SELF_REENTRY | CAP_NO_CLOCK`.
#[test]
fn an_allowlisted_swap_lands_with_zero_rent_and_matches_jupiter_alone() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let base = &examples[TEMPLATE];
    let first_kp = wallet::wallet();
    let second_kp = keypair(SECOND_CALLER);
    let entries = [
        (first_kp.pubkey(), 1_500_000_000),
        (second_kp.pubkey(), 1_200_000_000),
    ];
    let (mut cap, tree) = Cap::new(&snapshot, base, &entries);
    let caller = cap.caller(first_kp, entries[0].1, tree.proof_for(0));

    let checked = cap
        .run_builder(
            &caller,
            caller.leg.source_token_account,
            caller.leg.destination_token_account,
            caller.leg.instructions.swap.accounts[ROUTE_HEAD..].to_vec(),
            &caller.leg.route.args,
        )
        .build_checked(
            CAP_ALL_PROGRAMS_PINNED | CAP_IMMUTABLE | CAP_NO_SELF_REENTRY | CAP_NO_CLOCK,
        );
    let outcome = cap
        .send_ix(&caller, checked)
        .unwrap_or_else(|failure| panic!("{failure:?}"));

    let (alone, bought_alone, cost_alone) = jupiter_alone(&snapshot, &caller.leg);
    let bought = token_balance(&cap.svm, &caller.leg.destination_token_account);
    assert_eq!(bought, bought_alone);
    assert_eq!(cap.svm.get_account(&caller.leg.source_token_account), None);
    let cost = 10 * SOL - cap.svm.get_balance(&caller.address()).unwrap() - outcome.fee;
    // Stateless Merkle allowlist: zero rent beyond Jupiter's own transaction.
    assert_eq!(cost, cost_alone);

    let run_units = outcome.compute_units_of(&ballista_sdk::ID).unwrap();
    let route_units = outcome.compute_units_of(&cap.jupiter).unwrap();
    println!(
        "template: {} bytes; zero rent; run: {} CU ({run_units} in Ballista, {route_units} in Jupiter), {} bytes; Jupiter alone: {} CU, {} bytes",
        cap.example.payload.len(),
        outcome.compute_units,
        outcome.size,
        alone.compute_units,
        alone.size,
    );
}

/// An unallowlisted caller, a claimed cap different from what the Merkle leaf commits, a corrupted
/// proof, or the unpatched fixture placeholder root all fail at `callerInAllowlist` before Jupiter
/// runs.
#[test]
fn unallowlisted_caller_wrong_cap_or_bad_proof_fails_at_caller_in_allowlist() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let base = &examples[TEMPLATE];
    let first_kp = wallet::wallet();
    let second_kp = keypair(SECOND_CALLER);
    let entries = [
        (first_kp.pubkey(), 1_500_000_000),
        (second_kp.pubkey(), 1_200_000_000),
    ];
    let (mut cap, tree) = Cap::new(&snapshot, base, &entries);

    // 1. Caller not in the tree (borrowing caller 0's proof).
    let outsider = cap.caller(keypair(OUTSIDER), entries[0].1, tree.proof_for(0));
    let failure = cap.act(&outsider).unwrap_err();
    assert_requirement_failed(&failure, &cap.example, "callerInAllowlist");
    assert!(!cap.jupiter_ran(&failure), "{failure:?}");

    // 2. Allowlisted caller inflating its `callerCap` by 1 lamport.
    let inflated = cap.caller(wallet::wallet(), entries[0].1 + 1, tree.proof_for(0));
    let failure = cap.act(&inflated).unwrap_err();
    assert_requirement_failed(&failure, &cap.example, "callerInAllowlist");
    assert!(!cap.jupiter_ran(&failure), "{failure:?}");

    // 3. Allowlisted caller with a corrupted proof bit.
    let mut bad_proof = tree.proof_for(0);
    bad_proof[0] ^= 0x01;
    let corrupted = cap.caller(wallet::wallet(), entries[0].1, bad_proof);
    let failure = cap.act(&corrupted).unwrap_err();
    assert_requirement_failed(&failure, &cap.example, "callerInAllowlist");
    assert!(!cap.jupiter_ran(&failure), "{failure:?}");

    // 4. Unmodified fixture with placeholder `[0x42; 32]` root rejects a real caller's proof.
    let mut unpatched = Cap::from_example(&snapshot, base.clone());
    let caller = unpatched.caller(wallet::wallet(), entries[0].1, tree.proof_for(0));
    let failure = unpatched.act(&caller).unwrap_err();
    assert_requirement_failed(&failure, &unpatched.example, "callerInAllowlist");
    assert!(!unpatched.jupiter_ran(&failure), "{failure:?}");
}

/// Both the caller's Merkle-committed `callerCap` and the template's global `MAX_SWAP_CAP` bound
/// `inAmount` at `withinSwapCap`, before Jupiter runs.
#[test]
fn a_swap_over_caller_cap_or_global_cap_fails_at_within_swap_cap() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let base = &examples[TEMPLATE];
    let first_kp = wallet::wallet();
    let second_kp = keypair(SECOND_CALLER);
    // Caller 0 has a 0.5 SOL per-swap cap (below the 1 SOL route).
    // Caller 1 has a 3 SOL Merkle cap (above the 1.728 SOL global `MAX_SWAP_CAP`).
    let entries = [(first_kp.pubkey(), SOL / 2), (second_kp.pubkey(), 3 * SOL)];
    let (mut cap, tree) = Cap::new(&snapshot, base, &entries);

    // Caller 0's 1 SOL swap exceeds its 0.5 SOL Merkle-committed cap.
    let small_cap_caller = cap.caller(first_kp, entries[0].1, tree.proof_for(0));
    assert_eq!(small_cap_caller.leg.route.in_amount, SOL);
    let failure = cap.act(&small_cap_caller).unwrap_err();
    assert_requirement_failed(&failure, &cap.example, "withinSwapCap");
    assert!(!cap.jupiter_ran(&failure), "{failure:?}");

    // Caller 1's Merkle cap is 3 SOL, but asking for `MAX_SWAP_CAP + 1` still hits the global cap.
    let large_cap_caller = cap.caller(second_kp, entries[1].1, tree.proof_for(1));
    let over_global = large_cap_caller.leg.route.with_in_amount(MAX_SWAP_CAP + 1);
    let run = cap
        .run_builder(
            &large_cap_caller,
            large_cap_caller.leg.source_token_account,
            large_cap_caller.leg.destination_token_account,
            large_cap_caller.leg.instructions.swap.accounts[ROUTE_HEAD..].to_vec(),
            &over_global,
        )
        .build();
    let failure = cap.send_ix(&large_cap_caller, run).unwrap_err();
    assert_requirement_failed(&failure, &cap.example, "withinSwapCap");
    assert!(!cap.jupiter_ran(&failure), "{failure:?}");
}

/// Multiple allowlisted callers share one immutable template and each authenticates with its own
/// Merkle proof and cap.
#[test]
fn a_second_allowlisted_caller_lands_with_its_own_proof() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let base = &examples[TEMPLATE];
    let first_kp = wallet::wallet();
    let second_kp = keypair(SECOND_CALLER);
    let entries = [(first_kp.pubkey(), SOL), (second_kp.pubkey(), MAX_SWAP_CAP)];
    let (mut cap, tree) = Cap::new(&snapshot, base, &entries);
    let first = cap.caller(first_kp, entries[0].1, tree.proof_for(0));
    let second = cap.caller(second_kp, entries[1].1, tree.proof_for(1));

    cap.act(&first)
        .unwrap_or_else(|failure| panic!("{failure:?}"));
    let outcome = cap
        .act(&second)
        .unwrap_or_else(|failure| panic!("{failure:?}"));

    let bought = token_balance(&cap.svm, &second.leg.destination_token_account);
    assert!(
        bought >= second.leg.other_amount_threshold,
        "bought {bought} USDC units, under Jupiter's floor of {}",
        second.leg.other_amount_threshold
    );
    assert_eq!(cap.svm.get_account(&second.leg.source_token_account), None);
    println!(
        "second allowlisted caller: {} CU, {} in Ballista, {} in Jupiter; {} bytes",
        outcome.compute_units,
        outcome.compute_units_of(&ballista_sdk::ID).unwrap(),
        outcome.compute_units_of(&cap.jupiter).unwrap(),
        outcome.size,
    );
}

/// The cap counts lamports, so it takes wrapped SOL only. Selling USDC on route `usdcToSol` fails
/// at `spendsWrappedSol`, before the Merkle proof and the route.
#[test]
fn selling_usdc_fails_at_spends_wrapped_sol() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let base = &examples[TEMPLATE];
    let first_kp = wallet::wallet();
    let entries = [(first_kp.pubkey(), MAX_SWAP_CAP)];
    let (mut cap, tree) = Cap::new(&snapshot, base, &entries);
    let leg = snapshot.route(USDC_ROUTE).legs[0].clone();
    assert_eq!(leg.input_mint, snapshot.named("usdcMint"));
    let caller = cap.caller_on(first_kp, &leg, entries[0].1, tree.proof_for(0));
    token_account(
        &mut cap.svm,
        &caller.address(),
        &leg.input_mint,
        leg.in_amount,
    );

    let failure = cap.act(&caller).unwrap_err();
    assert_requirement_failed(&failure, &cap.example, "spendsWrappedSol");
    assert!(!cap.jupiter_ran(&failure), "{failure:?}");
    assert_eq!(
        token_balance(&cap.svm, &caller.leg.source_token_account),
        leg.in_amount
    );
}

/// Passing a wrapped-SOL decoy at `sourceAta` while `usdcToSol`'s `actionAccounts` still names the
/// caller's writable USDC account is caught before Jupiter even runs by `BVM2`'s
/// `guardActionAccounts` (`OP_GUARD_SIGNER_GROUP` -> `SignerGroupViolation`).
#[test]
fn a_wrapped_sol_decoy_at_the_source_is_blocked_at_guard_action_accounts() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let base = &examples[TEMPLATE];
    let first_kp = wallet::wallet();
    let entries = [(first_kp.pubkey(), MAX_SWAP_CAP)];
    let (mut cap, tree) = Cap::new(&snapshot, base, &entries);
    let leg = snapshot.route(USDC_ROUTE).legs[0].clone();
    let caller = cap.caller_on(first_kp, &leg, entries[0].1, tree.proof_for(0));
    token_account(
        &mut cap.svm,
        &caller.address(),
        &leg.input_mint,
        leg.in_amount,
    );
    let decoy = wrapped_sol_account(
        &mut cap.svm,
        &caller.keypair,
        &keypair(DECOY),
        leg.in_amount,
    );

    let run = cap.run(&caller, decoy, caller.leg.destination_token_account);
    let failure = cap.send_ix(&caller, run).unwrap_err();
    assert_ballista_failure(
        &failure,
        &cap.example,
        "SignerGroupViolation",
        "guardActionAccounts",
    );
    assert!(!cap.jupiter_ran(&failure), "{failure:?}");
    assert_eq!(
        token_balance(&cap.svm, &caller.leg.source_token_account),
        leg.in_amount
    );
    assert_eq!(token_balance(&cap.svm, &decoy), leg.in_amount);
}

/// A 1% platform fee paid to an attacker's USDC account, at 2% slippage so that Jupiter's own
/// check would let it through, fails at `platformFeeWithinCap` before Jupiter runs.
#[test]
fn a_hostile_platform_fee_fails_at_platform_fee_within_cap() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let base = &examples[TEMPLATE];
    let first_kp = wallet::wallet();
    let entries = [(first_kp.pubkey(), MAX_SWAP_CAP)];
    let (mut cap, tree) = Cap::new(&snapshot, base, &entries);
    let mut caller = cap.caller(first_kp, entries[0].1, tree.proof_for(0));
    let attacker = keypair(b"ballista-protocol-tests-attacker").pubkey();
    let attacker_usdc = token_account(&mut cap.svm, &attacker, &caller.leg.output_mint, 0);
    caller.leg = caller.leg.with_platform_fee(100, 200, attacker_usdc);

    let failure = cap
        .act(&caller)
        .expect_err("a platform fee above the cap should fail");
    assert_requirement_failed(&failure, &cap.example, "platformFeeWithinCap");
    assert!(!cap.jupiter_ran(&failure), "{failure:?}");
    assert_eq!(token_balance(&cap.svm, &attacker_usdc), 0);
}
