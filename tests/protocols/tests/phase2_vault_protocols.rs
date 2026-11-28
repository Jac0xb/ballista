//! Phase 2 Capabilities (`PolicyVault` + `Grant` + `RunAsGrant` + `VaultOwnerInvoke`) against
//! the real mainnet snapshot (Jupiter v6 + Meteora DLMM + Pyth `PriceUpdateV2` + SPL Token +
//! Associated Token Program + System Program).
//!
//! 1. **Deferred Squads Swap (`fixtures/deferred-squads-swap.hex`)**:
//!    - Immutable upload with `TEMPLATE_FLAG_IMMUTABLE` and `CAP_VAULT_ELIGIBLE` verification
//!      (plus rejection of mutable upload via Strict Vault Gate `VaultPolicyNotEligible` `6138`).
//!    - Monday `CreateGrant` with Squads-style `owner != payer` (`owner` read-only signer,
//!      `relayer` pays fees & rent), `max_runs = 1`, `GRANT_FLAG_PUBLIC_DELEGATE |
//!      GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST`, future `ready_slot`, `expiry_ts`, and
//!      `bound_params_hash` committing `(inAmount, minBps, maxOracleAgeSeconds, pythFeedId,
//!      daoDestAta)`.
//!    - Enforcement of `GrantNotReady` (`6039`) before `ready_slot`, `BoundParamsHashMismatch`
//!      (`6043`) on tampered `bound_params`, `RequirementFailed` at `daoDestMatchesBound` on a
//!      swapped destination ATA, `InvalidRentRecipient` (`6042`) on attacker rent redirection,
//!      and `SignerGroupViolation` at `guardRouteAccounts` on an extra vault-owned token account.
//!    - Wednesday permissionless keeper `RunAsGrant` through live mainnet Jupiter v6 + Meteora
//!      DLMM + Pyth `PriceUpdateV2` with a Lighthouse v2 post-condition trailer, verifying exact
//!      token deltas matching Jupiter's own fill, `grant_pda` auto-close, 100% rent refund to
//!      `owner` (Squads vault), and replay rejection with `InvalidGrantAccount` (`6034`).
//!    - `RevokeGrant` blocking `RunAsGrant` with `GrantRevoked` (`6037`), and expired
//!      permissionless `CloseGrant` enforcing `GrantNotExpired` (`6041`) before expiry, rejecting
//!      attacker rent theft (`InvalidRentRecipient` `6042`), and refunding 100% rent to `owner`.
//! 2. **`VaultOwnerInvoke` Escape Hatch on Real Mainnet Snapshot**:
//!    - Unconditional owner rescue of both SPL tokens (Token CPI signed by `vault_pda`) and native
//!      SOL (`System::Transfer` signed by `vault_pda`) in both passthrough mode (`flags = 0`) and
//!      explicit `(writable_mask, signer_mask)` mode (`flags = 1`).
//!    - Security enforcement: non-owner rejection (`InvalidVaultAccount` `6046` /
//!      `MissingRequiredSignature`), explicit-mask privilege escalation checks, and
//!      `target_program == ballista_sdk::ID` rejection (`SelfReentryForbidden` `6047`).

use {
    ballista_protocol_tests::{
        decode_hex,
        oracle::{pyth_price, set_pyth_price, PythPrice, SOL_USD_FEED_ID},
        snapshot::{jupiter_ran, warp, Leg, Snapshot, ROUTE_HEAD, SNAPSHOT_DIR},
        template::upload_immutable,
        tx::{self, ballista_error, Failure, Outcome},
        wallet::{
            self, associated_token_address, fund, keypair, token_account, token_balance, SOL,
            WSOL_MINT,
        },
    },
    ballista_sdk::{
        ballista_common::template::{
            TemplateAccount, GRANT_ACCOUNT_HEADER_LEN, TEMPLATE_ACCOUNT_VERSION,
        },
        close_grant, create_grant, create_template_instruction, decode_ballista_error,
        decode_grant_account, find_grant_pda, find_policy_vault_pda, hash_bound_params,
        is_vault_eligible, revoke_grant, run_as_grant, run_instruction, template_hash,
        vault_owner_invoke, BoundParamsBuilder, CreateGrantParams, PostConditionBuilder,
        RunAsGrantParams, RunInputs, VaultOwnerInvokeParams, ASSOCIATED_TOKEN_PROGRAM_ID,
        CAP_HAS_GROUPS, CAP_IMMUTABLE, CAP_NO_UNSCANNED_GROUPS, CAP_USES_CLOCK,
        CAP_USES_GRANT_STATE, CAP_USES_VAULT_SIGNING, CAP_VAULT_ELIGIBLE,
        GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST, GRANT_FLAG_PUBLIC_DELEGATE, GRANT_FLAG_REVOKED,
        SYSTEM_PROGRAM_ID, TOKEN_PROGRAM_ID,
    },
    litesvm::LiteSVM,
    serde::Deserialize,
    solana_address::Address,
    solana_clock::Clock,
    solana_instruction::{AccountMeta, Instruction},
    solana_keypair::Keypair,
    solana_signer::Signer,
    solana_transaction::{InstructionError, TransactionError},
    std::collections::BTreeMap,
};

const DEFERRED_SQUADS_SWAP_HEX: &str = include_str!("../../../fixtures/deferred-squads-swap.hex");
const MANIFEST_JSON: &str = include_str!("../../../fixtures/manifest.json");

const ROUTE: &str = "solToUsdc";
const TEMPLATE_ID: u16 = 42;
const VAULT_SALT: u16 = 7;
const GRANT_ID: u16 = 1;
/// 99.00% of Pyth fair value (1% max slippage tolerance).
const MIN_BPS: u64 = 9_900;
/// Maximum acceptable Pyth price age on Wednesday (seconds).
const MAX_ORACLE_AGE_SECONDS: i64 = 60;
/// Slots between Monday grant creation and Wednesday execution (~2 days at 400 ms/slot).
const MONDAY_TO_WEDNESDAY_SLOTS: u64 = 432_000;
/// Seconds between Monday grant creation and Wednesday execution (48 hours).
const MONDAY_TO_WEDNESDAY_SECONDS: u64 = 172_800;
/// Grant expiry window from Monday (72 hours).
const GRANT_EXPIRY_WINDOW_SECONDS: i64 = 259_200;
/// SPL Token `Mint::decimals` byte offset.
const MINT_DECIMALS_OFFSET: usize = 44;

/// Source-map entry from `fixtures/manifest.json` so step-label assertions stay coupled to the
/// compiled fixture rather than hardcoded program counters.
#[derive(Deserialize)]
struct ManifestEntry {
    #[serde(rename = "sourceMap")]
    source_map: Vec<SourceMapEntry>,
}

#[derive(Deserialize)]
struct SourceMapEntry {
    pc: u16,
    label: Option<String>,
}

fn deferred_swap_labels() -> BTreeMap<u16, String> {
    let manifest: BTreeMap<String, ManifestEntry> =
        serde_json::from_str(MANIFEST_JSON).expect("manifest.json parses");
    manifest["deferred-squads-swap"]
        .source_map
        .iter()
        .filter_map(|entry| Some((entry.pc, entry.label.clone()?)))
        .collect()
}

#[track_caller]
fn assert_deferred_swap_failure(
    failure: &Failure,
    labels: &BTreeMap<u16, String>,
    expected_kind: &str,
    expected_label: &str,
) {
    assert!(
        labels.values().any(|label| label == expected_label),
        "deferred-squads-swap has no step labelled {expected_label:?}"
    );
    let Some((name, pc)) = ballista_error(failure) else {
        panic!("expected Ballista's {expected_kind} in {expected_label:?}, got {failure:?}");
    };
    let actual_label = labels.get(&pc).map(String::as_str);
    assert!(
        name == expected_kind && actual_label == Some(expected_label),
        "expected {expected_kind} in {expected_label:?}, got {name} at pc {pc} ({actual_label:?})\n{failure:?}"
    );
}

#[track_caller]
fn assert_ballista_code(failure: &Failure, expected_code: u32, expected_name: &str) {
    assert_eq!(failure.program, ballista_sdk::ID, "{failure:?}");
    assert_eq!(failure.code, Some(expected_code), "{failure:?}");
    assert_eq!(
        ballista_error(failure),
        Some((expected_name, 0)),
        "{failure:?}"
    );
}

