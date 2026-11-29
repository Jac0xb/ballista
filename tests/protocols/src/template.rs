//! Upload `BVM2` templates with Ballista's own instructions, close non-immutable ones, and build
//! `Run`, `RunChecked`, and `RunInline` instructions (with optional Lighthouse v2 post-condition
//! trailers) by the account and input names the TypeScript compiler recorded in
//! `fixtures/protocol-examples.json` and `fixtures/protocol-scenarios.json`.
//!
//! Binding by name is the point: hand-copied positions are how a runner once came to pass an
//! extra account.

use {
    crate::{decode_hex, tx},
    ballista_sdk::{
        ballista_common::template::{
            ProgramView, ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_SIGNER, ACCOUNT_WRITABLE, INPUT_BOOL,
            INPUT_BYTES, INPUT_I32, INPUT_I64, INPUT_PUBKEY, INPUT_U128, INPUT_U16, INPUT_U32,
            INPUT_U64, INPUT_U8, MAX_INLINE_PAYLOAD_LEN, MAX_INPUT_BYTES, MAX_RUNTIME_ACCOUNTS,
            NO_INDEX,
        },
        begin_template_instruction, close_template_instruction, create_template_instruction,
        finalize_template_instruction, find_template_pda, run_checked_instruction,
        run_checked_instruction_with_trailer, run_inline_instruction,
        run_inline_instruction_with_trailer, run_instruction, run_instruction_with_trailer,
        template_hash, write_template_chunk_instruction, PostConditionBuilder, RunInputs,
    },
    litesvm::LiteSVM,
    serde::{Deserialize, Deserializer},
    solana_address::Address,
    solana_instruction::{AccountMeta, Instruction},
    solana_keypair::Keypair,
    solana_signer::Signer,
    std::{collections::BTreeMap, fs, ops::Index},
};

/// The live-protocol examples' payloads and name orders, written by
/// `clients/js/src/protocol-examples.test.ts` (`pnpm fixtures`).
pub const EXAMPLES_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/protocol-examples.json"
);

/// The test-only runtime scenarios, in the same format: `clients/js/examples/scenarios`, written
/// by the same test. They are not examples, so they have a file of their own.
pub const SCENARIOS_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/protocol-scenarios.json"
);

/// Payload bytes per `write_template_chunk`. Its transaction is 209 bytes plus the chunk: one
/// signature, three keys, the blockhash, and the instruction's 5-byte header.
const WRITE_CHUNK_LEN: usize = 1_000;

/// One example: its compiled payload, the order of each kind of name as the compiler lays them
/// out in a run, and the step label of each program counter.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Example {
    #[serde(deserialize_with = "hex_payload")]
    pub payload: Vec<u8>,
    pub fixed_accounts: Vec<String>,
    pub inputs: Vec<String>,
    pub row_inputs: Vec<String>,
    pub batch_accounts: Vec<String>,
    pub account_groups: Vec<String>,
    /// The label of the step each instruction belongs to, by word program counter. A step spans
    /// several instructions, and unlabelled steps and hoisted loads have none.
    pub labels: BTreeMap<u16, String>,
}

impl Example {
    /// The label of the step the instruction at `pc` belongs to: where a run that failed with a
    /// program counter stopped. There is no reverse: a labelled step spans several pcs.
    pub fn label_at(&self, pc: u16) -> Option<&str> {
        self.labels.get(&pc).map(String::as_str)
    }
}

/// Every example in the fixture, by name: `&examples()["tokenSweepIntoSwap"]`.
pub struct Examples(BTreeMap<String, Example>);

/// Reads `fixtures/protocol-examples.json`.
pub fn examples() -> Examples {
    load(EXAMPLES_PATH)
}

/// Reads `fixtures/protocol-scenarios.json`: `&scenarios()["splitSellPayout"]`.
pub fn scenarios() -> Examples {
    load(SCENARIOS_PATH)
}

fn load(path: &str) -> Examples {
    let text = fs::read(path).unwrap_or_else(|error| panic!("reading {path} failed: {error}"));
    Examples(
        serde_json::from_slice(&text)
            .unwrap_or_else(|error| panic!("parsing {path} failed: {error}")),
    )
}

impl Examples {
    /// Every example, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Example)> {
        self.0
            .iter()
            .map(|(name, example)| (name.as_str(), example))
    }
}

impl Index<&str> for Examples {
    type Output = Example;

    fn index(&self, name: &str) -> &Example {
        self.0.get(name).unwrap_or_else(|| {
            panic!(
                "no example {name:?}; the fixture has {:?}",
                self.0.keys().collect::<Vec<_>>()
            )
        })
    }
}

fn hex_payload<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    Ok(decode_hex(&String::deserialize(deserializer)?))
}

/// Uploads `payload` as `creator`'s closable (`immutable = false`) template `id` and returns the
/// template's address.
///
/// It uses Ballista's own instructions: one `create_template` when that fits in a transaction,
/// otherwise `begin_template`, a `write_template_chunk` per 1,000 bytes, and
/// `finalize_template`. The creator pays.
///
/// # Panics
///
/// If any of those transactions fails.
pub fn upload(svm: &mut LiteSVM, creator: &Keypair, id: u16, payload: &[u8]) -> Address {
    upload_with_flags(svm, creator, id, false, payload)
}

/// Uploads `payload` as an immutable (`TEMPLATE_FLAG_IMMUTABLE`) template so `CloseTemplate` is
/// permanently refused and `CAP_IMMUTABLE` is set in the on-chain capability manifest.
pub fn upload_immutable(svm: &mut LiteSVM, creator: &Keypair, id: u16, payload: &[u8]) -> Address {
    upload_with_flags(svm, creator, id, true, payload)
}

/// Uploads `payload` as `creator`'s template `id` with explicit `immutable` flag.
pub fn upload_with_flags(
    svm: &mut LiteSVM,
    creator: &Keypair,
    id: u16,
    immutable: bool,
    payload: &[u8],
) -> Address {
    let creator_address = creator.pubkey();
    let (template, _) = find_template_pda(&creator_address, id);
    let create = create_template_instruction(creator_address, id, immutable, payload);
    let one_shot = tx::transaction(svm, creator, &[], std::slice::from_ref(&create), &[]);
    let instructions = if tx::wire_size(&one_shot) <= tx::PACKET_DATA_SIZE {
        vec![create]
    } else {
        let len = u32::try_from(payload.len()).expect("the payload's length fits in a u32");
        let mut chunked = vec![begin_template_instruction(
            creator_address,
            id,
            immutable,
            len,
            template_hash(payload),
        )];
        for (index, chunk) in payload.chunks(WRITE_CHUNK_LEN).enumerate() {
            let offset = u32::try_from(index * WRITE_CHUNK_LEN).unwrap();
            chunked.push(write_template_chunk_instruction(
                creator_address,
                template,
                offset,
                chunk,
            ));
        }
        chunked.push(finalize_template_instruction(creator_address, template));
        chunked
    };
    for instruction in instructions {
        tx::send(svm, creator, &[], &[instruction], &[])
            .unwrap_or_else(|failure| panic!("uploading template {id} failed: {failure:?}"));
    }
    template
}

