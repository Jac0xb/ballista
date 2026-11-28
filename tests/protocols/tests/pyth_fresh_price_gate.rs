//! `pythFreshPriceGate` against the real programs: route `solToUsdc`, 1 SOL for USDC through
//! Meteora DLMM, run only while the snapshot's Pyth `PriceUpdateV2` SOL/USD price has a valid
//! 8-byte Anchor discriminator, `VerificationLevel::Full`, and is fresh, confident and in band.
//!
//! The gate passes `route` its token program, signer, `sourceAta`, and `destinationAta` itself,
//! guards `actionAccounts` with `OP_GUARD_SIGNER_GROUP`, and forwards the rest of the route's
//! accounts as its group.

use {
    ballista_protocol_tests::{
        oracle::{
            copy_pyth_feed, pyth_price, set_pyth_discriminator, set_pyth_price,
            to_partial_pyth_update, PythPrice, SOL_USD_FEED_ID, USDC_USD_FEED_ID,
        },
        snapshot::{jupiter_ran, warp, Leg, Snapshot, ROUTE_HEAD, SNAPSHOT_DIR},
        template::{examples, upload, Example, Run},
        tx::{self, assert_ballista_failure, assert_requirement_failed, Failure, Outcome},
        wallet::{
            self, create_token_account, fund, keypair, token_account, token_balance, SOL, WSOL_MINT,
        },
    },
    ballista_sdk::TOKEN_PROGRAM_ID,
    litesvm::LiteSVM,
    solana_address::Address,
    solana_clock::Clock,
    solana_instruction::{AccountMeta, Instruction},
    solana_keypair::Keypair,
    solana_signer::Signer,
};

const TEMPLATE: &str = "pythFreshPriceGate";
const ROUTE: &str = "solToUsdc";
const TEMPLATE_ID: u16 = 7;
/// SOL/USD's exponent, which the bounds below are in units of: hundred-millionths of a dollar.
const EXPONENT: i32 = -8;
/// A minute, in seconds.
const MAXIMUM_AGE: i64 = 60;
/// $0.10 at the feed's exponent of −8.
const MAXIMUM_CONFIDENCE: u64 = 10_000_000;
/// $100 and $150 at the feed's exponent of −8.
const FLOOR_PRICE: i64 = 10_000_000_000;
const CEILING_PRICE: i64 = 15_000_000_000;

/// What a run asks of the price.
#[derive(Clone, Copy, Debug)]
struct Terms {
    price_update: Address,
    feed_id: Address,
    exponent: i32,
    maximum_age: i64,
    maximum_confidence: u64,
    floor_price: i64,
    ceiling_price: i64,
}

/// A fresh SVM with the template uploaded and the actor holding SOL, which Jupiter's setup wraps.
struct Gate {
    svm: LiteSVM,
    actor: Keypair,
    template: Address,
    leg: Leg,
    jupiter: Address,
    /// The snapshot's SOL/USD price update.
    sol_usd: Address,
}

impl Gate {
    fn new(snapshot: &Snapshot, example: &Example) -> Gate {
        let mut svm = snapshot.svm();
        let actor = wallet::wallet();
        let creator = keypair(b"ballista-protocol-tests-creator1");
        for key in [actor.pubkey(), creator.pubkey()] {
            fund(&mut svm, &key, 10 * SOL);
        }
        let template = upload(&mut svm, &creator, TEMPLATE_ID, &example.payload);
        let leg = snapshot.route(ROUTE).legs[0].clone();
        let head: Vec<Address> = leg.instructions.swap.accounts[..ROUTE_HEAD]
            .iter()
            .map(|meta| meta.pubkey)
            .collect();
        assert_eq!(
            head,
            [
                TOKEN_PROGRAM_ID,
                actor.pubkey(),
                leg.source_token_account,
                leg.destination_token_account
            ]
        );
        Gate {
            svm,
            actor,
            template,
            leg,
            jupiter: snapshot.named("jupiter"),
            sol_usd: snapshot.named("pythSolUsd"),
        }
    }