/// System `Transfer` instruction data (`tag = 2u32`, `lamports: u64`).
fn system_transfer_data(lamports: u64) -> Vec<u8> {
    let mut data = Vec::with_capacity(12);
    data.extend_from_slice(&2u32.to_le_bytes());
    data.extend_from_slice(&lamports.to_le_bytes());
    data
}

/// SPL Token `Transfer` instruction data (`tag = 3u8`, `amount: u64`).
fn spl_token_transfer_data(amount: u64) -> Vec<u8> {
    let mut data = Vec::with_capacity(9);
    data.push(3u8);
    data.extend_from_slice(&amount.to_le_bytes());
    data
}

/// Associated Token Program `CreateIdempotent` (`data = [1]`). Works for both on-curve wallets and
/// off-curve `PolicyVault` PDAs without writing account state directly.
fn create_ata_idempotent(payer: Address, owner: Address, mint: Address) -> (Address, Instruction) {
    let ata = associated_token_address(&owner, &mint);
    let ix = Instruction {
        program_id: ASSOCIATED_TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(payer, true),
            AccountMeta::new(ata, false),
            AccountMeta::new_readonly(owner, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
        ],
        data: vec![1u8],
    };
    (ata, ix)
}

/// Funds a `PolicyVault` PDA (or any address) with native SOL via a real `System::Transfer`.
fn transfer_sol(svm: &mut LiteSVM, payer: &Keypair, to: Address, lamports: u64) {
    let ix = Instruction {
        program_id: SYSTEM_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(payer.pubkey(), true),
            AccountMeta::new(to, false),
        ],
        data: system_transfer_data(lamports),
    };
    tx::send(svm, payer, &[], &[ix], &[])
        .unwrap_or_else(|failure| panic!("funding {to} with {lamports} lamports failed: {failure:?}"));
}

/// Creates `owner`'s WSOL ATA (works for off-curve `vault_pda`) and wraps `amount` lamports from
/// `payer` via real mainnet ATA + System + Token `SyncNative` instructions.
fn fund_wsol_ata(svm: &mut LiteSVM, payer: &Keypair, owner: Address, amount: u64) -> Address {
    let (ata, create_ata) = create_ata_idempotent(payer.pubkey(), owner, WSOL_MINT);
    let wrap = Instruction {
        program_id: SYSTEM_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(payer.pubkey(), true),
            AccountMeta::new(ata, false),
        ],
        data: system_transfer_data(amount),
    };
    let sync = Instruction {
        program_id: TOKEN_PROGRAM_ID,
        accounts: vec![AccountMeta::new(ata, false)],
        data: vec![17u8], // TokenInstruction::SyncNative
    };
    tx::send(svm, payer, &[], &[create_ata, wrap, sync], &[])
        .unwrap_or_else(|failure| panic!("funding WSOL ATA for {owner} failed: {failure:?}"));
    assert_eq!(token_balance(svm, &ata), amount);
    ata
}

/// Creates `owner`'s SPL token ATA (works for off-curve `vault_pda`) and optionally transfers
/// `amount` tokens into it from a funded wallet via real mainnet ATA + Token `Transfer`.
fn fund_spl_ata(
    svm: &mut LiteSVM,
    payer: &Keypair,
    owner: Address,
    mint: Address,
    amount: u64,
) -> Address {
    let (ata, create_ata) = create_ata_idempotent(payer.pubkey(), owner, mint);
    let mut instructions = vec![create_ata];
    if amount > 0 {
        let funding_wallet = keypair(b"ballista-phase2-spl-funder-00001");
        let funding_ata = token_account(svm, &funding_wallet.pubkey(), &mint, amount);
        instructions.push(Instruction {
            program_id: TOKEN_PROGRAM_ID,
            accounts: vec![
                AccountMeta::new(funding_ata, false),
                AccountMeta::new(ata, false),
                AccountMeta::new_readonly(funding_wallet.pubkey(), true),
            ],
            data: spl_token_transfer_data(amount),
        });
        tx::send(svm, payer, &[&funding_wallet], &instructions, &[])
            .unwrap_or_else(|failure| panic!("funding SPL ATA for {owner} failed: {failure:?}"));
    } else {
        tx::send(svm, payer, &[], &instructions, &[])
            .unwrap_or_else(|failure| panic!("creating SPL ATA for {owner} failed: {failure:?}"));
    }
    assert_eq!(token_balance(svm, &ata), amount);
    ata
}

/// Encodes the 88-byte `bound_params` committed by `fixtures/deferred-squads-swap.hex`:
/// `(inAmount: u64, minBps: u64, maxOracleAgeSeconds: i64, pythFeedId: Pubkey, daoDestAta: Pubkey)`.
fn encode_deferred_swap_bound_params(
    in_amount: u64,
    min_bps: u64,
    max_oracle_age_seconds: i64,
    pyth_feed_id: Address,
    dao_dest_ata: Address,
) -> Vec<u8> {
    let encoded = BoundParamsBuilder::new()
        .u64(in_amount)
        .u64(min_bps)
        .i64(max_oracle_age_seconds)
        .pubkey(pyth_feed_id)
        .pubkey(dao_dest_ata)
        .finish();
    assert_eq!(encoded.len(), 88);
    encoded
}

/// Rewrites Jupiter's snapshotted `solToUsdc` `routeAccounts` (`accounts[ROUTE_HEAD..]`) from the
/// snapshot wallet onto the `PolicyVault` PDA (`vault_pda`), `source_ata`, and `dest_ata`.
///
/// Every group member is non-signer, and `vault_pda` appears read-only as Meteora DLMM's `user`
/// so `OP_GUARD_SIGNER_GROUP` (strict vault scan without `allowSignerWritable`) passes while still
/// blocking any unauthorized writable vault account.
fn vault_route_accounts(
    leg: &Leg,
    vault_pda: Address,
    source_ata: Address,
    dest_ata: Address,
) -> Vec<AccountMeta> {
    let snapshot_wallet = wallet::wallet().pubkey();
    let mut replaced_source = 0usize;
    let mut replaced_dest = 0usize;
    let mut replaced_user = 0usize;
    let metas: Vec<AccountMeta> = leg.instructions.swap.accounts[ROUTE_HEAD..]
        .iter()
        .map(|meta| {
            let pubkey = if meta.pubkey == leg.source_token_account {
                replaced_source += 1;
                source_ata
            } else if meta.pubkey == leg.destination_token_account {
                replaced_dest += 1;
                dest_ata
            } else if meta.pubkey == snapshot_wallet {
                replaced_user += 1;
                assert!(
                    !meta.is_writable,
                    "Meteora DLMM user slot in routeAccounts must stay read-only for vault guard"
                );
                vault_pda
            } else {
                meta.pubkey
            };
            AccountMeta {
                pubkey,
                is_signer: false,
                is_writable: meta.is_writable,
            }
        })
        .collect();
    assert_eq!(replaced_source, 1, "expected 1 source ATA slot in routeAccounts");
    assert_eq!(replaced_dest, 1, "expected 1 destination ATA slot in routeAccounts");
    assert_eq!(replaced_user, 1, "expected 1 user authority slot in routeAccounts");
    metas
}

/// Exact oracle floor formula matching `deferred-squads-swap`:
/// `floor(floor(sold * price / 10^|scale|) * min_bps / 10_000)`.
fn expected_oracle_floor(svm: &LiteSVM, leg: &Leg, price_update: &Address, min_bps: u64) -> u64 {
    let decimals = |mint: &Address| i32::from(svm.get_account(mint).unwrap().data[MINT_DECIMALS_OFFSET]);
    let market = pyth_price(svm, price_update);
    let scale = decimals(&leg.output_mint) + market.exponent - decimals(&leg.input_mint);
    let raw = u128::from(leg.in_amount) * u128::try_from(market.price).expect("positive price");
    let power = 10u128.pow(scale.unsigned_abs());
    let scaled = if scale >= 0 { raw * power } else { raw / power };
    u64::try_from(scaled * u128::from(min_bps) / 10_000).expect("floor fits u64")
}

