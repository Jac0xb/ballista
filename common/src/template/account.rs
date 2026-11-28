//! `TemplateAccountHeader` v3 (128 bytes) and embedded 48-byte `CapabilityManifest`.

use core::{fmt, mem::size_of};

use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout, Unaligned};

use super::{ProgramView, TemplateError, MAX_TEMPLATE_PAYLOAD_LEN, MAX_WORST_CASE_VM_CU};

pub const TEMPLATE_ACCOUNT_DISCRIMINATOR: u8 = 1;
pub const TEMPLATE_ACCOUNT_VERSION: u8 = 3;
pub const TEMPLATE_STATE_UPLOADING: u8 = 0;
pub const TEMPLATE_STATE_FINALIZED: u8 = 1;

/// Template creation flag bit 0: template cannot be closed once finalized.
pub const TEMPLATE_FLAG_IMMUTABLE: u8 = 1 << 0;
pub const TEMPLATE_FLAGS_MASK: u8 = TEMPLATE_FLAG_IMMUTABLE;

// Positive safety capability flags (bits 0..=12), suitable for `RunChecked.required_cap_flags`.
pub const CAP_ALL_PROGRAMS_PINNED: u32 = 1 << 0;
pub const CAP_ALL_READS_PINNED: u32 = 1 << 1;
pub const CAP_ALL_READS_DISCRIMINATED: u32 = 1 << 2;
pub const CAP_NO_SELF_REENTRY: u32 = 1 << 3;
pub const CAP_NO_CLOCK_BRANCH: u32 = 1 << 4;
pub const CAP_NO_CLOCK: u32 = 1 << 5;
pub const CAP_NO_UNSCANNED_GROUPS: u32 = 1 << 6;
pub const CAP_NO_SIGNER_DELEGATION: u32 = 1 << 7;
pub const CAP_NO_DYNAMIC_WRITABLE: u32 = 1 << 8;
pub const CAP_STRICT_READONLY_COMPLETE: u32 = 1 << 9;
pub const CAP_ZERO_CPI: u32 = 1 << 10;
pub const CAP_IMMUTABLE: u32 = 1 << 11;
pub const CAP_VAULT_ELIGIBLE: u32 = 1 << 12;

/// The 6 mandatory safety capability bits required for `CAP_VAULT_ELIGIBLE` (`0x085B`).
pub const CAP_VAULT_ELIGIBLE_REQUIREMENTS: u32 = CAP_IMMUTABLE
    | CAP_ALL_PROGRAMS_PINNED
    | CAP_ALL_READS_PINNED
    | CAP_NO_SELF_REENTRY
    | CAP_NO_CLOCK_BRANCH
    | CAP_NO_UNSCANNED_GROUPS;
const _: () = assert!(CAP_VAULT_ELIGIBLE_REQUIREMENTS == 0x085B);

// Informational effect presence flags (bits 16..=26).
pub const CAP_FORWARDS_UNSCANNED_GROUP: u32 = 1 << 16;
pub const CAP_DELEGATES_SIGNER_TO_CPI: u32 = 1 << 17;
pub const CAP_USES_INTROSPECTION: u32 = 1 << 18;
pub const CAP_USES_CLOCK: u32 = 1 << 19;
pub const CAP_USES_EMIT: u32 = 1 << 20;
pub const CAP_USES_RETURN_DATA: u32 = 1 << 21;
pub const CAP_HAS_BATCH: u32 = 1 << 22;
pub const CAP_HAS_GROUPS: u32 = 1 << 23;
pub const CAP_USES_VAULT_SIGNING: u32 = 1 << 24;
pub const CAP_USES_GRANT_STATE: u32 = 1 << 25;
pub const CAP_USES_DUTCH_BOUNTY: u32 = 1 << 26;

pub const CAP_SAFETY_MASK: u32 = 0x0000_1FFF;
pub const CAP_EFFECT_MASK: u32 = 0x07FF_0000;
pub const CAP_FLAGS_MASK: u32 = CAP_SAFETY_MASK | CAP_EFFECT_MASK;
pub const CAP_VAULT_FEATURE_MASK: u32 =
    CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE | CAP_USES_DUTCH_BOUNTY;

/// `PolicyVault` PDA prefix seed (`["vault", owner, policy_template, salt_le, vault_bump]`).
pub const VAULT_SEED: &[u8] = b"vault";
/// `GrantAccount` PDA prefix seed (`["grant", vault_pda, grant_id_le, grant_bump]`).
pub const GRANT_SEED: &[u8] = b"grant";
pub const GRANT_ACCOUNT_DISCRIMINATOR: u8 = 2;
pub const GRANT_ACCOUNT_VERSION: u8 = 1;
/// Maximum inline mutable policy state bytes stored immediately after [`GrantAccountHeader`].
pub const MAX_GRANT_STATE_LEN: usize = 128;
/// Maximum `bound_params` bytes accepted by `RunAsGrant`.
pub const MAX_BOUND_PARAMS_BYTES: usize = 1_024;
/// Canonical `SHA-256(b"")` used as `bound_params_hash` when a grant has no bound parameters.
pub const EMPTY_BOUND_PARAMS_HASH: [u8; 32] = [
    0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24,
    0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55,
];

/// Grant flag bit 0: auto-close `grant_pda` and refund rent to `owner` when `runs_used == max_runs`.
pub const GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST: u8 = 1 << 0;
/// Grant flag bit 1: any caller may execute `RunAsGrant`; requires `delegate == [0u8; 32]`.
pub const GRANT_FLAG_PUBLIC_DELEGATE: u8 = 1 << 1;
/// Grant flag bit 2: grant permanently revoked; forbidden at `CreateGrant`, set only by `RevokeGrant`.
pub const GRANT_FLAG_REVOKED: u8 = 1 << 2;
/// Legal flag bits on `CreateGrant`.
pub const GRANT_CREATE_FLAGS_MASK: u8 =
    GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST | GRANT_FLAG_PUBLIC_DELEGATE;
/// Legal flag bits in a stored [`GrantAccountHeader`].
pub const GRANT_FLAGS_MASK: u8 = GRANT_CREATE_FLAGS_MASK | GRANT_FLAG_REVOKED;

/// `BEV2` byte 5 origin tags (`0 = Stored`, `1 = Inline`, `2 = Grant`).
pub const RUN_EVENT_ORIGIN_STORED: u8 = 0;
pub const RUN_EVENT_ORIGIN_INLINE: u8 = 1;
pub const RUN_EVENT_ORIGIN_GRANT: u8 = 2;
/// Byte length of `OP_EMIT` slice 0 under `RunAsGrant` (`template[32] || grant_pda[32]`).
pub const GRANT_EMIT_ORIGIN_LEN: usize = 64;