    /// The terms a trader selling SOL would set: the SOL/USD price, at its exponent of −8, at most
    /// a minute old, confident to $0.10, between $100 and $150.
    fn terms(&self) -> Terms {
        Terms {
            price_update: self.sol_usd,
            feed_id: SOL_USD_FEED_ID,
            exponent: EXPONENT,
            maximum_age: MAXIMUM_AGE,
            maximum_confidence: MAXIMUM_CONFIDENCE,
            floor_price: FLOOR_PRICE,
            ceiling_price: CEILING_PRICE,
        }
    }

    fn run_with_group(
        &self,
        example: &Example,
        terms: Terms,
        action_accounts: Vec<AccountMeta>,
    ) -> Instruction {
        Run::new(self.template, example)
            .account("priceUpdate", terms.price_update, false, false)
            .account("actionProgram", self.jupiter, false, false)
            .account("tokenProgram", TOKEN_PROGRAM_ID, false, false)
            .account("actor", self.actor.pubkey(), true, true)
            .account("sourceAta", self.leg.source_token_account, true, false)
            .account(
                "destinationAta",
                self.leg.destination_token_account,
                true,
                false,
            )
            .input_pubkey("feedId", terms.feed_id)
            .input_i32("exponent", terms.exponent)
            .input_i64("maximumAge", terms.maximum_age)
            .input_u64("maximumConfidence", terms.maximum_confidence)
            .input_i64("floorPrice", terms.floor_price)
            .input_i64("ceilingPrice", terms.ceiling_price)
            .input_bytes("routeArgs", &self.leg.route.args)
            .group("actionAccounts", action_accounts)
            .build()
    }

    fn run(&self, example: &Example, terms: Terms) -> Instruction {
        let swap = &self.leg.instructions.swap;
        self.run_with_group(example, terms, swap.accounts[ROUTE_HEAD..].to_vec())
    }

    /// Sends a run on `terms` in `route`'s place, between Jupiter's own setup and cleanup.
    fn act(&mut self, example: &Example, terms: Terms) -> Result<Outcome, Failure> {
        let run = self.run(example, terms);
        self.send(run)
    }

    fn send(&mut self, run: Instruction) -> Result<Outcome, Failure> {
        let instructions = self.leg.instructions.with_swap(run);
        tx::send(
            &mut self.svm,
            &self.actor,
            &[],
            &instructions,
            &self.leg.lookup_tables,
        )
    }

    /// Moves the clock on by `seconds`, and the slot at mainnet's 400 ms a slot (write rule 3).
    fn wait(&mut self, seconds: u64) {
        warp(&mut self.svm, seconds * 5 / 2, seconds);
    }

    /// The route ran: Jupiter paid at least its own slippage floor into the USDC account, and the
    /// cleanup closed the wrapped SOL account the route emptied. Returns what it paid.
    fn assert_the_route_ran(&self) -> u64 {
        let leg = &self.leg;
        let received = token_balance(&self.svm, &leg.destination_token_account);
        assert!(
            received >= leg.other_amount_threshold,
            "bought {received} USDC units, under Jupiter's floor of {}",
            leg.other_amount_threshold
        );
        assert_eq!(self.svm.get_account(&leg.source_token_account), None);
        received
    }
}

/// Jupiter's own transaction for the leg, in a fresh SVM: the run's baseline. Returns its outcome
/// and the USDC it bought.
fn jupiter_alone(snapshot: &Snapshot, leg: &Leg) -> (Outcome, u64) {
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
    (outcome, bought)
}

#[test]
fn a_fresh_price_in_band_lets_the_route_run() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    let price = pyth_price(&gate.svm, &gate.sol_usd);
    let age = gate.svm.get_sysvar::<Clock>().unix_timestamp - price.publish_time;
    // The snapshot's price meets the terms with room to spare.
    assert!(
        (0..MAXIMUM_AGE).contains(&age)
            && price.conf < MAXIMUM_CONFIDENCE
            && price.exponent == EXPONENT
            && (FLOOR_PRICE + 1..CEILING_PRICE).contains(&price.price),
        "{age} s old: {price:?}"
    );

    let outcome = gate
        .act(example, gate.terms())
        .unwrap_or_else(|failure| panic!("{failure:?}"));
    let received = gate.assert_the_route_ran();

    // The gate adds checks, not trades: the route fills as in Jupiter's own transaction.
    let (alone, bought_alone) = jupiter_alone(&snapshot, &gate.leg);
    assert_eq!(received, bought_alone);
    let run_units = outcome.compute_units_of(&ballista_sdk::ID).unwrap();
    let route_units = outcome.compute_units_of(&gate.jupiter).unwrap();
    println!(
        "price {} (exponent {}), {age} s old, confidence {}: bought {received} USDC units",
        price.price, price.exponent, price.conf,
    );
    println!(
        "run: {} CU in the transaction, {run_units} in Ballista's run, {route_units} of them \
         Jupiter's; {} bytes",
        outcome.compute_units, outcome.size,
    );
    println!(
        "Jupiter alone: {} CU in the transaction, {} in route; {} bytes",
        alone.compute_units,
        alone.compute_units_of(&gate.jupiter).unwrap(),
        alone.size,
    );
}

