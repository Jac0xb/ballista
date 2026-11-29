//! `jupiterDepositExactOutput` against Jupiter and Kamino: sell 1 SOL through the snapshotted
//! route, and deposit exactly what it paid into Kamino's USDC reserve.

use {
    ballista_protocol_tests::{
        kamino,
        lending::{self, JUPITER, MARKET, SOL_TO_USDC, USDC_MINT, USDC_RESERVE},
        snapshot::{jupiter_ran, Leg},
        template::{self, Run},
        tx::{self, Failure, Outcome},
        wallet::{self, keypair, SOL, WSOL_MINT},
    },
    ballista_sdk::TOKEN_PROGRAM_ID,
    klend_interface::LendingError,
    litesvm::LiteSVM,
    solana_address::Address,
    solana_instruction::Instruction,
    solana_keypair::Keypair,
    solana_signer::Signer,
};

const NAME: &str = "jupiterDepositExactOutput";

struct Scene {
    owner: Keypair,
    leg: Leg,
    obligation: Address,
    template: Address,
}

/// Sets up the wallet the route was built for:
/// - it holds exactly the wrapped SOL the route sells, and an empty USDC account for the route to
///   pay into (rule 1);
/// - it has a Kamino obligation with its USDC farm user state.
fn scene() -> (LiteSVM, Scene) {
    let leg = lending::snapshot().route(SOL_TO_USDC).legs[0].clone();
    let mut svm = lending::svm();
    let owner = wallet::wallet();
    let o = owner.pubkey();
    wallet::fund(&mut svm, &o, 10 * SOL);
    assert_eq!(
        wallet::token_account(&mut svm, &o, &WSOL_MINT, leg.in_amount),
        leg.source_token_account
    );
    assert_eq!(
        wallet::token_account(&mut svm, &o, &USDC_MINT, 0),
        leg.destination_token_account
    );
    let obligation = lending::open_obligation(&mut svm, &owner, &[USDC_RESERVE]);
    let template = lending::upload(&mut svm, &template::examples()[NAME]);
    (
        svm,
        Scene {
            owner,
            leg,
            obligation,
            template,
        },
    )
}

fn run(svm: &LiteSVM, scene: &Scene, minimum_out: u64) -> Instruction {
    let examples = template::examples();
    let usdc = kamino::reserve_accounts(svm, &USDC_RESERVE);
    Run::new(scene.template, &examples[NAME])
        .account("jupiter", JUPITER, false, false)
        .account("kamino", kamino::KLEND, false, false)
        .account("tokenProgram", TOKEN_PROGRAM_ID, false, false)
        .account(
            "instructionsSysvar",
            kamino::INSTRUCTIONS_SYSVAR,
            false,
            false,
        )
        .account("owner", scene.owner.pubkey(), true, true)
        .account("sourceAta", scene.leg.source_token_account, true, false)
        .account(
            "destinationAta",
            scene.leg.destination_token_account,
            true,
            false,
        )
        .account("obligation", scene.obligation, true, false)
        .account("lendingMarket", MARKET, false, false)
        .account(
            "lendingMarketAuthority",
            kamino::lending_market_authority(&MARKET),
            false,
            false,
        )
        .account("reserve", USDC_RESERVE, true, false)
        .account("reserveLiquidityMint", usdc.liquidity_mint, false, false)
        .account("reserveLiquiditySupply", usdc.supply_vault, true, false)
        .account("reserveCollateralMint", usdc.collateral_mint, true, false)
        .account(
            "reserveDestinationDepositCollateral",
            usdc.collateral_supply,
            true,
            false,
        )
        .input_bytes("routeArgs", &scene.leg.route.args)
        .input_u64("minimumOut", minimum_out)
        .group("routeAccounts", lending::route_group(&scene.leg))
        .group(
            "farmAccounts",
            kamino::deposit_farm_accounts(svm, &scene.obligation, &USDC_RESERVE),
        )
        .build()
}

/// The run in a new slot, behind the refreshes klend needs in that slot. A first deposit needs only
/// the obligation's: klend's deposit refreshes its own reserve (`kamino_contract.rs` pins it).
/// Refreshing the reserve here as well is what the plan's probe measured, and is harmless.
fn send_run(svm: &mut LiteSVM, scene: &Scene, run: Instruction) -> Result<Outcome, Failure> {
    lending::send_run(
        svm,
        &scene.obligation,
        &[USDC_RESERVE],
        &scene.owner,
        run,
        &scene.leg.lookup_tables,
    )
}

#[test]
fn deposits_exactly_what_the_swap_produced() {
    let (mut svm, scene) = scene();
    let usdc = kamino::reserve_accounts(&svm, &USDC_RESERVE);
    // Replayed in the next slot, the slot the run lands in.
    let produced = lending::swap_output(&svm, &scene.leg);
    let supply_before = wallet::token_balance(&svm, &usdc.supply_vault);
    let collateral_before = wallet::token_balance(&svm, &usdc.collateral_supply);

    let run = run(&svm, &scene, produced);
    let outcome = send_run(&mut svm, &scene, run).unwrap_or_else(|failure| panic!("{failure:?}"));
    eprintln!(
        "{NAME}: {} CU, {} of them Ballista's own, {} bytes",
        outcome.compute_units,
        outcome.own_compute_units_of(&ballista_sdk::ID).unwrap(),
        outcome.size
    );

    assert_eq!(
        wallet::token_balance(&svm, &scene.leg.source_token_account),
        0
    );
    let taken = wallet::token_balance(&svm, &usdc.supply_vault) - supply_before;
    let left = wallet::token_balance(&svm, &scene.leg.destination_token_account);
    let minted = wallet::token_balance(&svm, &usdc.collateral_supply) - collateral_before;
    eprintln!("{NAME}: produced {produced}, deposited {taken}, left {left}, minted {minted}");
    assert!(minted > 0);
    assert_eq!(
        kamino::deposited(&svm, &scene.obligation, &USDC_RESERVE),
        minted
    );
    // The run asked Kamino for all of it; Kamino kept back only its cToken rounding.
    assert_eq!(
        kamino::deposits_requested(&outcome.logs),
        [(USDC_RESERVE, produced)]
    );
    kamino::assert_deposit_took_all_but_rounding(produced, taken, left, minted);
}