/// Domain tag prefixed to sorted unique pinned CPI program IDs when hashing `callee_set_hash`.
pub const CALLEE_SET_HASH_DOMAIN: &[u8] = b"BVM2_CALLEES";

/// `FeeConfig` PDA prefix seed (`["fee_config", bump]`).
pub const FEE_CONFIG_SEED: &[u8] = b"fee_config";
pub const FEE_CONFIG_ACCOUNT_DISCRIMINATOR: u8 = 3;
pub const FEE_CONFIG_ACCOUNT_VERSION: u8 = 1;
/// Legal stored flag bits in [`FeeConfigHeader`] (v1 defines none; must be `0`).
pub const FEE_CONFIG_FLAGS_MASK: u8 = 0;

/// Recommended mainnet default template creation fee (0.01 SOL).
pub const DEFAULT_TEMPLATE_FEE_LAMPORTS: u64 = 10_000_000;
/// Recommended mainnet default grant creation fee (0.002 SOL).
pub const DEFAULT_GRANT_FEE_LAMPORTS: u64 = 2_000_000;
/// Hard protocol ceiling for `template_fee_lamports` (0.1 SOL). Cannot be exceeded even by authority.
pub const MAX_TEMPLATE_FEE_LAMPORTS: u64 = 100_000_000;
/// Hard protocol ceiling for `grant_fee_lamports` (0.02 SOL). Cannot be exceeded even by authority.
pub const MAX_GRANT_FEE_LAMPORTS: u64 = 20_000_000;

/// BPF Loader Upgradeable v3 `UpgradeableLoaderState::ProgramData` metadata header length:
/// `disc: u32 LE (4)` + `slot: u64 LE (8)` + `option_tag: u8 (1)` + `upgrade_authority: [u8; 32] (32)`.
pub const PROGRAM_DATA_HEADER_LEN: usize = 45;
pub const UPGRADEABLE_LOADER_STATE_PROGRAM_DATA: u32 = 3;

/// Deterministic 48-byte security & resource manifest embedded at bytes `80..128` of
/// [`TemplateAccountHeader`].
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct CapabilityManifest {
    pub cap_flags_le: [u8; 4],
    pub worst_case_vm_cu_le: [u8; 4],
    pub max_expanded_cpis: u8,
    pub max_cpi_accounts: u8,
    pub max_signer_slots: u8,
    pub max_writable_slots: u8,
    pub pinned_callee_count: u8,
    pub reserved: u8,
    pub max_cpi_data_len_le: [u8; 2],
    pub callee_set_hash: [u8; 32],
}

pub const CAPABILITY_MANIFEST_LEN: usize = size_of::<CapabilityManifest>();
const _: () = assert!(CAPABILITY_MANIFEST_LEN == 48);

impl CapabilityManifest {
    pub const ZERO: Self = Self {
        cap_flags_le: [0; 4],
        worst_case_vm_cu_le: [0; 4],
        max_expanded_cpis: 0,
        max_cpi_accounts: 0,
        max_signer_slots: 0,
        max_writable_slots: 0,
        pinned_callee_count: 0,
        reserved: 0,
        max_cpi_data_len_le: [0; 2],
        callee_set_hash: [0; 32],
    };

    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        cap_flags: u32,
        worst_case_vm_cu: u32,
        max_expanded_cpis: u8,
        max_cpi_accounts: u8,
        max_signer_slots: u8,
        max_writable_slots: u8,
        pinned_callee_count: u8,
        max_cpi_data_len: u16,
        callee_set_hash: [u8; 32],
    ) -> Self {
        Self {
            cap_flags_le: cap_flags.to_le_bytes(),
            worst_case_vm_cu_le: worst_case_vm_cu.to_le_bytes(),
            max_expanded_cpis,
            max_cpi_accounts,
            max_signer_slots,
            max_writable_slots,
            pinned_callee_count,
            reserved: 0,
            max_cpi_data_len_le: max_cpi_data_len.to_le_bytes(),
            callee_set_hash,
        }
    }

    pub const fn cap_flags(&self) -> u32 {
        u32::from_le_bytes(self.cap_flags_le)
    }

    pub const fn worst_case_vm_cu(&self) -> u32 {
        u32::from_le_bytes(self.worst_case_vm_cu_le)
    }

    pub const fn max_cpi_data_len(&self) -> u16 {
        u16::from_le_bytes(self.max_cpi_data_len_le)
    }

    pub fn as_bytes(&self) -> &[u8] {
        IntoBytes::as_bytes(self)
    }
}

/// 128-byte v3 header prefixed to every on-chain template PDA account.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct TemplateAccountHeader {
    discriminator: u8,
    version: u8,
    state: u8,
    bump: u8,
    flags: u8,
    reserved0: [u8; 1],
    template_id_le: [u8; 2],
    creator: [u8; 32],
    payload_len_le: [u8; 4],
    written_len_le: [u8; 4],
    payload_hash: [u8; 32],
    manifest: CapabilityManifest,
}

pub const TEMPLATE_ACCOUNT_HEADER_LEN: usize = size_of::<TemplateAccountHeader>();
const _: () = assert!(TEMPLATE_ACCOUNT_HEADER_LEN == 128);