/// Closes `creator`'s finalized non-immutable template account and reclaims its rent.
pub fn close(
    svm: &mut LiteSVM,
    creator: &Keypair,
    template: Address,
) -> Result<tx::Outcome, tx::Failure> {
    let ix = close_template_instruction(creator.pubkey(), template);
    tx::send(svm, creator, &[], &[ix], &[])
}

/// A run input's value. Its type must be the one the template declares.
#[derive(Clone, Copy, Debug)]
pub enum InputValue<'v> {
    Bool(bool),
    U8(u8),
    U16(u16),
    U32(u32),
    I32(i32),
    U64(u64),
    I64(i64),
    U128(u128),
    Pubkey(Address),
    /// Encoded with a little-endian `u16` length first.
    Bytes(&'v [u8]),
}

/// A `Run`, `RunChecked`, or `RunInline` instruction, bound by name.
///
/// The accounts are the template (for `Run` / `RunChecked`; omitted for `RunInline`), the fixed
/// accounts in `fixedAccounts` order, each batch row's accounts in `batchAccounts` order, then
/// each account group's members in `accountGroups` order. The data is one length byte per group in
/// `accountGroups` order, the inputs in `inputs` order, then each row's inputs in `rowInputs`
/// order, optionally followed by a Lighthouse v2 post-condition trailer.
///
/// Every binding is checked against the template: a name it does not declare, a name bound
/// twice, flags other than the declared ones, an address other than a pinned one, or a value of
/// another type panics. So does [`Run::build`] with a name left unbound, or a run larger than
/// Ballista takes.
///
/// ```text
/// let run = Run::new(template, &examples["tokenSweepIntoSwap"])
///     .account("seller", seller, true, true)
///     .input_bytes("routeArgs", &leg.route_args)
///     .input_u64("dustFloor", 1_000)
///     .group("routeAccounts", leg.instructions.swap.accounts[4..].to_vec())
///     // ... every other name ...
///     .build();
/// ```
pub struct Run<'a> {
    template: Option<Address>,
    view: ProgramView<'a>,
    accounts: Slots<'a, AccountMeta>,
    inputs: Slots<'a, Vec<u8>>,
    groups: Slots<'a, Vec<AccountMeta>>,
    rows: Vec<(Vec<AccountMeta>, Vec<Vec<u8>>)>,
    trailer: Option<PostConditionBuilder>,
    example: &'a Example,
}

/// One batch row's accounts and inputs, bound by name; see [`Run::row`].
pub struct Row<'a> {
    view: ProgramView<'a>,
    accounts: Slots<'a, AccountMeta>,
    inputs: Slots<'a, Vec<u8>>,
}

impl<'a> Run<'a> {
    /// Starts a stored run of the template at `template`, which holds `example`'s payload.
    ///
    /// # Panics
    ///
    /// If the payload does not parse, or its header counts differ from the fixture's name lists.
    pub fn new(template: Address, example: &'a Example) -> Self {
        Self::with_template(Some(template), example)
    }

    /// Starts an ephemeral `RunInline` of `example`'s payload without an on-chain template PDA.
    pub fn inline(example: &'a Example) -> Self {
        Self::with_template(None, example)
    }

    fn with_template(template: Option<Address>, example: &'a Example) -> Self {
        let view = ProgramView::parse(&example.payload)
            .unwrap_or_else(|error| panic!("the example's payload does not parse: {error:?}"));
        let header = view.header;
        assert!(
            header.fixed_account_count() == example.fixed_accounts.len()
                && header.batch_stride() == example.batch_accounts.len()
                && header.fixed_input_count() == example.inputs.len()
                && header.row_input_count() == example.row_inputs.len()
                && header.account_group_count() == example.account_groups.len(),
            "the fixture's names do not match its payload's header; regenerate it with `pnpm fixtures`"
        );
        Run {
            template,
            view,
            accounts: Slots::new("accounts", &example.fixed_accounts),
            inputs: Slots::new("inputs", &example.inputs),
            groups: Slots::new("account groups", &example.account_groups),
            rows: Vec::new(),
            trailer: None,
            example,
        }
    }

    /// Binds a fixed account. `writable` and `signer` must match the template's declared flags
    /// (unless the slot is declared `ACCOUNT_DYNAMIC_WRITABLE`, in which case `writable` may be
    /// `true` or `false`).
    pub fn account(mut self, name: &str, address: Address, writable: bool, signer: bool) -> Self {
        let position = self.accounts.position(name);
        let meta = bind_account(&self.view, position, name, address, writable, signer);
        self.accounts.set(name, position, meta);
        self
    }

    /// Binds an input.
    pub fn input(mut self, name: &str, value: InputValue) -> Self {
        let position = self.inputs.position(name);
        let bytes = encode_input(&self.view, position, name, value);
        self.inputs.set(name, position, bytes);
        self
    }

    /// Binds an account group's members, in order. Members never sign: Ballista forwards them
    /// with the transaction's writable flag and without a signature, so each is passed as a
    /// non-signer and keeps its writable flag.
    pub fn group(mut self, name: &str, members: impl IntoIterator<Item = AccountMeta>) -> Self {
        let position = self.groups.position(name);
        let members: Vec<AccountMeta> = members
            .into_iter()
            .map(|member| AccountMeta {
                is_signer: false,
                ..member
            })
            .collect();
        assert!(
            members.len() <= usize::from(u8::MAX),
            "account group {name} has {} members; at most 255 fit its length byte",
            members.len()
        );
        self.groups.set(name, position, members);
        self
    }