/// Runs Jupiter's own transaction for `leg` on a fresh snapshot SVM (warped to the same slot and
/// timestamp as the Wednesday execution, since Meteora DLMM's dynamic volatility fee decays with
/// elapsed time) to establish the exact baseline fill amount on the mainnet pool.
fn jupiter_baseline_fill(snapshot: &Snapshot, leg: &Leg, warp_slots: u64, warp_secs: u64) -> u64 {
    let mut svm = snapshot.svm();
    if warp_slots > 0 || warp_secs > 0 {
        warp(&mut svm, warp_slots, warp_secs);
    }
    let trader = wallet::wallet();
    fund(&mut svm, &trader.pubkey(), 10 * SOL);
    tx::send(
        &mut svm,
        &trader,
        &[],
        &leg.instructions.all(),
        &leg.lookup_tables,
    )
    .unwrap_or_else(|failure| panic!("Jupiter baseline swap failed: {failure:?}"));
    token_balance(&svm, &leg.destination_token_account)
}

/// Complete Deferred Squads Swap test harness on the real mainnet snapshot.
struct DeferredSwapHarness {
    svm: LiteSVM,
    /// Squads vault authority (`owner` of the PolicyVault and Grant; separate from `relayer`).
    squads_vault: Keypair,
    /// Separate fee & rent payer for Monday `CreateGrant` (`payer != owner`).
    relayer: Keypair,
    /// Permissionless Wednesday keeper (neither `owner` nor `relayer`).
    keeper: Keypair,
    /// Unrelated attacker for negative tests.
    attacker: Keypair,
    template: Address,
    vault_pda: Address,
    vault_wsol_ata: Address,
    dao_dest_ata: Address,
    jupiter: Address,
    sol_usd: Address,
    usdc_mint: Address,
    leg: Leg,
    bound_params: Vec<u8>,
    labels: BTreeMap<u16, String>,
}

impl DeferredSwapHarness {
    fn new(snapshot: &Snapshot) -> Self {
        let mut svm = snapshot.svm();
        let creator = keypair(b"ballista-phase2-tpl-creator-0001");
        let squads_vault = keypair(b"ballista-phase2-squads-vault-001");
        let relayer = keypair(b"ballista-phase2-relayer-payer-01");
        let keeper = keypair(b"ballista-phase2-keeper-caller-01");
        let attacker = keypair(b"ballista-phase2-attacker-key-001");

        for key in [
            creator.pubkey(),
            squads_vault.pubkey(),
            relayer.pubkey(),
            keeper.pubkey(),
            attacker.pubkey(),
        ] {
            fund(&mut svm, &key, 10 * SOL);
        }

        // Upload `fixtures/deferred-squads-swap.hex` as an IMMUTABLE template.
        let payload = decode_hex(DEFERRED_SQUADS_SWAP_HEX);
        assert_eq!(payload.len(), 840);
        let template = upload_immutable(&mut svm, &creator, TEMPLATE_ID, &payload);

        // Verify on-chain v3 template header and `CAP_VAULT_ELIGIBLE` manifest bits.
        let stored = svm
            .get_account(&template)
            .expect("immutable template exists on-chain");
        assert_eq!(stored.owner, ballista_sdk::ID);
        let parsed = TemplateAccount::parse(&stored.data).expect("template parses");
        assert_eq!(parsed.header().version(), TEMPLATE_ACCOUNT_VERSION);
        assert!(parsed.header().is_immutable());
        assert_eq!(parsed.header().payload_hash(), &template_hash(&payload));
        let cap_flags = parsed.header().manifest().cap_flags();
        assert!(
            is_vault_eligible(cap_flags),
            "template must pass Strict Vault Gate (caps=0x{cap_flags:08x})"
        );
        let required_caps = CAP_VAULT_ELIGIBLE
            | CAP_IMMUTABLE
            | CAP_USES_VAULT_SIGNING
            | CAP_USES_GRANT_STATE
            | CAP_HAS_GROUPS
            | CAP_NO_UNSCANNED_GROUPS
            | CAP_USES_CLOCK;
        assert_eq!(
            cap_flags & required_caps,
            required_caps,
            "missing expected capability bits (caps=0x{cap_flags:08x})"
        );

        let leg = snapshot.route(ROUTE).legs[0].clone();
        let usdc_mint = snapshot.named("usdcMint");
        assert_eq!(leg.input_mint, WSOL_MINT);
        assert_eq!(leg.output_mint, usdc_mint);

        let (vault_pda, _) = find_policy_vault_pda(&squads_vault.pubkey(), &template, VAULT_SALT);
        assert!(
            !vault_pda.is_on_curve(),
            "PolicyVault PDA must be off-curve"
        );
        assert!(
            svm.get_account(&vault_pda).is_none(),
            "PolicyVault PDA needs 0 rent lockup and 0 bytes of data"
        );

        // Fund vault's WSOL ATA with `leg.in_amount` (1 SOL) and create empty DAO USDC ATA.
        let vault_wsol_ata = fund_wsol_ata(&mut svm, &relayer, vault_pda, leg.in_amount);
        let dao_dest_ata = fund_spl_ata(&mut svm, &relayer, squads_vault.pubkey(), usdc_mint, 0);

        let bound_params = encode_deferred_swap_bound_params(
            leg.in_amount,
            MIN_BPS,
            MAX_ORACLE_AGE_SECONDS,
            SOL_USD_FEED_ID,
            dao_dest_ata,
        );

        Self {
            svm,
            squads_vault,
            relayer,
            keeper,
            attacker,
            template,
            vault_pda,
            vault_wsol_ata,
            dao_dest_ata,
            jupiter: snapshot.named("jupiter"),
            sol_usd: snapshot.named("pythSolUsd"),
            usdc_mint,
            leg,
            bound_params,
            labels: deferred_swap_labels(),
        }
    }

    /// Creates a public, auto-closing single-use grant (`owner != payer`) and verifies the stored
    /// `GrantAccountHeader` and that `owner` paid 0 lamports.
    fn create_deferred_grant(
        &mut self,
        grant_id: u16,
        ready_slot: u64,
        expiry_ts: i64,
    ) -> (Address, u64) {
        let (grant_pda, grant_bump) = find_grant_pda(&self.vault_pda, grant_id);
        let (_, vault_bump) =
            find_policy_vault_pda(&self.squads_vault.pubkey(), &self.template, VAULT_SALT);

        let owner_before = self.svm.get_balance(&self.squads_vault.pubkey()).unwrap();
        let relayer_before = self.svm.get_balance(&self.relayer.pubkey()).unwrap();

        let create_ix = create_grant(
            &CreateGrantParams::public(self.squads_vault.pubkey(), self.template)
                .payer(self.relayer.pubkey())
                .salt(VAULT_SALT)
                .grant_id(grant_id)
                .auto_close_on_exhaust()
                .max_runs(1)
                .ready_slot(ready_slot)
                .expiry_ts(expiry_ts)
                .bound_params(&self.bound_params),
        )
        .expect("valid CreateGrant params");

        // Squads-style: `owner` signs read-only, `relayer` signs writable and pays rent + fee.
        let outcome = tx::send(
            &mut self.svm,
            &self.relayer,
            &[&self.squads_vault],
            &[create_ix],
            &[],
        )
        .unwrap_or_else(|failure| panic!("CreateGrant failed: {failure:?}"));

        let grant_account = self
            .svm
            .get_account(&grant_pda)
            .expect("grant PDA created on-chain");
        assert_eq!(grant_account.owner, ballista_sdk::ID);
        assert_eq!(grant_account.data.len(), GRANT_ACCOUNT_HEADER_LEN);
        let grant_rent = grant_account.lamports;
        assert!(grant_rent > 0);

        // `owner` paid 0 lamports; `relayer` paid exact grant rent + tx fee.
        assert_eq!(
            self.svm.get_balance(&self.squads_vault.pubkey()),
            Some(owner_before)
        );
        assert_eq!(
            self.svm.get_balance(&self.relayer.pubkey()),
            Some(relayer_before - grant_rent - outcome.fee)
        );

        let decoded = decode_grant_account(&grant_account.data).expect("grant account parses");
        let header = decoded.header();
        assert_eq!(header.bump(), grant_bump);
        assert_eq!(header.vault_bump(), vault_bump);
        assert_eq!(
            header.flags(),
            GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST
        );
        assert_eq!(header.state_len(), 0);
        assert_eq!(header.salt(), VAULT_SALT);
        assert_eq!(header.grant_id(), grant_id);
        assert_eq!(header.owner(), self.squads_vault.pubkey().as_array());
        assert_eq!(header.policy_template(), self.template.as_array());
        assert_eq!(header.delegate(), &[0u8; 32]);
        assert_eq!(
            header.bound_params_hash(),
            &hash_bound_params(&self.bound_params)
        );
        assert_eq!(header.max_runs(), 1);
        assert_eq!(header.runs_used(), 0);
        assert_eq!(header.ready_slot(), ready_slot);
        assert_eq!(header.expiry_ts(), expiry_ts);
        assert!(decoded.state().is_empty());

        (grant_pda, grant_rent)
    }