/// P94: A Pyth `PriceUpdateV2` with `VerificationLevel::Partial { num_signatures }` shifts every
/// subsequent Borsh field (`feed_id`, `price`, `conf`, `exponent`, `publish_time`) by +1 byte.
/// Because `priceIsFullyVerified` checks byte 40 == `Full` (`1`) first, the run is refused before
/// reading any shifted field or calling Jupiter.
#[test]
fn a_partial_pyth_update_fails_at_price_is_fully_verified() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    to_partial_pyth_update(&mut gate.svm, &gate.sol_usd, 5);

    let failure = gate.act(example, gate.terms()).unwrap_err();
    assert_requirement_failed(&failure, example, "priceIsFullyVerified");
    assert!(!jupiter_ran(&gate.jupiter, &failure), "{failure:?}");
}

/// P94: `priceUpdate` pins the 8-byte Anchor `PriceUpdateV2` account discriminator. Another Pyth
/// Receiver-owned account type with a different discriminator fails `AccountConstraintFailed` at
/// slot 0 before step 0 runs.
#[test]
fn a_wrong_price_update_discriminator_fails_account_constraint() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    set_pyth_discriminator(&mut gate.svm, &gate.sol_usd, [0xaa; 8]);

    let failure = gate.act(example, gate.terms()).unwrap_err();
    assert_eq!(
        tx::ballista_error(&failure),
        Some(("AccountConstraintFailed", 0)),
        "{failure:?}"
    );
    assert!(!jupiter_ran(&gate.jupiter, &failure), "{failure:?}");
}

/// Freshness is Pyth's own rule, `publish_time + maximum_age >= now`. With the clock moved on
/// until the price is exactly `maximumAge` old, the route still runs; one second later the run
/// fails at `priceIsFresh`.
#[test]
fn a_price_older_than_maximum_age_fails_at_price_is_fresh() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    let published = pyth_price(&gate.svm, &gate.sol_usd).publish_time;
    let now = gate.svm.get_sysvar::<Clock>().unix_timestamp;
    let until_the_edge = u64::try_from(published + MAXIMUM_AGE - now)
        .expect("the snapshot's price is at most a minute old");

    gate.wait(until_the_edge);
    assert_eq!(
        gate.svm.get_sysvar::<Clock>().unix_timestamp - published,
        MAXIMUM_AGE
    );
    gate.act(example, gate.terms())
        .unwrap_or_else(|failure| panic!("{failure:?}"));
    gate.assert_the_route_ran();

    gate.wait(1);
    let failure = gate.act(example, gate.terms()).unwrap_err();
    assert_requirement_failed(&failure, example, "priceIsFresh");
}

/// The band is inclusive. A price one raw unit, a hundred-millionth of a dollar, outside either
/// end fails at that end's requirement; a band that is the price alone lets the route run.
#[test]
fn a_band_that_excludes_the_price_fails_at_its_edge() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    let price = pyth_price(&gate.svm, &gate.sol_usd).price;
    let terms = gate.terms();

    let failure = gate
        .act(
            example,
            Terms {
                floor_price: price + 1,
                ..terms
            },
        )
        .unwrap_err();
    assert_requirement_failed(&failure, example, "priceAboveFloor");
    let failure = gate
        .act(
            example,
            Terms {
                ceiling_price: price - 1,
                ..terms
            },
        )
        .unwrap_err();
    assert_requirement_failed(&failure, example, "priceBelowCeiling");

    // A failed run changes nothing but the fee payer's balance.
    let exact = Terms {
        floor_price: price,
        ceiling_price: price,
        ..terms
    };
    gate.act(example, exact)
        .unwrap_or_else(|failure| panic!("{failure:?}"));
    gate.assert_the_route_ran();
}