impl TemplateAccountHeader {
    pub fn new_uploading(
        creator: [u8; 32],
        template_id: u16,
        bump: u8,
        flags: u8,
        payload_len: usize,
        payload_hash: [u8; 32],
    ) -> Result<Self, TemplateAccountError> {
        if flags & !TEMPLATE_FLAGS_MASK != 0 {
            return Err(TemplateAccountError::InvalidFlags(flags));
        }
        if payload_len == 0 || payload_len > MAX_TEMPLATE_PAYLOAD_LEN {
            return Err(TemplateAccountError::InvalidPayloadLength(payload_len));
        }

        Ok(Self {
            discriminator: TEMPLATE_ACCOUNT_DISCRIMINATOR,
            version: TEMPLATE_ACCOUNT_VERSION,
            state: TEMPLATE_STATE_UPLOADING,
            bump,
            flags,
            reserved0: [0; 1],
            template_id_le: template_id.to_le_bytes(),
            creator,
            payload_len_le: (payload_len as u32).to_le_bytes(),
            written_len_le: 0u32.to_le_bytes(),
            payload_hash,
            manifest: CapabilityManifest::ZERO,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_finalized(
        creator: [u8; 32],
        template_id: u16,
        bump: u8,
        flags: u8,
        payload_len: usize,
        payload_hash: [u8; 32],
        manifest: CapabilityManifest,
    ) -> Result<Self, TemplateAccountError> {
        let mut header = Self::new_uploading(
            creator,
            template_id,
            bump,
            flags,
            payload_len,
            payload_hash,
        )?;
        header.set_written_len(payload_len)?;
        header.finalize(manifest)?;
        Ok(header)
    }

    pub const fn discriminator(&self) -> u8 {
        self.discriminator
    }

    pub const fn version(&self) -> u8 {
        self.version
    }

    pub const fn state(&self) -> u8 {
        self.state
    }

    pub const fn bump(&self) -> u8 {
        self.bump
    }

    pub const fn flags(&self) -> u8 {
        self.flags
    }

    pub const fn is_immutable(&self) -> bool {
        (self.flags & TEMPLATE_FLAG_IMMUTABLE) != 0
    }

    pub const fn is_finalized(&self) -> bool {
        self.state == TEMPLATE_STATE_FINALIZED
    }

    pub const fn creator(&self) -> &[u8; 32] {
        &self.creator
    }

    pub const fn template_id(&self) -> u16 {
        u16::from_le_bytes(self.template_id_le)
    }

    pub const fn payload_len(&self) -> usize {
        u32::from_le_bytes(self.payload_len_le) as usize
    }

    pub const fn written_len(&self) -> usize {
        u32::from_le_bytes(self.written_len_le) as usize
    }

    pub const fn payload_hash(&self) -> &[u8; 32] {
        &self.payload_hash
    }

    pub const fn manifest(&self) -> &CapabilityManifest {
        &self.manifest
    }

    pub fn set_written_len(&mut self, written_len: usize) -> Result<(), TemplateAccountError> {
        if written_len > self.payload_len() {
            return Err(TemplateAccountError::InvalidWrittenLength {
                written: written_len,
                payload: self.payload_len(),
            });
        }
        self.written_len_le = (written_len as u32).to_le_bytes();
        Ok(())
    }

    pub fn finalize(&mut self, manifest: CapabilityManifest) -> Result<(), TemplateAccountError> {
        if self.written_len() != self.payload_len() {
            return Err(TemplateAccountError::InvalidWrittenLength {
                written: self.written_len(),
                payload: self.payload_len(),
            });
        }
        if manifest.reserved != 0
            || manifest.cap_flags() & !CAP_FLAGS_MASK != 0
            || manifest.worst_case_vm_cu() > MAX_WORST_CASE_VM_CU
            || ((manifest.cap_flags() & CAP_IMMUTABLE) != 0) != self.is_immutable()
        {
            return Err(TemplateAccountError::InvalidManifest);
        }
        self.manifest = manifest;
        self.state = TEMPLATE_STATE_FINALIZED;
        Ok(())
    }

    pub fn as_bytes(&self) -> &[u8] {
        IntoBytes::as_bytes(self)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TemplateAccount<'data> {
    header: &'data TemplateAccountHeader,
    payload: &'data [u8],
}

impl<'data> TemplateAccount<'data> {
    pub fn parse(data: &'data [u8]) -> Result<Self, TemplateAccountError> {
        let (header, payload) = TemplateAccountHeader::ref_from_prefix(data)
            .map_err(|_| TemplateAccountError::AccountTooShort(data.len()))?;

        if header.discriminator != TEMPLATE_ACCOUNT_DISCRIMINATOR {
            return Err(TemplateAccountError::InvalidDiscriminator(
                header.discriminator,
            ));
        }
        if header.version != TEMPLATE_ACCOUNT_VERSION {
            return Err(TemplateAccountError::UnsupportedVersion(header.version));
        }
        if header.flags & !TEMPLATE_FLAGS_MASK != 0 {
            return Err(TemplateAccountError::InvalidFlags(header.flags));
        }
        if header.reserved0 != [0; 1] {
            return Err(TemplateAccountError::InvalidReservedBytes);
        }
        if !matches!(
            header.state,
            TEMPLATE_STATE_UPLOADING | TEMPLATE_STATE_FINALIZED
        ) {
            return Err(TemplateAccountError::InvalidState(header.state));
        }

        let payload_len = header.payload_len();
        if payload_len == 0 || payload_len > MAX_TEMPLATE_PAYLOAD_LEN {
            return Err(TemplateAccountError::InvalidPayloadLength(payload_len));
        }
        if payload.len() != payload_len {
            return Err(TemplateAccountError::PayloadLengthMismatch {
                declared: payload_len,
                actual: payload.len(),
            });
        }
        if header.written_len() > payload_len {
            return Err(TemplateAccountError::InvalidWrittenLength {
                written: header.written_len(),
                payload: payload_len,
            });
        }
        if header.is_finalized() {
            if header.written_len() != payload_len {
                return Err(TemplateAccountError::InvalidWrittenLength {
                    written: header.written_len(),
                    payload: payload_len,
                });
            }
            if header.manifest.reserved != 0
                || header.manifest.cap_flags() & !CAP_FLAGS_MASK != 0
                || header.manifest.worst_case_vm_cu() > MAX_WORST_CASE_VM_CU
                || ((header.manifest.cap_flags() & CAP_IMMUTABLE) != 0) != header.is_immutable()
            {
                return Err(TemplateAccountError::InvalidManifest);
            }
        } else if header.manifest != CapabilityManifest::ZERO {
            return Err(TemplateAccountError::InvalidManifest);
        }

        Ok(Self { header, payload })
    }

    pub const fn header(&self) -> &'data TemplateAccountHeader {
        self.header
    }

    pub const fn payload(&self) -> &'data [u8] {
        self.payload
    }

    pub fn finalized_program(&self) -> Result<ProgramView<'data>, TemplateAccountError> {
        if !self.header.is_finalized() {
            return Err(TemplateAccountError::NotFinalized);
        }
        ProgramView::parse(self.payload).map_err(TemplateAccountError::InvalidProgram)
    }

    /// Fast-path O(1) header + section-offset reader for a finalized program-owned template
    /// account. Returns `None` if the discriminator, version, state, or section bounds fail,
    /// allowing the caller to fall back to [`TemplateAccount::parse`] for exact error reporting.
    #[inline(always)]
    pub fn finalized_unchecked(
        data: &'data [u8],
    ) -> Option<(&'data TemplateAccountHeader, ProgramView<'data>)> {
        let (header, payload) = TemplateAccountHeader::ref_from_prefix(data).ok()?;
        if header.discriminator != TEMPLATE_ACCOUNT_DISCRIMINATOR
            || header.version != TEMPLATE_ACCOUNT_VERSION
            || header.state != TEMPLATE_STATE_FINALIZED
        {
            return None;
        }
        let program = ProgramView::parse_finalized(payload)?;
        Some((header, program))
    }

    /// Fast-path program-only variant of [`Self::finalized_unchecked`].
    #[inline(always)]
    pub fn finalized_program_unchecked(data: &'data [u8]) -> Option<ProgramView<'data>> {
        Self::finalized_unchecked(data).map(|(_, program)| program)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TemplateAccountError {
    AccountTooShort(usize),
    InvalidDiscriminator(u8),
    UnsupportedVersion(u8),
    InvalidState(u8),
    InvalidFlags(u8),
    InvalidReservedBytes,
    InvalidPayloadLength(usize),
    PayloadLengthMismatch { declared: usize, actual: usize },
    InvalidWrittenLength { written: usize, payload: usize },
    InvalidManifest,
    NotFinalized,
    InvalidProgram(TemplateError),
}

impl fmt::Display for TemplateAccountError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl core::error::Error for TemplateAccountError {}

pub fn split_template_account_mut(
    data: &mut [u8],
) -> Result<(&mut TemplateAccountHeader, &mut [u8]), TemplateAccountError> {
    let data_len = data.len();
    let (header, payload) = TemplateAccountHeader::mut_from_prefix(data)
        .map_err(|_| TemplateAccountError::AccountTooShort(data_len))?;
    if header.discriminator != TEMPLATE_ACCOUNT_DISCRIMINATOR {
        return Err(TemplateAccountError::InvalidDiscriminator(
            header.discriminator,
        ));
    }
    if header.version != TEMPLATE_ACCOUNT_VERSION {
        return Err(TemplateAccountError::UnsupportedVersion(header.version));
    }
    if header.flags & !TEMPLATE_FLAGS_MASK != 0 {
        return Err(TemplateAccountError::InvalidFlags(header.flags));
    }
    if header.reserved0 != [0; 1] {
        return Err(TemplateAccountError::InvalidReservedBytes);
    }
    if payload.len() != header.payload_len() {
        return Err(TemplateAccountError::PayloadLengthMismatch {
            declared: header.payload_len(),
            actual: payload.len(),
        });
    }
    Ok((header, payload))
}

/// 200-byte zero-copy, 8-byte-aligned v1 header prefixed to every on-chain `GrantAccount` PDA.
///
/// Followed immediately by `state: [u8; state_len]` (`0..=128` bytes, 8-byte aligned start).
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct GrantAccountHeader {
    discriminator: u8,
    version: u8,
    bump: u8,
    vault_bump: u8,
    flags: u8,
    state_len: u8,
    salt_le: [u8; 2],
    grant_id_le: [u8; 2],
    reserved0: [u8; 6],
    owner: [u8; 32],
    policy_template: [u8; 32],
    template_payload_hash: [u8; 32],
    delegate: [u8; 32],
    bound_params_hash: [u8; 32],
    max_runs_le: [u8; 4],
    runs_used_le: [u8; 4],
    expiry_ts_le: [u8; 8],
    ready_slot_le: [u8; 8],
}

pub const GRANT_ACCOUNT_HEADER_LEN: usize = size_of::<GrantAccountHeader>();
const _: () = assert!(GRANT_ACCOUNT_HEADER_LEN == 200);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, discriminator) == 0);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, version) == 1);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, bump) == 2);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, vault_bump) == 3);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, flags) == 4);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, state_len) == 5);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, salt_le) == 6);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, grant_id_le) == 8);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, reserved0) == 10);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, owner) == 16);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, policy_template) == 48);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, template_payload_hash) == 80);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, delegate) == 112);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, bound_params_hash) == 144);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, max_runs_le) == 176);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, runs_used_le) == 180);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, expiry_ts_le) == 184);
const _: () = assert!(core::mem::offset_of!(GrantAccountHeader, ready_slot_le) == 192);