    /// Builds a `RunAsGrant` instruction for `deferred-squads-swap.hex`.
    fn build_run_as_grant(
        &self,
        grant_pda: Address,
        caller: Address,
        rent_recipient: Address,
        dest_ata: Address,
        bound_params: &[u8],
        route_accounts: Vec<AccountMeta>,
        trailer: Option<&PostConditionBuilder>,
    ) -> Instruction {
        let group_len = u8::try_from(route_accounts.len()).expect("group length fits u8");
        let mut runtime_accounts = vec![
            AccountMeta::new_readonly(self.jupiter, false),
            AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
            AccountMeta::new_readonly(self.sol_usd, false),
            AccountMeta::new_readonly(self.vault_pda, false),
            AccountMeta::new(self.vault_wsol_ata, false),
            AccountMeta::new(dest_ata, false),
            AccountMeta::new_readonly(self.leg.input_mint, false),
            AccountMeta::new_readonly(self.leg.output_mint, false),
        ];
        runtime_accounts.extend(route_accounts);

        let input_bytes = RunInputs::new()
            .groups(&[group_len])
            .bytes(&self.leg.route.args)
            .finish();

        let mut params = RunAsGrantParams::new(self.template, grant_pda, self.vault_pda, caller)
            .public_delegate(true)
            .rent_recipient(rent_recipient)
            .runtime_accounts(runtime_accounts.clone())
            .bound_params(bound_params)
            .input_bytes(input_bytes);

        if let Some(builder) = trailer {
            let trailer_bytes = builder
                .encode(Some(runtime_accounts.len()))
                .expect("valid post-condition trailer");
            params = params.trailer_bytes(trailer_bytes);
        }

        run_as_grant(&params).expect("valid RunAsGrant instruction")
    }

    fn send_as_keeper(&mut self, run_ix: Instruction) -> Result<Outcome, Failure> {
        let mut instructions = self.leg.instructions.compute_budget.clone();
        instructions.push(run_ix);
        tx::send(
            &mut self.svm,
            &self.keeper,
            &[],
            &instructions,
            &self.leg.lookup_tables,
        )
    }

    /// Advances the SVM clock to Wednesday (`>= ready_slot`) and refreshes Pyth `publish_time` to
    /// simulate a fresh Wednesday Pyth update (write rules 2 & 3).
    fn warp_to_wednesday_and_refresh_pyth(&mut self) {
        warp(
            &mut self.svm,
            MONDAY_TO_WEDNESDAY_SLOTS,
            MONDAY_TO_WEDNESDAY_SECONDS,
        );
        let wednesday_ts = self.svm.get_sysvar::<Clock>().unix_timestamp;
        let market = pyth_price(&self.svm, &self.sol_usd);
        set_pyth_price(
            &mut self.svm,
            &self.sol_usd,
            PythPrice {
                publish_time: wednesday_ts - 2,
                ..market
            },
        );
    }
}

/// Strict Vault Gate enforcement on-chain: uploading `deferred-squads-swap.hex` without
/// `TEMPLATE_FLAG_IMMUTABLE` fails verification with `VaultPolicyNotEligible` (`6138`, missing
/// `CAP_IMMUTABLE`), and invoking an immutable vault template via non-grant `Run` fails with
/// `GrantRequired` (`6045`).
#[test]
fn strict_vault_gate_requires_immutable_upload_and_run_as_grant() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let mut svm = snapshot.svm();
    let creator = keypair(b"ballista-phase2-mutable-try-0001");
    fund(&mut svm, &creator.pubkey(), 10 * SOL);

    let payload = decode_hex(DEFERRED_SQUADS_SWAP_HEX);

    // 1. Mutable CreateTemplate MUST be rejected by Strict Vault Gate (6138, missing CAP_IMMUTABLE).
    let mutable_ix = create_template_instruction(creator.pubkey(), 99, false, &payload);
    let failure = tx::send(&mut svm, &creator, &[], &[mutable_ix], &[]).unwrap_err();
    assert_eq!(failure.program, ballista_sdk::ID, "{failure:?}");
    let decoded = decode_ballista_error(failure.code.expect("custom verifier code"))
        .expect("decodes verifier error");
    assert_eq!(decoded.kind, 6138, "{failure:?}");
    assert_eq!(decoded.name, "VaultPolicyNotEligible", "{failure:?}");
    assert_eq!(
        u32::from(decoded.context),
        CAP_IMMUTABLE,
        "only CAP_IMMUTABLE should be missing: {decoded:?}"
    );

    // 2. Immutable upload succeeds, and calling plain `Run` (IX_RUN = 6) fails `GrantRequired` (6045).
    let template = upload_immutable(&mut svm, &creator, TEMPLATE_ID, &payload);
    let leg = snapshot.route(ROUTE).legs[0].clone();
    let (vault_pda, _) = find_policy_vault_pda(&creator.pubkey(), &template, 0);
    let wsol_ata = fund_wsol_ata(&mut svm, &creator, vault_pda, leg.in_amount);
    let usdc_ata = fund_spl_ata(&mut svm, &creator, creator.pubkey(), leg.output_mint, 0);
    let route_accounts = vault_route_accounts(&leg, vault_pda, wsol_ata, usdc_ata);
    let mut accounts = vec![
        AccountMeta::new_readonly(snapshot.named("jupiter"), false),
        AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
        AccountMeta::new_readonly(snapshot.named("pythSolUsd"), false),
        AccountMeta::new_readonly(vault_pda, false),
        AccountMeta::new(wsol_ata, false),
        AccountMeta::new(usdc_ata, false),
        AccountMeta::new_readonly(leg.input_mint, false),
        AccountMeta::new_readonly(leg.output_mint, false),
    ];
    accounts.extend(route_accounts);
    let inputs = RunInputs::new()
        .groups(&[u8::try_from(leg.instructions.swap.accounts.len() - ROUTE_HEAD).unwrap()])
        .bytes(&leg.route.args)
        .finish();
    let run_ix = run_instruction(template, accounts, &inputs);
    let mut ixs = leg.instructions.compute_budget.clone();
    ixs.push(run_ix);
    let failure = tx::send(&mut svm, &creator, &[], &ixs, &leg.lookup_tables).unwrap_err();
    assert_ballista_code(&failure, 6045, "GrantRequired");
}