    /// Adds a batch row, bound by the example's `batchAccounts` and `rowInputs` names.
    ///
    /// # Panics
    ///
    /// If the row leaves a name unbound.
    pub fn row(mut self, fill: impl FnOnce(Row<'a>) -> Row<'a>) -> Self {
        let row = fill(Row {
            view: self.view,
            accounts: Slots::new("batch accounts", &self.example.batch_accounts),
            inputs: Slots::new("row inputs", &self.example.row_inputs),
        });
        check_bound(
            &format!("in batch row {}", self.rows.len()),
            [row.accounts.unbound(), row.inputs.unbound()],
        );
        self.rows.push((row.accounts.finish(), row.inputs.finish()));
        self
    }

    /// Attaches a caller-supplied Lighthouse v2 post-condition trailer to this run.
    pub fn post_conditions(mut self, trailer: PostConditionBuilder) -> Self {
        self.trailer = Some(trailer);
        self
    }

    fn finish_parts(self, max_runtime_accounts: usize) -> (Vec<AccountMeta>, Vec<u8>, Option<Vec<u8>>) {
        check_bound(
            "in the run",
            [
                self.accounts.unbound(),
                self.inputs.unbound(),
                self.groups.unbound(),
            ],
        );
        let header = self.view.header;
        assert!(
            (header.batch_min_iterations()..=header.batch_max_iterations())
                .contains(&self.rows.len()),
            "{} batch rows; the template takes {} to {}",
            self.rows.len(),
            header.batch_min_iterations(),
            header.batch_max_iterations()
        );
        let groups = self.groups.finish();
        let lengths: Vec<u8> = groups
            .iter()
            .map(|members| u8::try_from(members.len()).unwrap())
            .collect();

        let mut accounts = self.accounts.finish();
        let mut data = RunInputs::new().groups(&lengths).finish();
        data.extend(self.inputs.finish().concat());
        for (row_accounts, row_inputs) in self.rows {
            accounts.extend(row_accounts);
            data.extend(row_inputs.concat());
        }
        accounts.extend(groups.into_iter().flatten());
        assert!(
            accounts.len() <= max_runtime_accounts,
            "the run passes {} runtime accounts; Ballista takes at most {max_runtime_accounts}",
            accounts.len()
        );
        assert!(
            data.len() <= MAX_INPUT_BYTES,
            "the run's inputs are {} bytes; Ballista takes at most {MAX_INPUT_BYTES}",
            data.len()
        );
        let trailer = self.trailer.and_then(|builder| {
            (!builder.is_empty()).then(|| {
                builder
                    .encode_for_template(&self.example.fixed_accounts, Some(accounts.len()))
                    .unwrap_or_else(|error| panic!("invalid post-condition trailer: {error}"))
            })
        });
        (accounts, data, trailer)
    }

    /// The `Run` (`IX_RUN = 6`) instruction.
    ///
    /// # Panics
    ///
    /// If started with [`Run::inline`], if a name is unbound, the row count is outside the
    /// template's batch bounds, or the run passes more than 63 runtime accounts (64 including the
    /// template account) or 1,024 bytes of inputs.
    pub fn build(self) -> Instruction {
        let template = self
            .template
            .expect("Run::inline must be finished with build_inline()");
        let (accounts, data, trailer) = self.finish_parts(MAX_RUNTIME_ACCOUNTS - 1);
        match trailer {
            Some(trailer) => run_instruction_with_trailer(template, accounts, &data, &trailer),
            None => run_instruction(template, accounts, &data),
        }
    }

    /// The `RunChecked` (`IX_RUN_CHECKED = 7`) instruction pinning `template_hash(&example.payload)`
    /// and `required_cap_flags`.
    pub fn build_checked(self, required_cap_flags: u32) -> Instruction {
        let hash = template_hash(&self.example.payload);
        self.build_checked_with_hash(hash, required_cap_flags)
    }

    /// The `RunChecked` instruction pinning an explicit `expected_payload_hash` and
    /// `required_cap_flags`.
    pub fn build_checked_with_hash(
        self,
        expected_payload_hash: [u8; 32],
        required_cap_flags: u32,
    ) -> Instruction {
        let template = self
            .template
            .expect("Run::inline must be finished with build_inline()");
        let (accounts, data, trailer) = self.finish_parts(MAX_RUNTIME_ACCOUNTS - 1);
        match trailer {
            Some(trailer) => run_checked_instruction_with_trailer(
                template,
                accounts,
                expected_payload_hash,
                required_cap_flags,
                &data,
                &trailer,
            ),
            None => run_checked_instruction(
                template,
                accounts,
                expected_payload_hash,
                required_cap_flags,
                &data,
            ),
        }
    }

    /// The `RunInline` (`IX_RUN_INLINE = 8`) instruction executing `example.payload` without a
    /// stored template account (up to 64 runtime accounts).
    pub fn build_inline(self) -> Instruction {
        let payload = &self.example.payload;
        assert!(
            !payload.is_empty() && payload.len() <= MAX_INLINE_PAYLOAD_LEN,
            "inline payload is {} bytes; must be 1 to {MAX_INLINE_PAYLOAD_LEN}",
            payload.len()
        );
        let (accounts, data, trailer) = self.finish_parts(MAX_RUNTIME_ACCOUNTS);
        match trailer {
            Some(trailer) => {
                run_inline_instruction_with_trailer(accounts, payload, &data, &trailer)
            }
            None => run_inline_instruction(accounts, payload, &data),
        }
    }
}

impl<'a> Row<'a> {
    /// Binds one of the row's accounts; see [`Run::account`].
    pub fn account(mut self, name: &str, address: Address, writable: bool, signer: bool) -> Self {
        let position = self.accounts.position(name);
        let constraint = self.view.header.fixed_account_count() + position;
        let meta = bind_account(&self.view, constraint, name, address, writable, signer);
        self.accounts.set(name, position, meta);
        self
    }

    /// Binds one of the row's inputs.
    pub fn input(mut self, name: &str, value: InputValue) -> Self {
        let position = self.inputs.position(name);
        let descriptor = self.view.header.fixed_input_count() + position;
        let bytes = encode_input(&self.view, descriptor, name, value);
        self.inputs.set(name, position, bytes);
        self
    }
}

/// `input_bool`, `input_u64` and the rest: [`Run::input`] and [`Row::input`] with the type named.
macro_rules! typed_inputs {
    ($builder:ident) => {
        impl $builder<'_> {
            pub fn input_bool(self, name: &str, value: bool) -> Self {
                self.input(name, InputValue::Bool(value))
            }
            pub fn input_u8(self, name: &str, value: u8) -> Self {
                self.input(name, InputValue::U8(value))
            }
            pub fn input_u16(self, name: &str, value: u16) -> Self {
                self.input(name, InputValue::U16(value))
            }
            pub fn input_u32(self, name: &str, value: u32) -> Self {
                self.input(name, InputValue::U32(value))
            }
            pub fn input_i32(self, name: &str, value: i32) -> Self {
                self.input(name, InputValue::I32(value))
            }
            pub fn input_u64(self, name: &str, value: u64) -> Self {
                self.input(name, InputValue::U64(value))
            }
            pub fn input_i64(self, name: &str, value: i64) -> Self {
                self.input(name, InputValue::I64(value))
            }
            pub fn input_u128(self, name: &str, value: u128) -> Self {
                self.input(name, InputValue::U128(value))
            }
            pub fn input_pubkey(self, name: &str, value: Address) -> Self {
                self.input(name, InputValue::Pubkey(value))
            }
            pub fn input_bytes(self, name: &str, value: &[u8]) -> Self {
                self.input(name, InputValue::Bytes(value))
            }
        }
    };
}
typed_inputs!(Run);
typed_inputs!(Row);