impl GrantAccountHeader {
    /// Constructs a canonical new `GrantAccountHeader` with `runs_used = 0`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        bump: u8,
        vault_bump: u8,
        flags: u8,
        state_len: u8,
        salt: u16,
        grant_id: u16,
        owner: [u8; 32],
        policy_template: [u8; 32],
        template_payload_hash: [u8; 32],
        delegate: [u8; 32],
        bound_params_hash: [u8; 32],
        max_runs: u32,
        expiry_ts: i64,
        ready_slot: u64,
    ) -> Result<Self, GrantAccountError> {
        if flags & !GRANT_CREATE_FLAGS_MASK != 0 {
            return Err(GrantAccountError::InvalidFlags(flags));
        }
        if (state_len as usize) > MAX_GRANT_STATE_LEN {
            return Err(GrantAccountError::InvalidStateLength(state_len as usize));
        }
        if expiry_ts < 0 {
            return Err(GrantAccountError::InvalidExpiryTs(expiry_ts));
        }
        if (flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) != 0 && max_runs == 0 {
            return Err(GrantAccountError::InvalidAutoClose);
        }
        let is_public = (flags & GRANT_FLAG_PUBLIC_DELEGATE) != 0;
        if is_public != (delegate == [0u8; 32]) {
            return Err(GrantAccountError::InvalidDelegateConfig);
        }
        Ok(Self {
            discriminator: GRANT_ACCOUNT_DISCRIMINATOR,
            version: GRANT_ACCOUNT_VERSION,
            bump,
            vault_bump,
            flags,
            state_len,
            salt_le: salt.to_le_bytes(),
            grant_id_le: grant_id.to_le_bytes(),
            reserved0: [0; 6],
            owner,
            policy_template,
            template_payload_hash,
            delegate,
            bound_params_hash,
            max_runs_le: max_runs.to_le_bytes(),
            runs_used_le: 0u32.to_le_bytes(),
            expiry_ts_le: expiry_ts.to_le_bytes(),
            ready_slot_le: ready_slot.to_le_bytes(),
        })
    }

    pub const fn account_len(state_len: usize) -> usize {
        GRANT_ACCOUNT_HEADER_LEN + state_len
    }

    pub const fn discriminator(&self) -> u8 {
        self.discriminator
    }

    pub const fn version(&self) -> u8 {
        self.version
    }

    pub const fn bump(&self) -> u8 {
        self.bump
    }

    pub const fn vault_bump(&self) -> u8 {
        self.vault_bump
    }

    pub const fn flags(&self) -> u8 {
        self.flags
    }

    pub const fn auto_close_on_exhaust(&self) -> bool {
        (self.flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) != 0
    }

    pub const fn is_public_delegate(&self) -> bool {
        (self.flags & GRANT_FLAG_PUBLIC_DELEGATE) != 0
    }

    pub const fn is_revoked(&self) -> bool {
        (self.flags & GRANT_FLAG_REVOKED) != 0
    }

    pub const fn state_len(&self) -> usize {
        self.state_len as usize
    }

    pub const fn salt(&self) -> u16 {
        u16::from_le_bytes(self.salt_le)
    }

    pub const fn grant_id(&self) -> u16 {
        u16::from_le_bytes(self.grant_id_le)
    }

    pub const fn owner(&self) -> &[u8; 32] {
        &self.owner
    }

    pub const fn policy_template(&self) -> &[u8; 32] {
        &self.policy_template
    }

    pub const fn template_payload_hash(&self) -> &[u8; 32] {
        &self.template_payload_hash
    }

    pub const fn delegate(&self) -> &[u8; 32] {
        &self.delegate
    }

    pub const fn bound_params_hash(&self) -> &[u8; 32] {
        &self.bound_params_hash
    }

    pub const fn max_runs(&self) -> u32 {
        u32::from_le_bytes(self.max_runs_le)
    }

    pub const fn runs_used(&self) -> u32 {
        u32::from_le_bytes(self.runs_used_le)
    }

    pub const fn expiry_ts(&self) -> i64 {
        i64::from_le_bytes(self.expiry_ts_le)
    }

    pub const fn ready_slot(&self) -> u64 {
        u64::from_le_bytes(self.ready_slot_le)
    }

    /// Idempotently marks the grant permanently revoked (`GRANT_FLAG_REVOKED`).
    pub fn revoke(&mut self) {
        self.flags |= GRANT_FLAG_REVOKED;
    }

    /// Updates `runs_used` (callers authorize the increment via `kernel::authorize_grant_run`).
    pub fn set_runs_used(&mut self, runs_used: u32) {
        self.runs_used_le = runs_used.to_le_bytes();
    }

    pub fn as_bytes(&self) -> &[u8] {
        IntoBytes::as_bytes(self)
    }
}