#[test]
fn a_floor_above_the_fill_refuses_at_swap_met_its_floor() {
    let (mut svm, scene) = scene();
    let usdc = kamino::reserve_accounts(&svm, &USDC_RESERVE);
    let produced = lending::swap_output(&svm, &scene.leg);
    let supply_before = wallet::token_balance(&svm, &usdc.supply_vault);

    let run = run(&svm, &scene, produced + 1);
    let failure = send_run(&mut svm, &scene, run).unwrap_err();
    tx::assert_requirement_failed(&failure, &template::examples()[NAME], "swapMetItsFloor");
    assert_eq!(
        wallet::token_balance(&svm, &usdc.supply_vault),
        supply_before
    );
    assert_eq!(kamino::deposited(&svm, &scene.obligation, &USDC_RESERVE), 0);
}

/// `route`'s platform fee rate and account are the run's builder's choice, and the deposit takes
/// whatever reached the destination. The template caps `platformFeeBps` at `MAX_PLATFORM_FEE_BPS`,
/// 0, so a 1% fee paid to an attacker's USDC account, at 2% slippage so that Jupiter's own check
/// would let it through, fails at `platformFeeWithinCap` before Jupiter runs, and nothing is
/// deposited. `findings/platform-fee.md`.
#[test]
fn a_hostile_platform_fee_fails_at_platform_fee_within_cap() {
    let (mut svm, mut scene) = scene();
    let attacker = keypair(b"ballista-protocol-tests-attacker").pubkey();
    let attacker_usdc = wallet::token_account(&mut svm, &attacker, &USDC_MINT, 0);
    scene.leg = scene.leg.with_platform_fee(100, 200, attacker_usdc);

    let run = run(&svm, &scene, 1);
    let failure =
        send_run(&mut svm, &scene, run).expect_err("a platform fee above the cap should fail");
    tx::assert_requirement_failed(
        &failure,
        &template::examples()[NAME],
        "platformFeeWithinCap",
    );
    assert!(!jupiter_ran(&JUPITER, &failure), "{failure:?}");
    assert_eq!(wallet::token_balance(&svm, &attacker_usdc), 0);
    assert_eq!(kamino::deposited(&svm, &scene.obligation, &USDC_RESERVE), 0);
    eprintln!(
        "{NAME}: refused a 100 bps fee at platformFeeWithinCap after {} CU in Ballista's run",
        failure.compute_units_of(&ballista_sdk::ID).unwrap()
    );
}

/// Why every template transaction starts in a new slot: klend counts an obligation refreshed
/// anywhere earlier in the slot as fresh.
#[test]
fn a_setup_refresh_hides_a_missing_refresh_until_the_slot_moves() {
    let (mut svm, scene) = scene();
    let refreshes = kamino::refreshes(&svm, &scene.obligation, &[]);
    lending::setup(&mut svm, &scene.owner, &[], refreshes);
    let bare = [lending::compute_limit(), run(&svm, &scene, 1)];

    let mut same_slot = svm.clone();
    tx::send(
        &mut same_slot,
        &scene.owner,
        &[],
        &bare,
        &scene.leg.lookup_tables,
    )
    .unwrap_or_else(|failure| panic!("in the setup's slot: {failure:?}"));

    lending::next_slot(&mut svm);
    let failure =
        tx::send(&mut svm, &scene.owner, &[], &bare, &scene.leg.lookup_tables).unwrap_err();
    kamino::refused(&failure, LendingError::ObligationStale);
}

/// `guardRouteAccounts` refuses any writable token account owned by `owner` smuggled into
/// `routeAccounts` outside `[sourceAta, destinationAta]` before Jupiter runs.
#[test]
fn an_extra_writable_owner_account_in_route_accounts_fails_at_guard_route_accounts() {
    let (mut svm, scene) = scene();
    let examples = template::examples();
    let example = &examples[NAME];
    let extra = keypair(b"ballista-protocol-tests-dep-extr");
    let owner = scene.owner.pubkey();
    let create = wallet::create_token_account(&svm, &owner, &extra.pubkey(), &USDC_MINT, &owner);
    tx::send(&mut svm, &scene.owner, &[&extra], &create, &[]).unwrap();

    let mut ix = run(&svm, &scene, 1);
    let route_len = usize::from(ix.data[2]);
    // Accounts layout: [template, fixed(15), routeAccounts(route_len), farmAccounts(farm_len)].
    let insert_at = 1 + example.fixed_accounts.len() + route_len;
    ix.accounts
        .insert(insert_at, solana_instruction::AccountMeta::new(extra.pubkey(), false));
    ix.data[2] += 1;

    let failure = send_run(&mut svm, &scene, ix).unwrap_err();
    tx::assert_ballista_failure(&failure, example, "SignerGroupViolation", "guardRouteAccounts");
    assert!(!jupiter_ran(&JUPITER, &failure), "{failure:?}");
}