/// Values bound by name to the positions a fixture's name list gives them.
struct Slots<'a, T> {
    /// What the names are, in the plural: "accounts", "row inputs".
    kind: &'static str,
    names: &'a [String],
    values: Vec<Option<T>>,
}

impl<'a, T> Slots<'a, T> {
    fn new(kind: &'static str, names: &'a [String]) -> Self {
        Slots {
            kind,
            names,
            values: names.iter().map(|_| None).collect(),
        }
    }

    fn position(&self, name: &str) -> usize {
        self.names
            .iter()
            .position(|declared| declared == name)
            .unwrap_or_else(|| {
                panic!(
                    "the template has no {} named {name:?}; it declares {:?}",
                    self.kind, self.names
                )
            })
    }

    fn set(&mut self, name: &str, position: usize, value: T) {
        assert!(
            self.values[position].is_none(),
            "{name:?} is bound twice ({})",
            self.kind
        );
        self.values[position] = Some(value);
    }

    /// `accounts ["kamino", "owner"]`: the names nothing was bound to, if any.
    fn unbound(&self) -> Option<String> {
        let unbound: Vec<&String> = self
            .names
            .iter()
            .zip(&self.values)
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name)
            .collect();
        (!unbound.is_empty()).then(|| format!("{} {unbound:?}", self.kind))
    }

    /// The values in the fixture's order, once [`check_bound`] has passed.
    fn finish(self) -> Vec<T> {
        self.values
            .into_iter()
            .map(|value| value.expect("every name is bound"))
            .collect()
    }
}

fn check_bound<const N: usize>(place: &str, unbound: [Option<String>; N]) {
    let unbound: Vec<String> = unbound.into_iter().flatten().collect();
    assert!(
        unbound.is_empty(),
        "unbound {place}: {}",
        unbound.join(", ")
    );
}

fn bind_account(
    view: &ProgramView,
    constraint: usize,
    name: &str,
    address: Address,
    writable: bool,
    signer: bool,
) -> AccountMeta {
    let constraint = &view.accounts[constraint];
    let declared_signer = constraint.flags & ACCOUNT_SIGNER != 0;
    if constraint.flags & ACCOUNT_DYNAMIC_WRITABLE != 0 {
        assert_eq!(
            signer, declared_signer,
            "account {name:?}: signer must be the template's declared flag"
        );
    } else {
        let declared = (constraint.flags & ACCOUNT_WRITABLE != 0, declared_signer);
        assert_eq!(
            (writable, signer),
            declared,
            "account {name:?}: (writable, signer) must be the template's declared flags"
        );
    }
    if constraint.address_index != NO_INDEX {
        let pinned =
            Address::new_from_array(view.pubkeys[usize::from(constraint.address_index)].bytes);
        assert_eq!(address, pinned, "account {name:?} is pinned to {pinned}");
    }
    AccountMeta {
        pubkey: address,
        is_signer: signer,
        is_writable: writable,
    }
}

fn encode_input(view: &ProgramView, descriptor: usize, name: &str, value: InputValue) -> Vec<u8> {
    let descriptor = &view.inputs[descriptor];
    let input_type = match value {
        InputValue::Bool(_) => INPUT_BOOL,
        InputValue::U8(_) => INPUT_U8,
        InputValue::U16(_) => INPUT_U16,
        InputValue::U32(_) => INPUT_U32,
        InputValue::I32(_) => INPUT_I32,
        InputValue::U64(_) => INPUT_U64,
        InputValue::I64(_) => INPUT_I64,
        InputValue::U128(_) => INPUT_U128,
        InputValue::Pubkey(_) => INPUT_PUBKEY,
        InputValue::Bytes(_) => INPUT_BYTES,
    };
    // The type first: another type's maximum length says nothing useful.
    assert_eq!(
        descriptor.input_type,
        input_type,
        "input {name:?} is a {}, not a {}",
        type_name(descriptor.input_type),
        type_name(input_type)
    );
    let encoded = match value {
        InputValue::Bool(value) => RunInputs::new().bool(value),
        InputValue::U8(value) => RunInputs::new().u8(value),
        InputValue::U16(value) => RunInputs::new().u16(value),
        InputValue::U32(value) => RunInputs::new().u32(value),
        InputValue::I32(value) => RunInputs::new().i32(value),
        InputValue::U64(value) => RunInputs::new().u64(value),
        InputValue::I64(value) => RunInputs::new().i64(value),
        InputValue::U128(value) => RunInputs::new().u128(value),
        InputValue::Pubkey(value) => RunInputs::new().pubkey(&value),
        InputValue::Bytes(value) => {
            assert!(
                value.len() <= descriptor.max_len(),
                "input {name:?} takes at most {} bytes; given {}",
                descriptor.max_len(),
                value.len()
            );
            RunInputs::new().bytes(value)
        }
    };
    encoded.finish()
}