fn validate_grant_header(
    header: &GrantAccountHeader,
    state_bytes_len: usize,
) -> Result<(), GrantAccountError> {
    if header.discriminator != GRANT_ACCOUNT_DISCRIMINATOR {
        return Err(GrantAccountError::InvalidDiscriminator(header.discriminator));
    }
    if header.version != GRANT_ACCOUNT_VERSION {
        return Err(GrantAccountError::UnsupportedVersion(header.version));
    }
    if header.flags & !GRANT_FLAGS_MASK != 0 {
        return Err(GrantAccountError::InvalidFlags(header.flags));
    }
    if header.reserved0 != [0; 6] {
        return Err(GrantAccountError::InvalidReservedBytes);
    }
    let state_len = header.state_len();
    if state_len > MAX_GRANT_STATE_LEN {
        return Err(GrantAccountError::InvalidStateLength(state_len));
    }
    if state_bytes_len != state_len {
        return Err(GrantAccountError::StateLengthMismatch {
            declared: state_len,
            actual: state_bytes_len,
        });
    }
    if header.expiry_ts() < 0 {
        return Err(GrantAccountError::InvalidExpiryTs(header.expiry_ts()));
    }
    if header.auto_close_on_exhaust() && header.max_runs() == 0 {
        return Err(GrantAccountError::InvalidAutoClose);
    }
    if header.is_public_delegate() != (header.delegate == [0u8; 32]) {
        return Err(GrantAccountError::InvalidDelegateConfig);
    }
    if header.max_runs() > 0 && header.runs_used() > header.max_runs() {
        return Err(GrantAccountError::InvalidRunsUsed {
            runs_used: header.runs_used(),
            max_runs: header.max_runs(),
        });
    }
    Ok(())
}

/// Zero-copy validated view over an on-chain `GrantAccount` PDA.
#[derive(Clone, Copy, Debug)]
pub struct GrantAccount<'data> {
    header: &'data GrantAccountHeader,
    state: &'data [u8],
}

impl<'data> GrantAccount<'data> {
    pub fn parse(data: &'data [u8]) -> Result<Self, GrantAccountError> {
        let (header, state) = GrantAccountHeader::ref_from_prefix(data)
            .map_err(|_| GrantAccountError::AccountTooShort(data.len()))?;
        validate_grant_header(header, state.len())?;
        Ok(Self { header, state })
    }

    pub const fn header(&self) -> &'data GrantAccountHeader {
        self.header
    }

    pub const fn state(&self) -> &'data [u8] {
        self.state
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrantAccountError {
    AccountTooShort(usize),
    InvalidDiscriminator(u8),
    UnsupportedVersion(u8),
    InvalidFlags(u8),
    InvalidReservedBytes,
    InvalidStateLength(usize),
    StateLengthMismatch { declared: usize, actual: usize },
    InvalidExpiryTs(i64),
    InvalidAutoClose,
    InvalidDelegateConfig,
    InvalidRunsUsed { runs_used: u32, max_runs: u32 },
}

impl fmt::Display for GrantAccountError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl core::error::Error for GrantAccountError {}

/// Splits and strictly validates a mutable `GrantAccount` byte slice into `(header, state)`.
pub fn split_grant_account_mut(
    data: &mut [u8],
) -> Result<(&mut GrantAccountHeader, &mut [u8]), GrantAccountError> {
    let data_len = data.len();
    let (header, state) = GrantAccountHeader::mut_from_prefix(data)
        .map_err(|_| GrantAccountError::AccountTooShort(data_len))?;
    validate_grant_header(header, state.len())?;
    Ok((header, state))
}

/// 88-byte zero-copy, 8-byte-aligned v1 layout of the singleton `FeeConfig` PDA account.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct FeeConfigHeader {
    discriminator: u8,
    version: u8,
    bump: u8,
    flags: u8,
    reserved0: [u8; 4],
    authority: [u8; 32],
    treasury: [u8; 32],
    template_fee_lamports_le: [u8; 8],
    grant_fee_lamports_le: [u8; 8],
}