/// A price from another feed is refused, even one inside the band.
#[test]
fn a_price_from_another_feed_fails_at_the_feed_pin() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    let usdc_usd = copy_pyth_feed(&mut gate.svm, &gate.sol_usd, &USDC_USD_FEED_ID);
    let terms = Terms {
        price_update: usdc_usd,
        ..gate.terms()
    };

    let failure = gate.act(example, terms).unwrap_err();
    assert_requirement_failed(&failure, example, "priceIsTheExpectedFeed");

    let named = Terms {
        feed_id: USDC_USD_FEED_ID,
        ..terms
    };
    gate.act(example, named)
        .unwrap_or_else(|failure| panic!("{failure:?}"));
    gate.assert_the_route_ran();
}

/// A price at another exponent is refused, even one whose raw integers pass every other check.
#[test]
fn a_price_at_another_exponent_fails_at_the_exponent_pin() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    let market = pyth_price(&gate.svm, &gate.sol_usd);
    assert_eq!(market.exponent, EXPONENT);
    let moved = PythPrice {
        exponent: -7,
        ..market
    };
    set_pyth_price(&mut gate.svm, &gate.sol_usd, moved);

    let failure = gate.act(example, gate.terms()).unwrap_err();
    assert_requirement_failed(&failure, example, "priceExponentIsExpected");

    let named = Terms {
        exponent: moved.exponent,
        ..gate.terms()
    };
    gate.act(example, named)
        .unwrap_or_else(|failure| panic!("{failure:?}"));
    gate.assert_the_route_ran();
}

/// `guardActionAccounts` refuses any writable token account owned by `actor` smuggled into
/// `actionAccounts` outside `[sourceAta, destinationAta]` before Jupiter runs.
#[test]
fn an_extra_writable_actor_account_in_action_accounts_fails_at_guard_action_accounts() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    let extra = keypair(b"ballista-protocol-tests-extra-01");
    let actor = gate.actor.pubkey();
    let create = create_token_account(&gate.svm, &actor, &extra.pubkey(), &WSOL_MINT, &actor);
    tx::send(&mut gate.svm, &gate.actor, &[&extra], &create, &[]).unwrap();

    let mut group = gate.leg.instructions.swap.accounts[ROUTE_HEAD..].to_vec();
    group.push(AccountMeta::new(extra.pubkey(), false));
    let run = gate.run_with_group(example, gate.terms(), group);
    let failure = gate.send(run).unwrap_err();
    assert_ballista_failure(&failure, example, "SignerGroupViolation", "guardActionAccounts");
    assert!(!jupiter_ran(&gate.jupiter, &failure), "{failure:?}");
}

/// The gate's action is a Jupiter `route`, whose platform fee rate and account are the run's
/// builder's choice. The template caps `platformFeeBps` at `MAX_PLATFORM_FEE_BPS`, 0, so a 1% fee
/// paid to an attacker's USDC account fails at `platformFeeWithinCap` before Jupiter runs.
#[test]
fn a_hostile_platform_fee_fails_at_platform_fee_within_cap() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let examples = examples();
    let example = &examples[TEMPLATE];
    let mut gate = Gate::new(&snapshot, example);
    let attacker = keypair(b"ballista-protocol-tests-attacker").pubkey();
    let attacker_usdc = token_account(&mut gate.svm, &attacker, &gate.leg.output_mint, 0);
    gate.leg = gate.leg.with_platform_fee(100, 200, attacker_usdc);

    let failure = gate
        .act(example, gate.terms())
        .expect_err("a platform fee above the cap should fail");
    assert_requirement_failed(&failure, example, "platformFeeWithinCap");
    assert!(!jupiter_ran(&gate.jupiter, &failure), "{failure:?}");
    assert_eq!(token_balance(&gate.svm, &attacker_usdc), 0);
    println!(
        "refused a 100 bps fee at platformFeeWithinCap after {} CU in Ballista's run",
        failure.compute_units_of(&ballista_sdk::ID).unwrap()
    );
}