fn type_name(input_type: u8) -> &'static str {
    match input_type {
        INPUT_BOOL => "bool",
        INPUT_U8 => "u8",
        INPUT_U16 => "u16",
        INPUT_U32 => "u32",
        INPUT_I32 => "i32",
        INPUT_U64 => "u64",
        INPUT_I64 => "i64",
        INPUT_U128 => "u128",
        INPUT_PUBKEY => "pubkey",
        INPUT_BYTES => "bytes",
        _ => "value of an unknown type",
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{
            kamino, snapshot,
            wallet::{fund, keypair, SOL},
        },
        ballista_sdk::{
            ballista_common::template::{
                TemplateAccount, ACCOUNT_EXECUTABLE, DATA_REG_U64, MAX_TEMPLATE_PAYLOAD_LEN,
                TEMPLATE_ACCOUNT_VERSION,
            },
            ProgramBuilder, Segment, CAP_ALL_PROGRAMS_PINNED, CAP_IMMUTABLE, CAP_ZERO_CPI, IX_RUN,
            SYSTEM_PROGRAM_ID, TOKEN_PROGRAM_ID,
        },
    };

    const JUPITER: Address = Address::from_str_const("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4");
    const KAMINO: Address = Address::from_str_const("KLend2g3cP87fffoy8q1mQqGKjrxjC8boSyAYavgmjD");

    fn key(byte: u8) -> Address {
        Address::new_from_array([byte; 32])
    }

    #[test]
    fn every_example_lines_up_with_its_payload() {
        let (examples, scenarios) = (examples(), scenarios());
        assert_eq!(examples.iter().count(), 12);
        assert_eq!(scenarios.iter().count(), 7);
        for (name, example) in examples.iter().chain(scenarios.iter()) {
            // `Run::new` checks the header's counts against the name lists.
            let view = Run::new(key(1), example).view;
            assert!(!example.labels.is_empty(), "{name} labels no step");
            let code_words = view.code.len();
            assert!(
                example
                    .labels
                    .keys()
                    .all(|&pc| usize::from(pc) < code_words),
                "{name} labels a word pc past its {code_words} code words"
            );
        }
    }

    /// Every instruction of a labelled step carries the label, so any word pc a failure reports in
    /// it names the step. `BVM2` instructions occupy 1..=3 words each.
    #[test]
    fn labels_name_the_step_each_pc_belongs_to() {
        let examples = examples();
        // Program counters move whenever a template changes, so this checks the shape of the map
        // rather than particular numbers: the fill check is the last step, one step spans several
        // consecutive variable-width instructions, and the floor it compares against is computed
        // immediately before it.
        let swap = &examples["jupiterOracleCheckedSwap"];
        let fill: Vec<u16> = swap
            .labels
            .iter()
            .filter(|(_, label)| label.as_str() == "fillBeatTheOracle")
            .map(|(pc, _)| *pc)
            .collect();
        assert!(
            fill.len() > 1,
            "a labelled step spans several pcs: {fill:?}"
        );
        assert!(
            fill.windows(2)
                .all(|pair| (1..=3).contains(&(pair[1] - pair[0]))),
            "{fill:?}"
        );
        assert_eq!(fill.last(), swap.labels.keys().max());
        let before_fill = swap
            .labels
            .range(..fill[0])
            .next_back()
            .map(|(_, label)| label.as_str());
        assert_eq!(before_fill, Some("computeOracleFloor"));
        // Inputs and constants are loaded before the first step, unlabelled.
        assert_eq!(swap.label_at(0), None);

        let sweep = &examples["tokenSweepIntoSwap"];
        let worth: Vec<u16> = sweep
            .labels
            .iter()
            .filter(|(_, label)| label.as_str() == "worthSelling")
            .map(|(pc, _)| *pc)
            .collect();
        assert!(worth.len() > 1, "{worth:?}");
        assert!(
            worth
                .windows(2)
                .all(|pair| (1..=3).contains(&(pair[1] - pair[0]))),
            "{worth:?}"
        );
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    /// Ballista built from source in a bare SVM, and a funded creator.
    fn bare_svm() -> (LiteSVM, Keypair) {
        let mut svm = LiteSVM::new();
        snapshot::add_ballista(&mut svm);
        let creator = keypair(b"ballista-protocol-tests-creator1");
        fund(&mut svm, &creator.pubkey(), SOL);
        (svm, creator)
    }

    /// `payroll-row-amounts` in `clients/js/src/fixtures.test.ts`: the treasury pays each row's
    /// `recipient` that row's `amount`.
    #[test]
    fn a_run_with_batch_rows_lands() {
        let example = Example {
            payload: decode_hex(include_str!("../../../fixtures/payroll-row-amounts.hex")),
            fixed_accounts: names(&["systemProgram", "treasury"]),
            inputs: vec![],
            row_inputs: names(&["amount"]),
            batch_accounts: names(&["recipient"]),
            account_groups: vec![],
            labels: BTreeMap::new(),
        };
        let (mut svm, creator) = bare_svm();
        let treasury = keypair(b"ballista-protocol-tests-sender-1");
        let first = keypair(b"ballista-protocol-tests-receiver").pubkey();
        let second = keypair(b"ballista-protocol-tests-receive2").pubkey();
        for key in [treasury.pubkey(), first, second] {
            fund(&mut svm, &key, SOL);
        }
        let template = upload(&mut svm, &creator, 1, &example.payload);
        let run = Run::new(template, &example)
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .account("treasury", treasury.pubkey(), true, true)
            .row(|row| {
                row.account("recipient", first, true, false)
                    .input_u64("amount", 100)
            })
            .row(|row| {
                row.input_u64("amount", 250)
                    .account("recipient", second, true, false)
            })
            .build();
        tx::send(&mut svm, &treasury, &[], &[run], &[]).unwrap();
        assert_eq!(svm.get_balance(&first), Some(SOL + 100));
        assert_eq!(svm.get_balance(&second), Some(SOL + 250));
    }

    /// `group-forward-transfer` in `clients/js/src/fixtures.test.ts`: a transfer that forwards the
    /// `extra` group after its own accounts.
    #[test]
    fn a_run_with_an_account_group_lands() {
        let example = Example {
            payload: decode_hex(include_str!("../../../fixtures/group-forward-transfer.hex")),
            fixed_accounts: names(&["systemProgram", "source", "destination"]),
            inputs: names(&["amount"]),
            row_inputs: vec![],
            batch_accounts: vec![],
            account_groups: names(&["extra"]),
            labels: BTreeMap::new(),
        };
        let (mut svm, creator) = bare_svm();
        let source = keypair(b"ballista-protocol-tests-sender-1");
        let destination = keypair(b"ballista-protocol-tests-receiver").pubkey();
        let extra = keypair(b"ballista-protocol-tests-receive2").pubkey();
        for key in [source.pubkey(), destination, extra] {
            fund(&mut svm, &key, SOL);
        }
        let template = upload(&mut svm, &creator, 1, &example.payload);
        let run = Run::new(template, &example)
            .group(
                "extra",
                [
                    AccountMeta::new(extra, false),
                    AccountMeta::new_readonly(source.pubkey(), true),
                ],
            )
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .account("source", source.pubkey(), true, true)
            .account("destination", destination, true, false)
            .input_u64("amount", 555)
            .build();
        tx::send(&mut svm, &source, &[], &[run], &[]).unwrap();
        assert_eq!(svm.get_balance(&destination), Some(SOL + 555));
        assert_eq!(svm.get_balance(&extra), Some(SOL));
    }

    /// No fixture has every kind of name at once, so this template is authored here: once
    /// `enabled`, the treasury pays each row's `recipient` its `amount`, forwarding the `extra`
    /// group. The fixed input is a `bool` and the row input a `u64`, so a row input read against
    /// the fixed inputs' descriptors fails, as would either kind of value in the other's place.
    fn every_kind_of_name() -> Example {
        let mut builder = ProgramBuilder::new();
        builder.account_groups(1);
        let system = builder.account(
            ACCOUNT_EXECUTABLE,
            Some(SYSTEM_PROGRAM_ID.to_bytes()),
            None,
            0,
        );
        let treasury = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let recipient = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
        builder.batch(3, 1);
        let enabled = builder.input(INPUT_BOOL, 0);
        let amount = builder.row_input(INPUT_U64, 0);
        let enabled = builder.load_input(enabled);
        builder.require(enabled);
        let transfer = builder.blob(&[2, 0, 0, 0]);
        builder.mark_carry_limits();
        builder.for_each(|body| {
            let amount = body.load_input(amount);
            let pay = body.cpi_with_group(
                system,
                &[
                    (treasury, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                    (recipient, ACCOUNT_WRITABLE),
                ],
                &[
                    Segment::Literal(transfer),
                    Segment::Register(DATA_REG_U64, amount),
                ],
                0,
            );
            body.invoke(pay, None);
        });
        Example {
            payload: builder.build().unwrap(),
            fixed_accounts: names(&["systemProgram", "treasury"]),
            inputs: names(&["enabled"]),
            row_inputs: names(&["amount"]),
            batch_accounts: names(&["recipient"]),
            account_groups: names(&["extra"]),
            labels: BTreeMap::new(),
        }
    }

    /// Accounts go fixed, rows, then groups; data goes group lengths, fixed inputs, then rows'
    /// inputs. Bound out of order, the run must still land and pay each row its own amount.
    #[test]
    fn a_run_with_every_kind_of_name_lands() {
        let example = every_kind_of_name();
        let (mut svm, creator) = bare_svm();
        let treasury = keypair(b"ballista-protocol-tests-sender-1");
        let first = keypair(b"ballista-protocol-tests-receiver").pubkey();
        let second = keypair(b"ballista-protocol-tests-receive2").pubkey();
        let extra = keypair(b"ballista-protocol-tests-receive3").pubkey();
        for key in [treasury.pubkey(), first, second, extra] {
            fund(&mut svm, &key, SOL);
        }
        let template = upload(&mut svm, &creator, 1, &example.payload);
        let run = Run::new(template, &example)
            .group("extra", [AccountMeta::new_readonly(extra, false)])
            .row(|row| {
                row.input_u64("amount", 100)
                    .account("recipient", first, true, false)
            })
            .input_bool("enabled", true)
            .row(|row| {
                row.account("recipient", second, true, false)
                    .input_u64("amount", 250)
            })
            .account("treasury", treasury.pubkey(), true, true)
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .build();
        let outcome = tx::send(&mut svm, &treasury, &[], &[run], &[]).unwrap();
        assert_eq!(svm.get_balance(&first), Some(SOL + 100));
        assert_eq!(svm.get_balance(&second), Some(SOL + 250));
        assert_eq!(svm.get_balance(&extra), Some(SOL));
        assert_eq!(
            svm.get_balance(&treasury.pubkey()),
            Some(SOL - 350 - outcome.fee)
        );
    }

    #[test]
    #[should_panic(expected = "0 batch rows; the template takes 1 to 3")]
    fn too_few_batch_rows_panic() {
        let example = every_kind_of_name();
        let _ = Run::new(key(99), &example)
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .account("treasury", key(1), true, true)
            .input_bool("enabled", true)
            .group("extra", [])
            .build();
    }

    #[test]
    #[should_panic(expected = "the run passes 64 runtime accounts; Ballista takes at most 63")]
    fn more_than_63_runtime_accounts_in_stored_run_panic() {
        let examples = examples();
        let example = &examples["tokenSweepIntoSwap"];
        // Five fixed accounts and 59 route accounts = 64 runtime accounts (65 with template).
        let route: Vec<AccountMeta> = (0..59)
            .map(|index| AccountMeta::new_readonly(key(index), false))
            .collect();
        let _ = Run::new(key(99), example)
            .account("jupiter", JUPITER, false, false)
            .account("tokenProgram", TOKEN_PROGRAM_ID, false, false)
            .account("seller", key(1), true, true)
            .account("sourceAta", key(2), true, false)
            .account("destinationAta", key(3), true, false)
            .input_bytes("routeArgs", &[0; 23])
            .input_u64("dustFloor", 0)
            .group("routeAccounts", route)
            .build();
    }

    #[test]
    #[should_panic(expected = "the run's inputs are 1026 bytes; Ballista takes at most 1024")]
    fn more_than_1024_input_bytes_panic() {
        let mut builder = ProgramBuilder::new();
        builder.input(INPUT_BYTES, 1_024);
        let example = Example {
            payload: builder.build().unwrap(),
            fixed_accounts: vec![],
            inputs: names(&["blob"]),
            row_inputs: vec![],
            batch_accounts: vec![],
            account_groups: vec![],
            labels: BTreeMap::new(),
        };
        // Within the input's own bound, but its length prefix takes the run past Ballista's.
        let _ = Run::new(key(99), &example)
            .input_bytes("blob", &[0; 1_024])
            .build();
    }

    #[test]
    #[should_panic(expected = "input \"routeArgs\" takes at most 531 bytes; given 532")]
    fn bytes_longer_than_declared_panic() {
        let examples = examples();
        let _ =
            deposit_run(&examples["jupiterDepositExactOutput"]).input_bytes("routeArgs", &[0; 532]);
    }

    /// Another type's maximum length would say "at most 0 bytes", which is no help.
    #[test]
    #[should_panic(expected = "input \"minimumOut\" is a u64, not a bytes")]
    fn a_value_of_another_type_is_named_before_its_length() {
        let examples = examples();
        let _ = deposit_run(&examples["jupiterDepositExactOutput"])
            .input_bytes("minimumOut", &[0; 600]);
    }

    /// Bound in scrambled order, the run comes out in the fixture's order; compare with the same
    /// instruction assembled by hand from `jupiterDepositExactOutput`'s current order.
    #[test]
    fn a_run_built_by_name_matches_one_built_by_hand() {
        let examples = examples();
        let example = &examples["jupiterDepositExactOutput"];
        let template = key(99);
        let owner = key(4);
        let mut route_args = vec![1, 0, 0, 0, 2, 3, 4];
        route_args.extend_from_slice(&1_000_000u64.to_le_bytes());
        route_args.extend_from_slice(&990_000u64.to_le_bytes());
        route_args.extend_from_slice(&50u16.to_le_bytes());
        route_args.push(0u8);
        let route_accounts = vec![
            AccountMeta::new_readonly(JUPITER, false),
            AccountMeta::new(key(21), false),
            // Signer flags are dropped: group members never sign.
            AccountMeta::new(owner, true),
        ];

        let farm_accounts = vec![
            AccountMeta::new(key(22), false),
            AccountMeta::new(key(23), false),
            AccountMeta::new_readonly(kamino::FARMS, false),
        ];

        let built = Run::new(template, example)
            .group("farmAccounts", farm_accounts)
            .group("routeAccounts", route_accounts)
            .input_u64("minimumOut", 1_234_567)
            .account("reserveDestinationDepositCollateral", key(13), true, false)
            .account("reserveCollateralMint", key(12), true, false)
            .account("reserveLiquiditySupply", key(11), true, false)
            .account("reserveLiquidityMint", key(14), false, false)
            .account("reserve", key(10), true, false)
            .account("lendingMarketAuthority", key(9), false, false)
            .account("lendingMarket", key(8), false, false)
            .account("obligation", key(7), true, false)
            .account("destinationAta", key(6), true, false)
            .account("sourceAta", key(5), true, false)
            .account("owner", owner, true, true)
            .account(
                "instructionsSysvar",
                kamino::INSTRUCTIONS_SYSVAR,
                false,
                false,
            )
            .input_bytes("routeArgs", &route_args)
            .account("tokenProgram", TOKEN_PROGRAM_ID, false, false)
            .account("kamino", KAMINO, false, false)
            .account("jupiter", JUPITER, false, false)
            .build();

        // `IX_RUN` (6), `run_flags` (0), then routeAccounts' length and farmAccounts'.
        let mut data = vec![IX_RUN, 0, 3, 3];
        data.extend_from_slice(&(route_args.len() as u16).to_le_bytes());
        data.extend_from_slice(&route_args);
        data.extend_from_slice(&1_234_567u64.to_le_bytes());
        let by_hand = Instruction {
            program_id: ballista_sdk::ID,
            accounts: vec![
                AccountMeta::new_readonly(template, false),
                AccountMeta::new_readonly(JUPITER, false),
                AccountMeta::new_readonly(KAMINO, false),
                AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
                AccountMeta::new_readonly(kamino::INSTRUCTIONS_SYSVAR, false),
                AccountMeta::new(owner, true),
                AccountMeta::new(key(5), false),
                AccountMeta::new(key(6), false),
                AccountMeta::new(key(7), false),
                AccountMeta::new_readonly(key(8), false),
                AccountMeta::new_readonly(key(9), false),
                AccountMeta::new(key(10), false),
                AccountMeta::new_readonly(key(14), false),
                AccountMeta::new(key(11), false),
                AccountMeta::new(key(12), false),
                AccountMeta::new(key(13), false),
                AccountMeta::new_readonly(JUPITER, false),
                AccountMeta::new(key(21), false),
                AccountMeta::new(owner, false),
                AccountMeta::new(key(22), false),
                AccountMeta::new(key(23), false),
                AccountMeta::new_readonly(kamino::FARMS, false),
            ],
            data,
        };
        assert_eq!(built, by_hand);
    }

    fn deposit_run(example: &Example) -> Run<'_> {
        Run::new(key(99), example)
    }

    #[test]
    #[should_panic(expected = "the template has no accounts named \"payer\"")]
    fn an_unknown_name_panics() {
        let examples = examples();
        let _ = deposit_run(&examples["jupiterDepositExactOutput"]).account(
            "payer",
            key(1),
            true,
            true,
        );
    }

    #[test]
    #[should_panic(
        expected = "unbound in the run: accounts [\"kamino\", \"tokenProgram\", \"instructionsSysvar\", \"owner\", \"sourceAta\", \"destinationAta\", \"obligation\", \"lendingMarket\", \"lendingMarketAuthority\", \"reserve\", \"reserveLiquidityMint\", \"reserveLiquiditySupply\", \"reserveCollateralMint\", \"reserveDestinationDepositCollateral\"], inputs [\"routeArgs\", \"minimumOut\"], account groups [\"routeAccounts\", \"farmAccounts\"]"
    )]
    fn a_missing_name_panics() {
        let examples = examples();
        let _ = deposit_run(&examples["jupiterDepositExactOutput"])
            .account("jupiter", JUPITER, false, false)
            .build();
    }

    #[test]
    #[should_panic(expected = "must be the template's declared flags")]
    fn flags_other_than_the_declared_ones_panic() {
        let examples = examples();
        let _ = deposit_run(&examples["jupiterDepositExactOutput"]).account(
            "owner",
            key(4),
            true,
            false,
        );
    }

    #[test]
    #[should_panic(expected = "is pinned to JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4")]
    fn another_address_for_a_pinned_account_panics() {
        let examples = examples();
        let _ = deposit_run(&examples["jupiterDepositExactOutput"]).account(
            "jupiter",
            key(1),
            false,
            false,
        );
    }

    #[test]
    #[should_panic(expected = "input \"minimumOut\" is a u64, not a i64")]
    fn a_value_of_another_type_panics() {
        let examples = examples();
        let _ = deposit_run(&examples["jupiterDepositExactOutput"]).input_i64("minimumOut", 1);
    }

    #[test]
    #[should_panic(expected = "\"minimumOut\" is bound twice (inputs)")]
    fn a_name_bound_twice_panics() {
        let examples = examples();
        let _ = deposit_run(&examples["jupiterDepositExactOutput"])
            .input_u64("minimumOut", 1)
            .input_u64("minimumOut", 2);
    }

    /// The meta the template declares for account record `constraint`: its flags, and its pinned
    /// address or else `address`.
    fn declared(view: &ProgramView, constraint: usize, address: Address) -> AccountMeta {
        let constraint = &view.accounts[constraint];
        let pubkey = match constraint.address_index {
            NO_INDEX => address,
            index => Address::new_from_array(view.pubkeys[usize::from(index)].bytes),
        };
        AccountMeta {
            pubkey,
            is_signer: constraint.flags & ACCOUNT_SIGNER != 0,
            is_writable: constraint.flags & ACCOUNT_WRITABLE != 0,
        }
    }

    /// Batch rows follow the fixed accounts, and row accounts go in `batchAccounts` order.
    #[test]
    fn batch_rows_follow_the_fixed_accounts() {
        let examples = examples();
        let example = &examples["orcaHarvestManyPositions"];
        let view = ProgramView::parse(&example.payload).unwrap();
        let fixed = example.fixed_accounts.len();
        let mut run = Run::new(key(99), example);
        let mut expected = vec![AccountMeta::new_readonly(key(99), false)];
        for (position, name) in example.fixed_accounts.iter().enumerate() {
            let meta = declared(&view, position, key(position as u8));
            run = run.account(name, meta.pubkey, meta.is_writable, meta.is_signer);
            expected.push(meta);
        }
        for row in 0..2 {
            let metas: Vec<AccountMeta> = (0..example.batch_accounts.len())
                .map(|at| declared(&view, fixed + at, key(50 + 10 * row + at as u8)))
                .collect();
            run = run.row(|mut fill| {
                for (name, meta) in example.batch_accounts.iter().zip(&metas).rev() {
                    fill = fill.account(name, meta.pubkey, meta.is_writable, meta.is_signer);
                }
                fill
            });
            expected.extend(metas);
        }
        let built = run.input_u64("dustFloor", 9).build();
        assert_eq!(built.accounts, expected);
        assert_eq!(built.data, [&[IX_RUN, 0][..], &9u64.to_le_bytes()].concat());
    }

    /// A template too large for one transaction goes up in chunks, writes a 128-byte v3 header
    /// with its capability manifest, and runs.
    #[test]
    fn a_large_template_uploads_in_chunks() {
        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE,
            Some(SYSTEM_PROGRAM_ID.to_bytes()),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let to = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let lamports = builder.input(INPUT_U64, 0);
        let amount = builder.load_input(lamports);
        let transfer = builder.blob(&[2, 0, 0, 0]);
        // Unused bytes, there only to make the payload too large for one transaction.
        builder.blob(&[0xab; 2_500]);
        let cpi = builder.cpi(
            system,
            &[
                (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (to, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(transfer),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        builder.invoke(cpi, None);
        let payload = builder.build().unwrap();
        assert!(payload.len() > 2_500 && payload.len() <= MAX_TEMPLATE_PAYLOAD_LEN);

        let mut svm = LiteSVM::new();
        snapshot::add_ballista(&mut svm);
        let creator = keypair(b"ballista-protocol-tests-creator2");
        let destination = keypair(b"ballista-protocol-tests-receiver").pubkey();
        fund(&mut svm, &creator.pubkey(), 10 * SOL);
        fund(&mut svm, &destination, SOL);
        let template = upload(&mut svm, &creator, 7, &payload);

        let stored = svm.get_account(&template).unwrap();
        let account = TemplateAccount::parse(&stored.data).unwrap();
        assert_eq!(account.header().version(), TEMPLATE_ACCOUNT_VERSION);
        assert_eq!(account.header().as_bytes().len(), 128);
        assert!(!account.header().is_immutable());
        assert_ne!(
            account.header().manifest().cap_flags() & CAP_ALL_PROGRAMS_PINNED,
            0
        );
        assert_eq!(account.payload(), payload.as_slice());
        assert!(account.finalized_program().is_ok());

        let run = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
                AccountMeta::new(creator.pubkey(), true),
                AccountMeta::new(destination, false),
            ],
            &RunInputs::new().u64(1_000).finish(),
        );
        tx::send(&mut svm, &creator, &[], &[run], &[]).unwrap();
        assert_eq!(svm.get_balance(&destination), Some(SOL + 1_000));
    }

    /// Mutable templates can be closed to reclaim rent; immutable templates set `CAP_IMMUTABLE`
    /// and refuse `CloseTemplate` with `TemplateImmutable`. `RunChecked`, `RunInline`, and
    /// caller-attached Lighthouse v2 post-condition trailers enforce their invariants on-chain.
    #[test]
    fn lifecycle_checked_inline_and_post_conditions_work() {
        let transfer = Example {
            payload: decode_hex(include_str!("../../../fixtures/system-transfer.hex")),
            fixed_accounts: names(&["systemProgram", "source", "destination"]),
            inputs: names(&["amount"]),
            row_inputs: vec![],
            batch_accounts: vec![],
            account_groups: vec![],
            labels: BTreeMap::new(),
        };
        let (mut svm, creator) = bare_svm();
        let sender = keypair(b"ballista-protocol-tests-sender-1");
        let recipient = keypair(b"ballista-protocol-tests-receiver").pubkey();
        for key in [sender.pubkey(), recipient] {
            fund(&mut svm, &key, SOL);
        }

        // Closable template: upload, verify header, close, reclaim rent.
        let before_upload = svm.get_balance(&creator.pubkey()).unwrap();
        let closable = upload(&mut svm, &creator, 1, &transfer.payload);
        let rent = svm.get_account(&closable).unwrap().lamports;
        assert!(rent > 0);
        let close_outcome = close(&mut svm, &creator, closable).unwrap();
        assert!(svm.get_account(&closable).is_none_or(|a| a.lamports == 0));
        assert!(
            svm.get_balance(&creator.pubkey()).unwrap() + close_outcome.fee + 5_000
                >= before_upload
        );

        // Immutable template: sets CAP_IMMUTABLE and refuses CloseTemplate.
        let immutable = upload_immutable(&mut svm, &creator, 2, &transfer.payload);
        let stored = svm.get_account(&immutable).unwrap();
        let parsed = TemplateAccount::parse(&stored.data).unwrap();
        assert!(parsed.header().is_immutable());
        assert_ne!(parsed.header().manifest().cap_flags() & CAP_IMMUTABLE, 0);
        let close_err = close(&mut svm, &creator, immutable).unwrap_err();
        assert_eq!(tx::ballista_error(&close_err), Some(("TemplateImmutable", 0)));

        // RunChecked passes with matching hash + satisfied capability bits.
        let checked_ok = Run::new(immutable, &transfer)
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .account("source", sender.pubkey(), true, true)
            .account("destination", recipient, true, false)
            .input_u64("amount", 1_000)
            .post_conditions(
                PostConditionBuilder::new()
                    .sol_max_debit("source", 1_000)
                    .sol_min_delta("destination", 1_000),
            )
            .build_checked(CAP_ALL_PROGRAMS_PINNED | CAP_IMMUTABLE);
        tx::send(&mut svm, &sender, &[], &[checked_ok], &[]).unwrap();
        assert_eq!(svm.get_balance(&recipient), Some(SOL + 1_000));

        // RunChecked rejects wrong payload hash and unmet capability flag.
        let wrong_hash = Run::new(immutable, &transfer)
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .account("source", sender.pubkey(), true, true)
            .account("destination", recipient, true, false)
            .input_u64("amount", 1_000)
            .build_checked_with_hash([0xff; 32], 0);
        let err = tx::send(&mut svm, &sender, &[], &[wrong_hash], &[]).unwrap_err();
        assert_eq!(tx::ballista_error(&err), Some(("HashMismatch", 0)));

        let unmet_cap = Run::new(immutable, &transfer)
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .account("source", sender.pubkey(), true, true)
            .account("destination", recipient, true, false)
            .input_u64("amount", 1_000)
            .build_checked(CAP_ZERO_CPI);
        let err = tx::send(&mut svm, &sender, &[], &[unmet_cap], &[]).unwrap_err();
        assert_eq!(tx::ballista_error(&err), Some(("CapabilityMismatch", 0)));

        // Post-condition trailer rolls back the transfer when violated.
        let bad_post = Run::new(immutable, &transfer)
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .account("source", sender.pubkey(), true, true)
            .account("destination", recipient, true, false)
            .input_u64("amount", 1_000)
            .post_conditions(PostConditionBuilder::new().sol_max_debit("source", 999))
            .build();
        let err = tx::send(&mut svm, &sender, &[], &[bad_post], &[]).unwrap_err();
        assert_eq!(tx::ballista_error(&err), Some(("PostConditionFailed", 0)));
        assert_eq!(svm.get_balance(&recipient), Some(SOL + 1_000));

        // RunInline executes with 0 template rent and enforces its post-condition trailer.
        let inline_ix = Run::inline(&transfer)
            .account("systemProgram", SYSTEM_PROGRAM_ID, false, false)
            .account("source", sender.pubkey(), true, true)
            .account("destination", recipient, true, false)
            .input_u64("amount", 2_500)
            .post_conditions(PostConditionBuilder::new().sol_min_delta("destination", 2_500))
            .build_inline();
        tx::send(&mut svm, &sender, &[], &[inline_ix], &[]).unwrap();
        assert_eq!(svm.get_balance(&recipient), Some(SOL + 3_500));
    }
}