pub const FEE_CONFIG_ACCOUNT_LEN: usize = size_of::<FeeConfigHeader>();
const _: () = assert!(FEE_CONFIG_ACCOUNT_LEN == 88);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, discriminator) == 0);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, version) == 1);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, bump) == 2);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, flags) == 3);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, reserved0) == 4);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, authority) == 8);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, treasury) == 40);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, template_fee_lamports_le) == 72);
const _: () = assert!(core::mem::offset_of!(FeeConfigHeader, grant_fee_lamports_le) == 80);

impl FeeConfigHeader {
    /// Constructs a canonical v1 [`FeeConfigHeader`].
    pub fn new(
        bump: u8,
        authority: [u8; 32],
        treasury: [u8; 32],
        template_fee_lamports: u64,
        grant_fee_lamports: u64,
    ) -> Result<Self, FeeConfigAccountError> {
        if treasury == [0u8; 32] {
            return Err(FeeConfigAccountError::InvalidTreasury);
        }
        if template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS
            || grant_fee_lamports > MAX_GRANT_FEE_LAMPORTS
        {
            return Err(FeeConfigAccountError::FeeExceedsCap);
        }
        Ok(Self {
            discriminator: FEE_CONFIG_ACCOUNT_DISCRIMINATOR,
            version: FEE_CONFIG_ACCOUNT_VERSION,
            bump,
            flags: 0,
            reserved0: [0; 4],
            authority,
            treasury,
            template_fee_lamports_le: template_fee_lamports.to_le_bytes(),
            grant_fee_lamports_le: grant_fee_lamports.to_le_bytes(),
        })
    }

    pub const fn discriminator(&self) -> u8 {
        self.discriminator
    }

    pub const fn version(&self) -> u8 {
        self.version
    }

    pub const fn bump(&self) -> u8 {
        self.bump
    }

    pub const fn flags(&self) -> u8 {
        self.flags
    }

    pub const fn authority(&self) -> &[u8; 32] {
        &self.authority
    }

    pub const fn is_frozen(&self) -> bool {
        let mut i = 0;
        while i < 32 {
            if self.authority[i] != 0 {
                return false;
            }
            i += 1;
        }
        true
    }

    pub const fn treasury(&self) -> &[u8; 32] {
        &self.treasury
    }

    pub const fn template_fee_lamports(&self) -> u64 {
        u64::from_le_bytes(self.template_fee_lamports_le)
    }

    pub const fn grant_fee_lamports(&self) -> u64 {
        u64::from_le_bytes(self.grant_fee_lamports_le)
    }

    /// Updates mutable config fields in place (callers authorize first via
    /// `kernel::authorize_update_fee_config`).
    pub fn update(
        &mut self,
        authority: [u8; 32],
        treasury: [u8; 32],
        template_fee_lamports: u64,
        grant_fee_lamports: u64,
    ) {
        self.authority = authority;
        self.treasury = treasury;
        self.template_fee_lamports_le = template_fee_lamports.to_le_bytes();
        self.grant_fee_lamports_le = grant_fee_lamports.to_le_bytes();
    }

    pub fn as_bytes(&self) -> &[u8] {
        IntoBytes::as_bytes(self)
    }
}

fn validate_fee_config_header(header: &FeeConfigHeader) -> Result<(), FeeConfigAccountError> {
    if header.discriminator != FEE_CONFIG_ACCOUNT_DISCRIMINATOR {
        return Err(FeeConfigAccountError::InvalidDiscriminator(
            header.discriminator,
        ));
    }
    if header.version != FEE_CONFIG_ACCOUNT_VERSION {
        return Err(FeeConfigAccountError::UnsupportedVersion(header.version));
    }
    if header.flags & !FEE_CONFIG_FLAGS_MASK != 0 {
        return Err(FeeConfigAccountError::InvalidFlags(header.flags));
    }
    if header.reserved0 != [0u8; 4] {
        return Err(FeeConfigAccountError::InvalidReservedBytes);
    }
    if header.treasury == [0u8; 32] {
        return Err(FeeConfigAccountError::InvalidTreasury);
    }
    if header.template_fee_lamports() > MAX_TEMPLATE_FEE_LAMPORTS
        || header.grant_fee_lamports() > MAX_GRANT_FEE_LAMPORTS
    {
        return Err(FeeConfigAccountError::FeeExceedsCap);
    }
    Ok(())
}

/// Zero-copy validated view over an on-chain `FeeConfig` PDA account.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeeConfigAccount<'data> {
    header: &'data FeeConfigHeader,
}

impl<'data> FeeConfigAccount<'data> {
    pub fn parse(data: &'data [u8]) -> Result<Self, FeeConfigAccountError> {
        let (header, trailing) = FeeConfigHeader::ref_from_prefix(data)
            .map_err(|_| FeeConfigAccountError::AccountTooShort(data.len()))?;
        if !trailing.is_empty() {
            return Err(FeeConfigAccountError::AccountLengthMismatch {
                expected: FEE_CONFIG_ACCOUNT_LEN,
                actual: data.len(),
            });
        }
        validate_fee_config_header(header)?;
        Ok(Self { header })
    }