/// Full end-to-end "Sign Monday, Swap Wednesday" Deferred Squads Swap against live mainnet
/// Jupiter v6 + Meteora DLMM + Pyth `PriceUpdateV2` + SPL Token:
/// - Monday `CreateGrant` (`owner != payer`)
/// - Before `ready_slot` -> `GrantNotReady` (`6039`)
/// - Wednesday tampered `bound_params` -> `BoundParamsHashMismatch` (`6043`)
/// - Wednesday swapped destination ATA -> `RequirementFailed` at `daoDestMatchesBound`
/// - Wednesday attacker rent recipient -> `InvalidRentRecipient` (`6042`)
/// - Wednesday smuggled vault token account in `routeAccounts` -> `SignerGroupViolation` at
///   `guardRouteAccounts`
/// - Wednesday violated Lighthouse post-condition trailer -> `PostConditionFailed` (rolls back)
/// - Wednesday valid permissionless keeper `RunAsGrant` with Lighthouse post-condition trailer ->
///   executes live Jupiter v6 / Meteora DLMM swap, verifies exact token deltas matching Jupiter's
///   own fill, auto-closes `grant_pda`, refunds 100% rent to Squads `owner`, and rejects replay
///   with `InvalidGrantAccount` (`6034`).
#[test]
fn deferred_squads_swap_monday_to_wednesday_live_mainnet() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let mut h = DeferredSwapHarness::new(&snapshot);
    let baseline_usdc = jupiter_baseline_fill(
        &snapshot,
        &h.leg,
        MONDAY_TO_WEDNESDAY_SLOTS,
        MONDAY_TO_WEDNESDAY_SECONDS,
    );

    let monday_clock = h.svm.get_sysvar::<Clock>();
    let ready_slot = monday_clock.slot + MONDAY_TO_WEDNESDAY_SLOTS;
    let expiry_ts = monday_clock.unix_timestamp + GRANT_EXPIRY_WINDOW_SECONDS;

    // Monday: Squads vault approves CreateGrant; separate relayer pays rent & fees.
    let (grant_pda, grant_rent) = h.create_deferred_grant(GRANT_ID, ready_slot, expiry_ts);
    let route_accounts =
        vault_route_accounts(&h.leg, h.vault_pda, h.vault_wsol_ata, h.dao_dest_ata);

    // 1. Before `ready_slot` -> GrantNotReady (6039).
    let early_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts.clone(),
        None,
    );
    let failure = h.send_as_keeper(early_ix).unwrap_err();
    assert_ballista_code(&failure, 6039, "GrantNotReady");
    assert!(!jupiter_ran(&h.jupiter, &failure), "{failure:?}");

    // Advance clock to Wednesday (>= ready_slot) without refreshing Pyth first -> oracleIsFresh.
    warp(
        &mut h.svm,
        MONDAY_TO_WEDNESDAY_SLOTS,
        MONDAY_TO_WEDNESDAY_SECONDS,
    );
    assert!(h.svm.get_sysvar::<Clock>().slot >= ready_slot);
    let stale_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts.clone(),
        None,
    );
    let failure = h.send_as_keeper(stale_ix).unwrap_err();
    assert_deferred_swap_failure(&failure, &h.labels, "RequirementFailed", "oracleIsFresh");
    assert!(!jupiter_ran(&h.jupiter, &failure), "{failure:?}");

    // Refresh Pyth price for Wednesday (write rule 2).
    let wednesday_ts = h.svm.get_sysvar::<Clock>().unix_timestamp;
    let market = pyth_price(&h.svm, &h.sol_usd);
    set_pyth_price(
        &mut h.svm,
        &h.sol_usd,
        PythPrice {
            publish_time: wednesday_ts - 2,
            ..market
        },
    );

    // 2. Tampered `bound_params` (lowering `minBps` or swapping `daoDestAta`) -> 6043.
    let mut tampered = h.bound_params.clone();
    tampered[8..16].copy_from_slice(&1u64.to_le_bytes());
    let tampered_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &tampered,
        route_accounts.clone(),
        None,
    );
    let failure = h.send_as_keeper(tampered_ix).unwrap_err();
    assert_ballista_code(&failure, 6043, "BoundParamsHashMismatch");
    assert!(!jupiter_ran(&h.jupiter, &failure), "{failure:?}");

    // 3. Wrong destination ATA with authentic `bound_params` -> `daoDestMatchesBound`.
    let attacker_usdc_ata =
        fund_spl_ata(&mut h.svm, &h.relayer, h.attacker.pubkey(), h.usdc_mint, 0);
    let attacker_route =
        vault_route_accounts(&h.leg, h.vault_pda, h.vault_wsol_ata, attacker_usdc_ata);
    let wrong_dest_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        attacker_usdc_ata,
        &h.bound_params,
        attacker_route,
        None,
    );
    let failure = h.send_as_keeper(wrong_dest_ix).unwrap_err();
    assert_deferred_swap_failure(
        &failure,
        &h.labels,
        "RequirementFailed",
        "daoDestMatchesBound",
    );
    assert!(!jupiter_ran(&h.jupiter, &failure), "{failure:?}");
    assert_eq!(token_balance(&h.svm, &attacker_usdc_ata), 0);

    // 4. Attacker substitutes themselves as `rent_recipient` on AUTO_CLOSE grant -> 6042.
    let steal_rent_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.attacker.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts.clone(),
        None,
    );
    let failure = h.send_as_keeper(steal_rent_ix).unwrap_err();
    assert_ballista_code(&failure, 6042, "InvalidRentRecipient");
    assert!(!jupiter_ran(&h.jupiter, &failure), "{failure:?}");

    // 5. Extra writable vault-owned token account smuggled into `routeAccounts` ->
    //    `SignerGroupViolation` at `guardRouteAccounts` before Jupiter runs.
    let vault_extra_usdc = fund_spl_ata(&mut h.svm, &h.relayer, h.vault_pda, h.usdc_mint, 500_000);
    let mut smuggled_route = route_accounts.clone();
    smuggled_route.push(AccountMeta::new(vault_extra_usdc, false));
    let smuggled_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        smuggled_route,
        None,
    );
    let failure = h.send_as_keeper(smuggled_ix).unwrap_err();
    assert_deferred_swap_failure(
        &failure,
        &h.labels,
        "SignerGroupViolation",
        "guardRouteAccounts",
    );
    assert!(!jupiter_ran(&h.jupiter, &failure), "{failure:?}");
    assert_eq!(token_balance(&h.svm, &vault_extra_usdc), 500_000);

    // 6. Violated Lighthouse v2 post-condition trailer rolls back the live swap cleanly.
    //    Runtime indices: 4 = sourceAta (vault WSOL), 5 = daoDestAta (DAO USDC).
    let impossible_trailer = PostConditionBuilder::new()
        .token_min_delta(5u8, i64::try_from(baseline_usdc + 1).unwrap());
    let bad_trailer_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts.clone(),
        Some(&impossible_trailer),
    );
    let failure = h.send_as_keeper(bad_trailer_ix).unwrap_err();
    assert_eq!(
        ballista_error(&failure),
        Some(("PostConditionFailed", 0)),
        "{failure:?}"
    );
    assert_eq!(token_balance(&h.svm, &h.vault_wsol_ata), h.leg.in_amount);
    assert_eq!(token_balance(&h.svm, &h.dao_dest_ata), 0);
    assert_eq!(
        decode_grant_account(&h.svm.get_account(&grant_pda).unwrap().data)
            .unwrap()
            .header()
            .runs_used(),
        0
    );

    // 7. Valid permissionless keeper `RunAsGrant` with Lighthouse v2 post-condition trailer!
    //    Notice `squads_vault` does NOT sign on Wednesday; only `keeper` signs and pays tx fees.
    let oracle_floor = expected_oracle_floor(&h.svm, &h.leg, &h.sol_usd, MIN_BPS);
    let trailer = PostConditionBuilder::new()
        .token_max_debit(4u8, h.leg.in_amount)
        .token_min_delta(5u8, i64::try_from(oracle_floor).unwrap())
        .token_authority_unchanged(4u8)
        .token_authority_unchanged(5u8);

    let owner_sol_before = h.svm.get_balance(&h.squads_vault.pubkey()).unwrap();
    let keeper_sol_before = h.svm.get_balance(&h.keeper.pubkey()).unwrap();

    let execute_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts.clone(),
        Some(&trailer),
    );
    let outcome = h
        .send_as_keeper(execute_ix)
        .unwrap_or_else(|failure| panic!("Wednesday RunAsGrant failed: {failure:?}"));
    assert!(!outcome.logs_truncated(), "{outcome:?}");

    // Confirm real mainnet Jupiter v6 + Meteora DLMM executed inside Ballista's vault-signed CPI.
    let jupiter_ok = format!("Program {} success", h.jupiter);
    let dlmm_ok = format!("Program {} success", snapshot.named("meteoraDlmm"));
    assert!(outcome.logs.contains(&jupiter_ok), "{outcome:?}");
    assert!(outcome.logs.contains(&dlmm_ok), "{outcome:?}");

    // Exact token deltas: vault WSOL emptied by `in_amount`, DAO USDC matches Jupiter baseline.
    assert_eq!(token_balance(&h.svm, &h.vault_wsol_ata), 0);
    let received_usdc = token_balance(&h.svm, &h.dao_dest_ata);
    assert_eq!(received_usdc, baseline_usdc);
    assert!(
        received_usdc >= oracle_floor && received_usdc >= h.leg.other_amount_threshold,
        "received {received_usdc} < oracle floor {oracle_floor} or threshold {}",
        h.leg.other_amount_threshold
    );

    // `grant_pda` is auto-closed (0 lamports, empty/removed) and 100% rent refunded to `owner`.
    assert!(
        h.svm
            .get_account(&grant_pda)
            .is_none_or(|acct| acct.lamports == 0 && acct.data.is_empty()),
        "grant PDA must be auto-closed after exhausting max_runs = 1"
    );
    assert_eq!(
        h.svm.get_balance(&h.squads_vault.pubkey()),
        Some(owner_sol_before + grant_rent)
    );
    assert_eq!(
        h.svm.get_balance(&h.keeper.pubkey()),
        Some(keeper_sol_before - outcome.fee)
    );

    println!(
        "deferred-squads-swap RunAsGrant: sold {} WSOL for {} USDC (floor {}), auto-closed grant \
         refunding {} lamports to owner; {} CU total ({} in Ballista, {} in Jupiter), {} bytes",
        h.leg.in_amount,
        received_usdc,
        oracle_floor,
        grant_rent,
        outcome.compute_units,
        outcome.compute_units_of(&ballista_sdk::ID).unwrap(),
        outcome.compute_units_of(&h.jupiter).unwrap(),
        outcome.size,
    );

    // 8. Replaying `RunAsGrant` after auto-close MUST fail with `InvalidGrantAccount` (`6034`).
    //    Re-fund vault WSOL so the only reason it fails is the closed grant PDA.
    fund_wsol_ata(&mut h.svm, &h.relayer, h.vault_pda, h.leg.in_amount);
    let replay_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts,
        None,
    );
    let failure = h.send_as_keeper(replay_ix).unwrap_err();
    assert_ballista_code(&failure, 6034, "InvalidGrantAccount");
    assert!(!jupiter_ran(&h.jupiter, &failure), "{failure:?}");
}

