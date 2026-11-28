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

// Positive safety capability flags (bits 0..=11), suitable for `RunChecked.required_cap_flags`.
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

// Informational effect presence flags (bits 16..=23).
pub const CAP_FORWARDS_UNSCANNED_GROUP: u32 = 1 << 16;
pub const CAP_DELEGATES_SIGNER_TO_CPI: u32 = 1 << 17;
pub const CAP_USES_INTROSPECTION: u32 = 1 << 18;
pub const CAP_USES_CLOCK: u32 = 1 << 19;
pub const CAP_USES_EMIT: u32 = 1 << 20;
pub const CAP_USES_RETURN_DATA: u32 = 1 << 21;
pub const CAP_HAS_BATCH: u32 = 1 << 22;
pub const CAP_HAS_GROUPS: u32 = 1 << 23;

pub const CAP_SAFETY_MASK: u32 = 0x0000_0FFF;
pub const CAP_EFFECT_MASK: u32 = 0x00FF_0000;
pub const CAP_FLAGS_MASK: u32 = CAP_SAFETY_MASK | CAP_EFFECT_MASK;

/// Domain tag prefixed to sorted unique pinned CPI program IDs when hashing `callee_set_hash`.
pub const CALLEE_SET_HASH_DOMAIN: &[u8] = b"BVM2_CALLEES";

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