    pub const fn header(&self) -> &'data FeeConfigHeader {
        self.header
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeeConfigAccountError {
    AccountTooShort(usize),
    AccountLengthMismatch { expected: usize, actual: usize },
    InvalidDiscriminator(u8),
    UnsupportedVersion(u8),
    InvalidFlags(u8),
    InvalidReservedBytes,
    InvalidTreasury,
    FeeExceedsCap,
}

impl fmt::Display for FeeConfigAccountError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl core::error::Error for FeeConfigAccountError {}

/// Strictly validates a mutable `FeeConfig` byte slice and returns its zero-copy header.
pub fn fee_config_header_mut(
    data: &mut [u8],
) -> Result<&mut FeeConfigHeader, FeeConfigAccountError> {
    let data_len = data.len();
    let (header, trailing) = FeeConfigHeader::mut_from_prefix(data)
        .map_err(|_| FeeConfigAccountError::AccountTooShort(data_len))?;
    if !trailing.is_empty() {
        return Err(FeeConfigAccountError::AccountLengthMismatch {
            expected: FEE_CONFIG_ACCOUNT_LEN,
            actual: data_len,
        });
    }
    validate_fee_config_header(header)?;
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grant_account_header_layout_parse_and_invariants() {
        let owner = [0x11; 32];
        let tpl = [0x22; 32];
        let hash = [0x33; 32];
        let delegate = [0x44; 32];
        let mut hdr = GrantAccountHeader::new(
            251,
            252,
            GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
            16,
            0x0201,
            0x0403,
            owner,
            tpl,
            hash,
            delegate,
            EMPTY_BOUND_PARAMS_HASH,
            3,
            1_700_000_000,
            123_456,
        )
        .expect("valid grant header");

        let raw = hdr.as_bytes();
        assert_eq!(raw.len(), 200);
        assert_eq!(raw[0], GRANT_ACCOUNT_DISCRIMINATOR);
        assert_eq!(raw[1], GRANT_ACCOUNT_VERSION);
        assert_eq!(raw[2], 251);
        assert_eq!(raw[3], 252);
        assert_eq!(raw[4], GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST);
        assert_eq!(raw[5], 16);
        assert_eq!(&raw[6..8], &0x0201u16.to_le_bytes());
        assert_eq!(&raw[8..10], &0x0403u16.to_le_bytes());
        assert_eq!(&raw[10..16], &[0; 6]);
        assert_eq!(&raw[16..48], &owner);
        assert_eq!(&raw[48..80], &tpl);
        assert_eq!(&raw[80..112], &hash);
        assert_eq!(&raw[112..144], &delegate);
        assert_eq!(&raw[144..176], &EMPTY_BOUND_PARAMS_HASH);
        assert_eq!(&raw[176..180], &3u32.to_le_bytes());
        assert_eq!(&raw[180..184], &0u32.to_le_bytes());
        assert_eq!(&raw[184..192], &1_700_000_000i64.to_le_bytes());
        assert_eq!(&raw[192..200], &123_456u64.to_le_bytes());

        let mut buf = alloc::vec::Vec::with_capacity(216);
        buf.extend_from_slice(raw);
        buf.extend_from_slice(&[0xAB; 16]);

        let parsed = GrantAccount::parse(&buf).expect("parses");
        assert_eq!(parsed.header(), &hdr);
        assert_eq!(parsed.state(), &[0xAB; 16]);

        // Mutable split + revoke + runs_used update.
        {
            let (h_mut, st_mut) = split_grant_account_mut(&mut buf).expect("mut split");
            h_mut.revoke();
            h_mut.set_runs_used(3);
            st_mut[0] = 0xCD;
        }
        hdr.revoke();
        hdr.set_runs_used(3);
        let parsed2 = GrantAccount::parse(&buf).expect("parses after mut");
        assert!(parsed2.header().is_revoked());
        assert_eq!(parsed2.header().runs_used(), 3);
        assert_eq!(parsed2.state()[0], 0xCD);

        // Invariant violations rejected cleanly.
        assert_eq!(
            GrantAccount::parse(&buf[..199]).unwrap_err(),
            GrantAccountError::AccountTooShort(199)
        );
        let mut bad = buf.clone();
        bad[0] = 1;
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::InvalidDiscriminator(1)
        );
        let mut bad = buf.clone();
        bad[1] = 2;
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::UnsupportedVersion(2)
        );
        let mut bad = buf.clone();
        bad[4] = 0x08;
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::InvalidFlags(0x08)
        );
        let mut bad = buf.clone();
        bad[10] = 1;
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::InvalidReservedBytes
        );
        let mut bad = buf.clone();
        bad[5] = 129;
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::InvalidStateLength(129)
        );
        let mut bad = buf.clone();
        bad.push(0);
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::StateLengthMismatch {
                declared: 16,
                actual: 17
            }
        );
        let mut bad = buf.clone();
        bad[184..192].copy_from_slice(&(-1i64).to_le_bytes());
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::InvalidExpiryTs(-1)
        );
        let mut bad = buf.clone();
        bad[176..180].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::InvalidAutoClose
        );
        let mut bad = buf.clone();
        bad[4] |= GRANT_FLAG_PUBLIC_DELEGATE;
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::InvalidDelegateConfig
        );
        let mut bad = buf.clone();
        bad[180..184].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(
            GrantAccount::parse(&bad).unwrap_err(),
            GrantAccountError::InvalidRunsUsed {
                runs_used: 4,
                max_runs: 3
            }
        );

        // Public delegate requires zero delegate, and forbids REVOKED at creation.
        assert!(GrantAccountHeader::new(
            255,
            254,
            GRANT_FLAG_PUBLIC_DELEGATE,
            0,
            0,
            0,
            owner,
            tpl,
            hash,
            [0u8; 32],
            EMPTY_BOUND_PARAMS_HASH,
            0,
            0,
            0
        )
        .is_ok());
        assert_eq!(
            GrantAccountHeader::new(
                255,
                254,
                GRANT_FLAG_REVOKED,
                0,
                0,
                0,
                owner,
                tpl,
                hash,
                delegate,
                EMPTY_BOUND_PARAMS_HASH,
                0,
                0,
                0
            )
            .unwrap_err(),
            GrantAccountError::InvalidFlags(GRANT_FLAG_REVOKED)
        );
    }

    #[test]
    fn fee_config_header_layout_accessors_mutator_and_roundtrip() {
        let authority = [0x11; 32];
        let treasury = [0x22; 32];
        let mut hdr = FeeConfigHeader::new(
            253,
            authority,
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .expect("valid fee config header");

        assert_eq!(hdr.discriminator(), FEE_CONFIG_ACCOUNT_DISCRIMINATOR);
        assert_eq!(hdr.version(), FEE_CONFIG_ACCOUNT_VERSION);
        assert_eq!(hdr.bump(), 253);
        assert_eq!(hdr.flags(), 0);
        assert_eq!(hdr.authority(), &authority);
        assert!(!hdr.is_frozen());
        assert_eq!(hdr.treasury(), &treasury);
        assert_eq!(hdr.template_fee_lamports(), DEFAULT_TEMPLATE_FEE_LAMPORTS);
        assert_eq!(hdr.grant_fee_lamports(), DEFAULT_GRANT_FEE_LAMPORTS);

        let raw = hdr.as_bytes();
        assert_eq!(raw.len(), 88);
        assert_eq!(raw[0], 3);
        assert_eq!(raw[1], 1);
        assert_eq!(raw[2], 253);
        assert_eq!(raw[3], 0);
        assert_eq!(&raw[4..8], &[0; 4]);
        assert_eq!(&raw[8..40], &authority);
        assert_eq!(&raw[40..72], &treasury);
        assert_eq!(&raw[72..80], &DEFAULT_TEMPLATE_FEE_LAMPORTS.to_le_bytes());
        assert_eq!(&raw[80..88], &DEFAULT_GRANT_FEE_LAMPORTS.to_le_bytes());

        let mut buf = raw.to_vec();
        let parsed = FeeConfigAccount::parse(&buf).expect("parses");
        assert_eq!(parsed.header(), &hdr);

        // In-place update (including rotation to exact MAX caps and freezing authority).
        let new_treasury = [0x33; 32];
        {
            let h_mut = fee_config_header_mut(&mut buf).expect("mut parses");
            h_mut.update(
                [0u8; 32],
                new_treasury,
                MAX_TEMPLATE_FEE_LAMPORTS,
                MAX_GRANT_FEE_LAMPORTS,
            );
        }
        hdr.update(
            [0u8; 32],
            new_treasury,
            MAX_TEMPLATE_FEE_LAMPORTS,
            MAX_GRANT_FEE_LAMPORTS,
        );
        let parsed2 = FeeConfigAccount::parse(&buf).expect("parses frozen max-cap config");
        assert_eq!(parsed2.header(), &hdr);
        assert!(parsed2.header().is_frozen());
        assert_eq!(parsed2.header().authority(), &[0u8; 32]);
        assert_eq!(parsed2.header().treasury(), &new_treasury);
        assert_eq!(
            parsed2.header().template_fee_lamports(),
            MAX_TEMPLATE_FEE_LAMPORTS
        );
        assert_eq!(parsed2.header().grant_fee_lamports(), MAX_GRANT_FEE_LAMPORTS);

        // Constructor accepts genesis freeze + 0 fees + exact MAX caps, rejects invalid treasury & over-cap.
        assert!(FeeConfigHeader::new(255, [0u8; 32], treasury, 0, 0)
            .expect("genesis frozen zero fees")
            .is_frozen());
        assert!(FeeConfigHeader::new(
            1,
            authority,
            treasury,
            MAX_TEMPLATE_FEE_LAMPORTS,
            MAX_GRANT_FEE_LAMPORTS
        )
        .is_ok());
        assert_eq!(
            FeeConfigHeader::new(255, authority, [0u8; 32], 0, 0),
            Err(FeeConfigAccountError::InvalidTreasury)
        );
        assert_eq!(
            FeeConfigHeader::new(255, authority, treasury, MAX_TEMPLATE_FEE_LAMPORTS + 1, 0),
            Err(FeeConfigAccountError::FeeExceedsCap)
        );
        assert_eq!(
            FeeConfigHeader::new(255, authority, treasury, 0, MAX_GRANT_FEE_LAMPORTS + 1),
            Err(FeeConfigAccountError::FeeExceedsCap)
        );
    }

    #[test]
    fn fee_config_parse_and_mut_enforce_all_seven_invariants_identically() {
        let base = FeeConfigHeader::new(
            250,
            [0x11; 32],
            [0x22; 32],
            MAX_TEMPLATE_FEE_LAMPORTS,
            MAX_GRANT_FEE_LAMPORTS,
        )
        .unwrap()
        .as_bytes()
        .to_vec();

        let assert_both_err = |mut data: alloc::vec::Vec<u8>, expected: FeeConfigAccountError| {
            assert_eq!(FeeConfigAccount::parse(&data), Err(expected));
            assert_eq!(fee_config_header_mut(&mut data), Err(expected));
        };

        // 1. Exact length == 88 (< 88 -> AccountTooShort, > 88 -> AccountLengthMismatch).
        assert_both_err(alloc::vec![], FeeConfigAccountError::AccountTooShort(0));
        assert_both_err(
            base[..87].to_vec(),
            FeeConfigAccountError::AccountTooShort(87),
        );
        let mut too_long = base.clone();
        too_long.push(0);
        assert_both_err(
            too_long,
            FeeConfigAccountError::AccountLengthMismatch {
                expected: 88,
                actual: 89,
            },
        );
        let mut template_sized = base.clone();
        template_sized.resize(128, 0);
        assert_both_err(
            template_sized,
            FeeConfigAccountError::AccountLengthMismatch {
                expected: 88,
                actual: 128,
            },
        );

        // 2. Discriminator == 3.
        for bad_disc in [0u8, 1, 2, 4, 255] {
            let mut bad = base.clone();
            bad[0] = bad_disc;
            assert_both_err(bad, FeeConfigAccountError::InvalidDiscriminator(bad_disc));
        }

        // 3. Version == 1.
        for bad_ver in [0u8, 2, 3, 255] {
            let mut bad = base.clone();
            bad[1] = bad_ver;
            assert_both_err(bad, FeeConfigAccountError::UnsupportedVersion(bad_ver));
        }

        // 4. Flags == 0.
        for bad_flags in [0x01u8, 0x02, 0x80, 0xFF] {
            let mut bad = base.clone();
            bad[3] = bad_flags;
            assert_both_err(bad, FeeConfigAccountError::InvalidFlags(bad_flags));
        }

        // 5. reserved0 == [0; 4] (every byte individually).
        for offset in 4..8 {
            let mut bad = base.clone();
            bad[offset] = 1;
            assert_both_err(bad, FeeConfigAccountError::InvalidReservedBytes);
        }

        // 6. treasury != [0; 32].
        let mut zero_treasury = base.clone();
        zero_treasury[40..72].fill(0);
        assert_both_err(zero_treasury, FeeConfigAccountError::InvalidTreasury);

        // 7. Caps: template_fee <= MAX_TEMPLATE_FEE_LAMPORTS and grant_fee <= MAX_GRANT_FEE_LAMPORTS.
        for over_tpl in [MAX_TEMPLATE_FEE_LAMPORTS + 1, u64::MAX] {
            let mut bad = base.clone();
            bad[72..80].copy_from_slice(&over_tpl.to_le_bytes());
            assert_both_err(bad, FeeConfigAccountError::FeeExceedsCap);
        }
        for over_grant in [MAX_GRANT_FEE_LAMPORTS + 1, u64::MAX] {
            let mut bad = base.clone();
            bad[80..88].copy_from_slice(&over_grant.to_le_bytes());
            assert_both_err(bad, FeeConfigAccountError::FeeExceedsCap);
        }

        // Valid baseline passes both read-only and mutable parsers.
        let mut ok_buf = base;
        assert!(FeeConfigAccount::parse(&ok_buf).is_ok());
        assert!(fee_config_header_mut(&mut ok_buf).is_ok());
    }
}