/// If the Wednesday Pyth SOL/USD oracle is 5% above the live Meteora DLMM fill, Jupiter's swap
/// executes inside the vault-signed CPI and then `deferred-squads-swap` reverts the entire
/// transaction at `fillBeatOracleFloor` — leaving the grant open (`runs_used == 0`) and vault
/// balances completely untouched.
#[test]
fn deferred_squads_swap_reverts_when_fill_falls_below_bound_min_bps_oracle_floor() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let mut h = DeferredSwapHarness::new(&snapshot);

    let monday_clock = h.svm.get_sysvar::<Clock>();
    let ready_slot = monday_clock.slot + MONDAY_TO_WEDNESDAY_SLOTS;
    let expiry_ts = monday_clock.unix_timestamp + GRANT_EXPIRY_WINDOW_SECONDS;
    let (grant_pda, _) = h.create_deferred_grant(4, ready_slot, expiry_ts);

    h.warp_to_wednesday_and_refresh_pyth();
    let market = pyth_price(&h.svm, &h.sol_usd);
    set_pyth_price(
        &mut h.svm,
        &h.sol_usd,
        PythPrice {
            price: market.price * 105 / 100,
            ..market
        },
    );

    let route_accounts =
        vault_route_accounts(&h.leg, h.vault_pda, h.vault_wsol_ata, h.dao_dest_ata);
    let run_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts,
        None,
    );
    let failure = h.send_as_keeper(run_ix).unwrap_err();
    assert_deferred_swap_failure(&failure, &h.labels, "RequirementFailed", "fillBeatOracleFloor");
    let jupiter_ok = format!("Program {} success", h.jupiter);
    assert!(
        failure.logs.contains(&jupiter_ok),
        "Jupiter should have run before post-swap oracle floor check: {failure:?}"
    );
    assert_eq!(token_balance(&h.svm, &h.vault_wsol_ata), h.leg.in_amount);
    assert_eq!(token_balance(&h.svm, &h.dao_dest_ata), 0);
    assert_eq!(
        decode_grant_account(&h.svm.get_account(&grant_pda).unwrap().data)
            .unwrap()
            .header()
            .runs_used(),
        0
    );
}

/// `RevokeGrant` blocks subsequent `RunAsGrant` with `GrantRevoked` (`6037`), rejects non-owner
/// revocation with `InvalidGrantOwner` (`6035`), and allows owner `CloseGrant` to recover 100%
/// of the grant rent.
#[test]
fn revoke_grant_blocks_run_as_grant_and_owner_reclaims_rent() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let mut h = DeferredSwapHarness::new(&snapshot);

    let clock = h.svm.get_sysvar::<Clock>();
    let ready_slot = clock.slot;
    let expiry_ts = clock.unix_timestamp + 3_600;
    let (grant_pda, grant_rent) = h.create_deferred_grant(2, ready_slot, expiry_ts);

    // Non-owner cannot revoke -> InvalidGrantOwner (6035).
    let attacker_revoke = revoke_grant(h.attacker.pubkey(), grant_pda);
    let failure = tx::send(&mut h.svm, &h.attacker, &[], &[attacker_revoke], &[]).unwrap_err();
    assert_ballista_code(&failure, 6035, "InvalidGrantOwner");

    // Owner revokes (`owner != payer`: relayer pays the tx fee while Squads owner signs).
    let owner_revoke = revoke_grant(h.squads_vault.pubkey(), grant_pda);
    tx::send(&mut h.svm, &h.relayer, &[&h.squads_vault], &[owner_revoke], &[])
        .unwrap_or_else(|failure| panic!("owner RevokeGrant failed: {failure:?}"));

    let grant_after = h.svm.get_account(&grant_pda).unwrap();
    let parsed = decode_grant_account(&grant_after.data).unwrap();
    assert_ne!(parsed.header().flags() & GRANT_FLAG_REVOKED, 0);

    // Keeper attempting RunAsGrant on revoked grant -> GrantRevoked (6037).
    let route_accounts =
        vault_route_accounts(&h.leg, h.vault_pda, h.vault_wsol_ata, h.dao_dest_ata);
    let run_ix = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts,
        None,
    );
    let failure = h.send_as_keeper(run_ix).unwrap_err();
    assert_ballista_code(&failure, 6037, "GrantRevoked");
    assert!(!jupiter_ran(&h.jupiter, &failure), "{failure:?}");

    // Owner closes revoked grant anytime and reclaims 100% rent to Squads vault.
    let owner_before = h.svm.get_balance(&h.squads_vault.pubkey()).unwrap();
    let close_ix = close_grant(
        h.squads_vault.pubkey(),
        grant_pda,
        h.squads_vault.pubkey(),
    );
    tx::send(&mut h.svm, &h.relayer, &[&h.squads_vault], &[close_ix], &[])
        .unwrap_or_else(|failure| panic!("owner CloseGrant failed: {failure:?}"));
    assert!(
        h.svm
            .get_account(&grant_pda)
            .is_none_or(|acct| acct.lamports == 0 && acct.data.is_empty()),
        "closed grant PDA must be empty"
    );
    assert_eq!(
        h.svm.get_balance(&h.squads_vault.pubkey()),
        Some(owner_before + grant_rent)
    );
}

/// Expired permissionless `CloseGrant`:
/// - Before/at `expiry_ts`, non-owner `CloseGrant` fails with `GrantNotExpired` (`6041`).
/// - After `expiry_ts`, `RunAsGrant` fails with `GrantExpired` (`6038`).
/// - After `expiry_ts`, attacker attempting to redirect rent to themselves or self-alias
///   `grant_pda` is rejected with `InvalidRentRecipient` (`6042`).
/// - After `expiry_ts`, any permissionless caller succeeds strictly when `rent_recipient == owner`,
///   closing `grant_pda` and refunding 100% rent to `owner`.
#[test]
fn expired_permissionless_close_grant_prevents_rent_theft_and_refunds_owner() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let mut h = DeferredSwapHarness::new(&snapshot);

    let clock = h.svm.get_sysvar::<Clock>();
    let expiry_ts = clock.unix_timestamp + 120;
    let (grant_pda, grant_rent) = h.create_deferred_grant(3, clock.slot, expiry_ts);

    // 1. At exact `now_ts == expiry_ts`, grant is NOT yet expired (`now <= expiry_ts`) -> 6041.
    warp(&mut h.svm, 300, 120);
    assert_eq!(h.svm.get_sysvar::<Clock>().unix_timestamp, expiry_ts);
    let too_early = close_grant(h.keeper.pubkey(), grant_pda, h.squads_vault.pubkey());
    let failure = tx::send(&mut h.svm, &h.keeper, &[], &[too_early], &[]).unwrap_err();
    assert_ballista_code(&failure, 6041, "GrantNotExpired");

    // 2. One second past expiry (`now_ts == expiry_ts + 1`):
    warp(&mut h.svm, 3, 1);
    assert_eq!(h.svm.get_sysvar::<Clock>().unix_timestamp, expiry_ts + 1);

    // Refresh Pyth so expiry check is the sole blocker on RunAsGrant -> GrantExpired (6038).
    let market = pyth_price(&h.svm, &h.sol_usd);
    set_pyth_price(
        &mut h.svm,
        &h.sol_usd,
        PythPrice {
            publish_time: expiry_ts,
            ..market
        },
    );
    let route_accounts =
        vault_route_accounts(&h.leg, h.vault_pda, h.vault_wsol_ata, h.dao_dest_ata);
    let expired_run = h.build_run_as_grant(
        grant_pda,
        h.keeper.pubkey(),
        h.squads_vault.pubkey(),
        h.dao_dest_ata,
        &h.bound_params,
        route_accounts,
        None,
    );
    let failure = h.send_as_keeper(expired_run).unwrap_err();
    assert_ballista_code(&failure, 6038, "GrantExpired");

    // 3. Attacker rent theft (`rent_recipient == attacker`) -> InvalidRentRecipient (6042).
    let theft_ix = close_grant(h.attacker.pubkey(), grant_pda, h.attacker.pubkey());
    let failure = tx::send(&mut h.svm, &h.attacker, &[], &[theft_ix], &[]).unwrap_err();
    assert_ballista_code(&failure, 6042, "InvalidRentRecipient");

    // 4. Self-alias lamport burn (`rent_recipient == grant_pda`) -> InvalidRentRecipient (6042).
    let self_alias_ix = close_grant(h.attacker.pubkey(), grant_pda, grant_pda);
    let failure = tx::send(&mut h.svm, &h.attacker, &[], &[self_alias_ix], &[]).unwrap_err();
    assert_ballista_code(&failure, 6042, "InvalidRentRecipient");

    // 5. Permissionless sweep with `rent_recipient == owner` succeeds and refunds 100% rent.
    let owner_before = h.svm.get_balance(&h.squads_vault.pubkey()).unwrap();
    let sweep_ix = close_grant(h.keeper.pubkey(), grant_pda, h.squads_vault.pubkey());
    tx::send(&mut h.svm, &h.keeper, &[], &[sweep_ix], &[])
        .unwrap_or_else(|failure| panic!("permissionless CloseGrant failed: {failure:?}"));

    assert!(
        h.svm
            .get_account(&grant_pda)
            .is_none_or(|acct| acct.lamports == 0 && acct.data.is_empty()),
        "expired grant PDA must be closed"
    );
    assert_eq!(
        h.svm.get_balance(&h.squads_vault.pubkey()),
        Some(owner_before + grant_rent)
    );
}

/// `VaultOwnerInvoke` unconditional escape hatch on the real mainnet snapshot:
/// - Rescues both SPL tokens (Token CPI signed by `vault_pda`) and native SOL
///   (`System::Transfer` signed by `vault_pda`) in BOTH passthrough mode (`flags = 0`) and
///   explicit `(writable_mask, signer_mask)` mode (`flags = 1`).
/// - Rejects non-owner attempts (`InvalidVaultAccount` `6046` and `MissingRequiredSignature`),
///   explicit-mask privilege escalation (`AccountNotWritable` `6033`, `MissingRequiredSignature`,
///   out-of-range mask bits `InvalidInstructionData` `6000`), and Ballista self-reentry
///   (`target_program == ballista_sdk::ID` -> `SelfReentryForbidden` `6047`).
/// - Works even when `policy_template` does not exist on-chain.
#[test]
fn vault_owner_invoke_rescues_spl_and_sol_in_passthrough_and_explicit_mask_modes() {
    let snapshot = Snapshot::load(SNAPSHOT_DIR);
    let mut svm = snapshot.svm();
    let usdc_mint = snapshot.named("usdcMint");

    let owner = keypair(b"ballista-phase2-escape-owner-001");
    let relayer = keypair(b"ballista-phase2-escape-payer-001");
    let attacker = keypair(b"ballista-phase2-escape-atk-00001");
    let rescue_wallet = keypair(b"ballista-phase2-rescue-dest-0001").pubkey();
    for key in [
        owner.pubkey(),
        relayer.pubkey(),
        attacker.pubkey(),
        rescue_wallet,
    ] {
        fund(&mut svm, &key, 10 * SOL);
    }

    // Upload `deferred-squads-swap` as the policy template and derive the vault PDA.
    let payload = decode_hex(DEFERRED_SQUADS_SWAP_HEX);
    let template = upload_immutable(&mut svm, &relayer, TEMPLATE_ID, &payload);
    let salt: u16 = 11;
    let (vault_pda, vault_bump) = find_policy_vault_pda(&owner.pubkey(), &template, salt);

    // Fund the vault PDA with 2 SOL native + 50 USDC in its SPL ATA.
    transfer_sol(&mut svm, &relayer, vault_pda, 2 * SOL);
    let vault_usdc_ata = fund_spl_ata(&mut svm, &relayer, vault_pda, usdc_mint, 50_000_000);
    let rescue_usdc_ata = fund_spl_ata(&mut svm, &relayer, rescue_wallet, usdc_mint, 0);
    assert_eq!(svm.get_balance(&vault_pda), Some(2 * SOL));

    // --- 1. Passthrough mode (`flags = 0`): SPL Token rescue (30 USDC) ---
    let spl_passthrough = vault_owner_invoke(&VaultOwnerInvokeParams::new(
        owner.pubkey(),
        template,
        salt,
        TOKEN_PROGRAM_ID,
        vec![
            AccountMeta::new(vault_usdc_ata, false),
            AccountMeta::new(rescue_usdc_ata, false),
            AccountMeta::new_readonly(vault_pda, false),
        ],
        spl_token_transfer_data(30_000_000),
    ))
    .unwrap();
    tx::send(&mut svm, &relayer, &[&owner], &[spl_passthrough], &[])
        .unwrap_or_else(|failure| panic!("passthrough SPL rescue failed: {failure:?}"));
    assert_eq!(token_balance(&svm, &vault_usdc_ata), 20_000_000);
    assert_eq!(token_balance(&svm, &rescue_usdc_ata), 30_000_000);

    // --- 2. Passthrough mode (`flags = 0`): Native SOL rescue (1 SOL) ---
    let rescue_sol_before = svm.get_balance(&rescue_wallet).unwrap();
    let sol_passthrough = vault_owner_invoke(&VaultOwnerInvokeParams::new(
        owner.pubkey(),
        template,
        salt,
        SYSTEM_PROGRAM_ID,
        vec![
            AccountMeta::new(vault_pda, false),
            AccountMeta::new(rescue_wallet, false),
        ],
        system_transfer_data(SOL),
    ))
    .unwrap();
    tx::send(&mut svm, &relayer, &[&owner], &[sol_passthrough], &[])
        .unwrap_or_else(|failure| panic!("passthrough SOL rescue failed: {failure:?}"));
    assert_eq!(svm.get_balance(&vault_pda), Some(SOL));
    assert_eq!(svm.get_balance(&rescue_wallet), Some(rescue_sol_before + SOL));

    // --- 3. Explicit masks mode (`flags = 1`): SPL Token rescue (remaining 20 USDC) ---
    //    cpi_accounts: [0: vault_usdc_ata(w), 1: rescue_usdc_ata(w), 2: vault_pda(ro)]
    //    writable_mask = 0b011, signer_mask = 0b100 (vault_pda signs via PDA)
    let spl_explicit = vault_owner_invoke(
        &VaultOwnerInvokeParams::new(
            owner.pubkey(),
            template,
            salt,
            TOKEN_PROGRAM_ID,
            vec![
                AccountMeta::new(vault_usdc_ata, false),
                AccountMeta::new(rescue_usdc_ata, false),
                AccountMeta::new_readonly(vault_pda, false),
            ],
            spl_token_transfer_data(20_000_000),
        )
        .explicit_masks(0b011, 0b100),
    )
    .unwrap();
    tx::send(&mut svm, &relayer, &[&owner], &[spl_explicit], &[])
        .unwrap_or_else(|failure| panic!("explicit-mask SPL rescue failed: {failure:?}"));
    assert_eq!(token_balance(&svm, &vault_usdc_ata), 0);
    assert_eq!(token_balance(&svm, &rescue_usdc_ata), 50_000_000);

    // --- 4. Explicit masks mode (`flags = 1`): Native SOL full drain (remaining 1 SOL) ---
    //    cpi_accounts: [0: vault_pda(w), 1: rescue_wallet(w)]
    //    writable_mask = 0b11, signer_mask = 0b01
    let sol_explicit = vault_owner_invoke(
        &VaultOwnerInvokeParams::new(
            owner.pubkey(),
            template,
            salt,
            SYSTEM_PROGRAM_ID,
            vec![
                AccountMeta::new(vault_pda, false),
                AccountMeta::new(rescue_wallet, false),
            ],
            system_transfer_data(SOL),
        )
        .explicit_masks(0b11, 0b01),
    )
    .unwrap();
    tx::send(&mut svm, &relayer, &[&owner], &[sol_explicit], &[])
        .unwrap_or_else(|failure| panic!("explicit-mask SOL rescue failed: {failure:?}"));
    assert!(
        svm.get_account(&vault_pda)
            .is_none_or(|acct| acct.lamports == 0),
        "vault PDA should be fully drained to 0 lamports"
    );
    assert_eq!(
        svm.get_balance(&rescue_wallet),
        Some(rescue_sol_before + 2 * SOL)
    );

    // Re-fund vault with 1 SOL for negative security checks.
    transfer_sol(&mut svm, &relayer, vault_pda, SOL);

    // --- 5. Non-owner rejection (attacker signs with victim's vault_pda) -> InvalidVaultAccount (6046) ---
    let non_owner_ix = vault_owner_invoke(
        &VaultOwnerInvokeParams::new(
            attacker.pubkey(),
            template,
            salt,
            SYSTEM_PROGRAM_ID,
            vec![
                AccountMeta::new(vault_pda, false),
                AccountMeta::new(attacker.pubkey(), false),
            ],
            system_transfer_data(SOL),
        )
        .vault(vault_pda, vault_bump),
    )
    .unwrap();
    let failure = tx::send(&mut svm, &attacker, &[], &[non_owner_ix], &[]).unwrap_err();
    assert_ballista_code(&failure, 6046, "InvalidVaultAccount");
    assert_eq!(svm.get_balance(&vault_pda), Some(SOL));

    // --- 6. Unsigned owner rejection (`owner.is_signer == false`) -> MissingRequiredSignature ---
    let mut unsigned_owner_ix = vault_owner_invoke(&VaultOwnerInvokeParams::new(
        owner.pubkey(),
        template,
        salt,
        SYSTEM_PROGRAM_ID,
        vec![
            AccountMeta::new(vault_pda, false),
            AccountMeta::new(attacker.pubkey(), false),
        ],
        system_transfer_data(SOL),
    ))
    .unwrap();
    unsigned_owner_ix.accounts[0].is_signer = false;
    let failure = tx::send(&mut svm, &attacker, &[], &[unsigned_owner_ix], &[]).unwrap_err();
    assert_eq!(failure.program, ballista_sdk::ID, "{failure:?}");
    assert_eq!(
        failure.err,
        TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature),
        "{failure:?}"
    );
    assert_eq!(svm.get_balance(&vault_pda), Some(SOL));

    // --- 7. Self-reentry (`target_program == ballista_sdk::ID`) -> SelfReentryForbidden (6047) ---
    let reentry_ix = vault_owner_invoke(&VaultOwnerInvokeParams::new(
        owner.pubkey(),
        template,
        salt,
        ballista_sdk::ID,
        vec![],
        vec![],
    ))
    .unwrap();
    let failure = tx::send(&mut svm, &relayer, &[&owner], &[reentry_ix], &[]).unwrap_err();
    assert_ballista_code(&failure, 6047, "SelfReentryForbidden");

    // --- 8. Explicit-mask privilege escalation rejections ---
    // (a) Writable bit on a read-only CPI account -> AccountNotWritable (6033).
    let escalate_w = vault_owner_invoke(
        &VaultOwnerInvokeParams::new(
            owner.pubkey(),
            template,
            salt,
            SYSTEM_PROGRAM_ID,
            vec![
                AccountMeta::new(vault_pda, false),
                AccountMeta::new_readonly(rescue_wallet, false),
            ],
            system_transfer_data(1_000),
        )
        .explicit_masks(0b11, 0b01),
    )
    .unwrap();
    let failure = tx::send(&mut svm, &relayer, &[&owner], &[escalate_w], &[]).unwrap_err();
    assert_ballista_code(&failure, 6033, "AccountNotWritable");

    // (b) Signer bit on a non-signer non-vault CPI account -> MissingRequiredSignature.
    let escalate_s = vault_owner_invoke(
        &VaultOwnerInvokeParams::new(
            owner.pubkey(),
            template,
            salt,
            SYSTEM_PROGRAM_ID,
            vec![
                AccountMeta::new(vault_pda, false),
                AccountMeta::new(rescue_wallet, false),
            ],
            system_transfer_data(1_000),
        )
        .explicit_masks(0b11, 0b11),
    )
    .unwrap();
    let failure = tx::send(&mut svm, &relayer, &[&owner], &[escalate_s], &[]).unwrap_err();
    assert_eq!(failure.program, ballista_sdk::ID, "{failure:?}");
    assert_eq!(
        failure.err,
        TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature),
        "{failure:?}"
    );

    // (c) Out-of-range mask bit (`>= cpi_accounts.len()`) -> InvalidInstructionData (6000).
    let bad_mask = vault_owner_invoke(
        &VaultOwnerInvokeParams::new(
            owner.pubkey(),
            template,
            salt,
            SYSTEM_PROGRAM_ID,
            vec![
                AccountMeta::new(vault_pda, false),
                AccountMeta::new(rescue_wallet, false),
            ],
            system_transfer_data(1_000),
        )
        .explicit_masks(0b100, 0b001),
    )
    .unwrap();
    let failure = tx::send(&mut svm, &relayer, &[&owner], &[bad_mask], &[]).unwrap_err();
    assert_ballista_code(&failure, 6000, "InvalidInstructionData");

    // --- 9. Escape hatch works even when `policy_template` does not exist on-chain ---
    let nonexistent_template = Address::new_from_array([0xde; 32]);
    assert!(svm.get_account(&nonexistent_template).is_none());
    let (orphan_vault, _) = find_policy_vault_pda(&owner.pubkey(), &nonexistent_template, 0);
    transfer_sol(&mut svm, &relayer, orphan_vault, SOL);
    let rescue_before_orphan = svm.get_balance(&rescue_wallet).unwrap();
    let orphan_rescue = vault_owner_invoke(&VaultOwnerInvokeParams::new(
        owner.pubkey(),
        nonexistent_template,
        0,
        SYSTEM_PROGRAM_ID,
        vec![
            AccountMeta::new(orphan_vault, false),
            AccountMeta::new(rescue_wallet, false),
        ],
        system_transfer_data(SOL),
    ))
    .unwrap();
    tx::send(&mut svm, &relayer, &[&owner], &[orphan_rescue], &[])
        .unwrap_or_else(|failure| panic!("orphan vault rescue failed: {failure:?}"));
    assert_eq!(
        svm.get_balance(&rescue_wallet),
        Some(rescue_before_orphan + SOL)
    );
}
