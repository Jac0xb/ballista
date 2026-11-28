//! Wire-level Ballista instruction parser (`0..=15`) and header types.

use alloc::vec::Vec;
use core::{fmt, mem::size_of};

use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout, Unaligned};

pub use crate::template::trailer::*;
use crate::template::{
    GRANT_CREATE_FLAGS_MASK, MAX_BOUND_PARAMS_BYTES, MAX_CPI_DATA_LEN, MAX_GRANT_STATE_LEN,
    MAX_INLINE_PAYLOAD_LEN, MAX_INPUT_BYTES, MAX_TEMPLATE_PAYLOAD_LEN, MAX_TRAILER_BYTES,
    TEMPLATE_FLAGS_MASK,
};

pub const IX_CREATE_TEMPLATE: u8 = 0;
pub const IX_BEGIN_TEMPLATE: u8 = 1;
pub const IX_WRITE_TEMPLATE_CHUNK: u8 = 2;
pub const IX_FINALIZE_TEMPLATE: u8 = 3;
pub const IX_CANCEL_TEMPLATE: u8 = 4;
pub const IX_CLOSE_TEMPLATE: u8 = 5;
pub const IX_RUN: u8 = 6;
pub const IX_RUN_CHECKED: u8 = 7;
pub const IX_RUN_INLINE: u8 = 8;
pub const IX_CREATE_GRANT: u8 = 9;
pub const IX_REVOKE_GRANT: u8 = 10;
pub const IX_CLOSE_GRANT: u8 = 11;
pub const IX_RUN_AS_GRANT: u8 = 12;
pub const IX_VAULT_OWNER_INVOKE: u8 = 13;
pub const IX_INIT_FEE_CONFIG: u8 = 14;
pub const IX_UPDATE_FEE_CONFIG: u8 = 15;

/// `InitFeeConfig` / `UpdateFeeConfig` flag bit 0: explicitly opt into setting `authority = [0; 32]`
/// (permanently freezing `FeeConfig` so `UpdateFeeConfig` always fails with `FeeConfigFrozen`).
pub const FEE_UPDATE_FLAG_FREEZE_AUTHORITY: u8 = 1 << 0;
pub const FEE_UPDATE_FLAGS_MASK: u8 = FEE_UPDATE_FLAG_FREEZE_AUTHORITY;

/// `VaultOwnerInvoke` flag bit 0: supply explicit `(writable_mask: u64, signer_mask: u64)` instead
/// of passthrough privileges.
pub const VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS: u8 = 1 << 0;
pub const VAULT_OWNER_INVOKE_FLAGS_MASK: u8 = VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS;

/// Run flag bit 0: caller appended a Lighthouse v2 post-condition trailer after `run_inputs`.
pub const RUN_FLAG_HAS_TRAILER: u8 = 1 << 0;
pub const RUN_FLAGS_MASK: u8 = RUN_FLAG_HAS_TRAILER;

/// Validated `run_flags` byte for `Run`, `RunChecked`, and `RunInline`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RunFlags(pub u8);

impl RunFlags {
    pub const NONE: Self = Self(0);
    pub const HAS_TRAILER: Self = Self(RUN_FLAG_HAS_TRAILER);

    pub const fn from_raw(raw: u8) -> Result<Self, InstructionError> {
        if raw & !RUN_FLAGS_MASK != 0 {
            Err(InstructionError::InvalidFlags(raw))
        } else {
            Ok(Self(raw))
        }
    }

    pub const fn raw(self) -> u8 {
        self.0
    }

    pub const fn has_trailer(self) -> bool {
        (self.0 & RUN_FLAG_HAS_TRAILER) != 0
    }

    pub const fn max_run_data_len(self) -> usize {
        if self.has_trailer() {
            MAX_INPUT_BYTES + MAX_TRAILER_BYTES
        } else {
            MAX_INPUT_BYTES
        }
    }
}

/// Fixed 37-byte header immediately following the `IX_RUN_CHECKED` discriminator.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct RunCheckedHeader {
    pub run_flags: u8,
    pub expected_payload_hash: [u8; 32],
    pub required_cap_flags_le: [u8; 4],
}

pub const RUN_CHECKED_HEADER_LEN: usize = size_of::<RunCheckedHeader>();
const _: () = assert!(RUN_CHECKED_HEADER_LEN == 37);

impl RunCheckedHeader {
    pub const fn new(
        run_flags: RunFlags,
        expected_payload_hash: [u8; 32],
        required_cap_flags: u32,
    ) -> Self {
        Self {
            run_flags: run_flags.0,
            expected_payload_hash,
            required_cap_flags_le: required_cap_flags.to_le_bytes(),
        }
    }

    pub const fn required_cap_flags(&self) -> u32 {
        u32::from_le_bytes(self.required_cap_flags_le)
    }
}

/// Fixed 3-byte header immediately following the `IX_RUN_INLINE` discriminator.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct RunInlineHeader {
    pub run_flags: u8,
    pub program_len_le: [u8; 2],
}

pub const RUN_INLINE_HEADER_LEN: usize = size_of::<RunInlineHeader>();
const _: () = assert!(RUN_INLINE_HEADER_LEN == 3);

impl RunInlineHeader {
    pub const fn new(run_flags: RunFlags, program_len: u16) -> Self {
        Self {
            run_flags: run_flags.0,
            program_len_le: program_len.to_le_bytes(),
        }
    }

    pub const fn program_len(&self) -> usize {
        u16::from_le_bytes(self.program_len_le) as usize
    }
}

/// Fixed 90-byte header immediately following the `IX_CREATE_GRANT` discriminator.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct CreateGrantHeader {
    pub salt_le: [u8; 2],
    pub grant_id_le: [u8; 2],
    pub flags: u8,
    pub state_len: u8,
    pub max_runs_le: [u8; 4],
    pub expiry_ts_le: [u8; 8],
    pub ready_slot_le: [u8; 8],
    pub delegate: [u8; 32],
    pub bound_params_hash: [u8; 32],
}

pub const CREATE_GRANT_HEADER_LEN: usize = size_of::<CreateGrantHeader>();
const _: () = assert!(CREATE_GRANT_HEADER_LEN == 90);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, salt_le) == 0);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, grant_id_le) == 2);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, flags) == 4);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, state_len) == 5);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, max_runs_le) == 6);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, expiry_ts_le) == 10);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, ready_slot_le) == 18);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, delegate) == 26);
const _: () = assert!(core::mem::offset_of!(CreateGrantHeader, bound_params_hash) == 58);

impl CreateGrantHeader {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        salt: u16,
        grant_id: u16,
        flags: u8,
        state_len: u8,
        max_runs: u32,
        expiry_ts: i64,
        ready_slot: u64,
        delegate: [u8; 32],
        bound_params_hash: [u8; 32],
    ) -> Self {
        Self {
            salt_le: salt.to_le_bytes(),
            grant_id_le: grant_id.to_le_bytes(),
            flags,
            state_len,
            max_runs_le: max_runs.to_le_bytes(),
            expiry_ts_le: expiry_ts.to_le_bytes(),
            ready_slot_le: ready_slot.to_le_bytes(),
            delegate,
            bound_params_hash,
        }
    }

    pub const fn salt(&self) -> u16 {
        u16::from_le_bytes(self.salt_le)
    }
    pub const fn grant_id(&self) -> u16 {
        u16::from_le_bytes(self.grant_id_le)
    }
    pub const fn max_runs(&self) -> u32 {
        u32::from_le_bytes(self.max_runs_le)
    }
    pub const fn expiry_ts(&self) -> i64 {
        i64::from_le_bytes(self.expiry_ts_le)
    }
    pub const fn ready_slot(&self) -> u64 {
        u64::from_le_bytes(self.ready_slot_le)
    }
}

/// Fixed 3-byte header immediately following the `IX_RUN_AS_GRANT` discriminator.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct RunAsGrantHeader {
    pub run_flags: u8,
    pub bound_params_len_le: [u8; 2],
}

pub const RUN_AS_GRANT_HEADER_LEN: usize = size_of::<RunAsGrantHeader>();
const _: () = assert!(RUN_AS_GRANT_HEADER_LEN == 3);

impl RunAsGrantHeader {
    pub const fn new(run_flags: RunFlags, bound_params_len: u16) -> Self {
        Self {
            run_flags: run_flags.0,
            bound_params_len_le: bound_params_len.to_le_bytes(),
        }
    }

    pub const fn bound_params_len(&self) -> usize {
        u16::from_le_bytes(self.bound_params_len_le) as usize
    }
}

/// Fixed 36-byte header immediately following the `IX_VAULT_OWNER_INVOKE` discriminator.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct VaultOwnerInvokeHeader {
    pub policy_template: [u8; 32],
    pub salt_le: [u8; 2],
    pub vault_bump: u8,
    pub flags: u8,
}

pub const VAULT_OWNER_INVOKE_HEADER_LEN: usize = size_of::<VaultOwnerInvokeHeader>();
const _: () = assert!(VAULT_OWNER_INVOKE_HEADER_LEN == 36);
const _: () = assert!(core::mem::offset_of!(VaultOwnerInvokeHeader, policy_template) == 0);
const _: () = assert!(core::mem::offset_of!(VaultOwnerInvokeHeader, salt_le) == 32);
const _: () = assert!(core::mem::offset_of!(VaultOwnerInvokeHeader, vault_bump) == 34);
const _: () = assert!(core::mem::offset_of!(VaultOwnerInvokeHeader, flags) == 35);

impl VaultOwnerInvokeHeader {
    pub const fn new(policy_template: [u8; 32], salt: u16, vault_bump: u8, flags: u8) -> Self {
        Self {
            policy_template,
            salt_le: salt.to_le_bytes(),
            vault_bump,
            flags,
        }
    }

    pub const fn salt(&self) -> u16 {
        u16::from_le_bytes(self.salt_le)
    }

    pub const fn explicit_masks(&self) -> bool {
        (self.flags & VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS) != 0
    }
}

/// Optional 16-byte explicit privilege masks immediately following [`VaultOwnerInvokeHeader`] when
/// `VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS` is set.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct VaultOwnerInvokeMasks {
    pub writable_mask_le: [u8; 8],
    pub signer_mask_le: [u8; 8],
}

pub const VAULT_OWNER_INVOKE_MASKS_LEN: usize = size_of::<VaultOwnerInvokeMasks>();
const _: () = assert!(VAULT_OWNER_INVOKE_MASKS_LEN == 16);

impl VaultOwnerInvokeMasks {
    pub const fn new(writable_mask: u64, signer_mask: u64) -> Self {
        Self {
            writable_mask_le: writable_mask.to_le_bytes(),
            signer_mask_le: signer_mask.to_le_bytes(),
        }
    }

    pub const fn writable_mask(&self) -> u64 {
        u64::from_le_bytes(self.writable_mask_le)
    }

    pub const fn signer_mask(&self) -> u64 {
        u64::from_le_bytes(self.signer_mask_le)
    }
}

/// Fixed 81-byte header immediately following `IX_INIT_FEE_CONFIG` (`14`) or
/// `IX_UPDATE_FEE_CONFIG` (`15`).
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct FeeConfigIxHeader {
    pub flags: u8,
    pub authority: [u8; 32],
    pub treasury: [u8; 32],
    pub template_fee_lamports_le: [u8; 8],
    pub grant_fee_lamports_le: [u8; 8],
}

pub const FEE_CONFIG_IX_HEADER_LEN: usize = size_of::<FeeConfigIxHeader>();
const _: () = assert!(FEE_CONFIG_IX_HEADER_LEN == 81);
const _: () = assert!(core::mem::offset_of!(FeeConfigIxHeader, flags) == 0);
const _: () = assert!(core::mem::offset_of!(FeeConfigIxHeader, authority) == 1);
const _: () = assert!(core::mem::offset_of!(FeeConfigIxHeader, treasury) == 33);
const _: () = assert!(core::mem::offset_of!(FeeConfigIxHeader, template_fee_lamports_le) == 65);
const _: () = assert!(core::mem::offset_of!(FeeConfigIxHeader, grant_fee_lamports_le) == 73);

impl FeeConfigIxHeader {
    pub const fn new(
        flags: u8,
        authority: [u8; 32],
        treasury: [u8; 32],
        template_fee_lamports: u64,
        grant_fee_lamports: u64,
    ) -> Self {
        Self {
            flags,
            authority,
            treasury,
            template_fee_lamports_le: template_fee_lamports.to_le_bytes(),
            grant_fee_lamports_le: grant_fee_lamports.to_le_bytes(),
        }
    }

    pub const fn template_fee_lamports(&self) -> u64 {
        u64::from_le_bytes(self.template_fee_lamports_le)
    }

    pub const fn grant_fee_lamports(&self) -> u64 {
        u64::from_le_bytes(self.grant_fee_lamports_le)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BallistaInstruction<'data> {
    CreateTemplate {
        template_id: u16,
        flags: u8,
        payload_hash: &'data [u8; 32],
        payload: &'data [u8],
    },
    BeginTemplate {
        template_id: u16,
        flags: u8,
        payload_len: usize,
        payload_hash: &'data [u8; 32],
    },
    WriteTemplateChunk {
        offset: usize,
        bytes: &'data [u8],
    },
    FinalizeTemplate,
    CancelTemplate,
    CloseTemplate,
    Run {
        run_flags: RunFlags,
        run_data: &'data [u8],
    },
    RunChecked {
        run_flags: RunFlags,
        expected_payload_hash: &'data [u8; 32],
        required_cap_flags: u32,
        run_data: &'data [u8],
    },
    RunInline {
        run_flags: RunFlags,
        program_bytes: &'data [u8],
        run_data: &'data [u8],
    },
    CreateGrant {
        salt: u16,
        grant_id: u16,
        flags: u8,
        state_len: u8,
        max_runs: u32,
        expiry_ts: i64,
        ready_slot: u64,
        delegate: &'data [u8; 32],
        bound_params_hash: &'data [u8; 32],
        initial_state: &'data [u8],
    },
    RevokeGrant,
    CloseGrant,
    RunAsGrant {
        run_flags: RunFlags,
        bound_params: &'data [u8],
        run_data: &'data [u8],
    },
    VaultOwnerInvoke {
        policy_template: &'data [u8; 32],
        salt: u16,
        vault_bump: u8,
        flags: u8,
        explicit_masks: Option<(u64, u64)>,
        cpi_data: &'data [u8],
    },
    InitFeeConfig {
        flags: u8,
        authority: &'data [u8; 32],
        treasury: &'data [u8; 32],
        template_fee_lamports: u64,
        grant_fee_lamports: u64,
    },
    UpdateFeeConfig {
        flags: u8,
        new_authority: &'data [u8; 32],
        new_treasury: &'data [u8; 32],
        template_fee_lamports: u64,
        grant_fee_lamports: u64,
    },
}

impl<'data> BallistaInstruction<'data> {
    pub fn parse(data: &'data [u8]) -> Result<Self, InstructionError> {
        let (&discriminator, remaining) = data.split_first().ok_or(InstructionError::Truncated)?;
        match discriminator {
            IX_CREATE_TEMPLATE => {
                let (template_id, remaining) = read_u16(remaining)?;
                let (flags, remaining) = read_u8(remaining)?;
                if flags & !TEMPLATE_FLAGS_MASK != 0 {
                    return Err(InstructionError::InvalidFlags(flags));
                }
                let (hash, payload) = read_array::<32>(remaining)?;
                if payload.is_empty() || payload.len() > MAX_TEMPLATE_PAYLOAD_LEN {
                    return Err(InstructionError::InvalidLength(payload.len()));
                }
                Ok(Self::CreateTemplate {
                    template_id,
                    flags,
                    payload_hash: hash,
                    payload,
                })
            }
            IX_BEGIN_TEMPLATE => {
                let (template_id, remaining) = read_u16(remaining)?;
                let (flags, remaining) = read_u8(remaining)?;
                if flags & !TEMPLATE_FLAGS_MASK != 0 {
                    return Err(InstructionError::InvalidFlags(flags));
                }
                let (payload_len, remaining) = read_u32(remaining)?;
                let (hash, trailing) = read_array::<32>(remaining)?;
                require_empty(trailing)?;
                let payload_len = payload_len as usize;
                if payload_len == 0 || payload_len > MAX_TEMPLATE_PAYLOAD_LEN {
                    return Err(InstructionError::InvalidLength(payload_len));
                }
                Ok(Self::BeginTemplate {
                    template_id,
                    flags,
                    payload_len,
                    payload_hash: hash,
                })
            }
            IX_WRITE_TEMPLATE_CHUNK => {
                let (offset, bytes) = read_u32(remaining)?;
                if bytes.is_empty() || bytes.len() > MAX_TEMPLATE_PAYLOAD_LEN {
                    return Err(InstructionError::InvalidLength(bytes.len()));
                }
                Ok(Self::WriteTemplateChunk {
                    offset: offset as usize,
                    bytes,
                })
            }
            IX_FINALIZE_TEMPLATE => {
                require_empty(remaining)?;
                Ok(Self::FinalizeTemplate)
            }
            IX_CANCEL_TEMPLATE => {
                require_empty(remaining)?;
                Ok(Self::CancelTemplate)
            }
            IX_CLOSE_TEMPLATE => {
                require_empty(remaining)?;
                Ok(Self::CloseTemplate)
            }
            IX_RUN => {
                let (flags_raw, run_data) = read_u8(remaining)?;
                let run_flags = RunFlags::from_raw(flags_raw)?;
                if run_data.len() > run_flags.max_run_data_len() {
                    return Err(InstructionError::InvalidLength(run_data.len()));
                }
                Ok(Self::Run {
                    run_flags,
                    run_data,
                })
            }
            IX_RUN_CHECKED => {
                let (header, run_data) = RunCheckedHeader::ref_from_prefix(remaining)
                    .map_err(|_| InstructionError::Truncated)?;
                let run_flags = RunFlags::from_raw(header.run_flags)?;
                if run_data.len() > run_flags.max_run_data_len() {
                    return Err(InstructionError::InvalidLength(run_data.len()));
                }
                Ok(Self::RunChecked {
                    run_flags,
                    expected_payload_hash: &header.expected_payload_hash,
                    required_cap_flags: header.required_cap_flags(),
                    run_data,
                })
            }
            IX_RUN_INLINE => {
                let (header, rest) = RunInlineHeader::ref_from_prefix(remaining)
                    .map_err(|_| InstructionError::Truncated)?;
                let run_flags = RunFlags::from_raw(header.run_flags)?;
                let prog_len = header.program_len();
                if prog_len == 0 || prog_len > MAX_INLINE_PAYLOAD_LEN {
                    return Err(InstructionError::InvalidLength(prog_len));
                }
                let (program_bytes, run_data) = rest
                    .split_at_checked(prog_len)
                    .ok_or(InstructionError::Truncated)?;
                if run_data.len() > run_flags.max_run_data_len() {
                    return Err(InstructionError::InvalidLength(run_data.len()));
                }
                Ok(Self::RunInline {
                    run_flags,
                    program_bytes,
                    run_data,
                })
            }
            IX_CREATE_GRANT => {
                let (header, initial_state) = CreateGrantHeader::ref_from_prefix(remaining)
                    .map_err(|_| InstructionError::Truncated)?;
                if header.flags & !GRANT_CREATE_FLAGS_MASK != 0 {
                    return Err(InstructionError::InvalidFlags(header.flags));
                }
                let state_len = header.state_len as usize;
                if state_len > MAX_GRANT_STATE_LEN {
                    return Err(InstructionError::InvalidLength(state_len));
                }
                if !initial_state.is_empty() && initial_state.len() != state_len {
                    return Err(InstructionError::InvalidLength(initial_state.len()));
                }
                Ok(Self::CreateGrant {
                    salt: header.salt(),
                    grant_id: header.grant_id(),
                    flags: header.flags,
                    state_len: header.state_len,
                    max_runs: header.max_runs(),
                    expiry_ts: header.expiry_ts(),
                    ready_slot: header.ready_slot(),
                    delegate: &header.delegate,
                    bound_params_hash: &header.bound_params_hash,
                    initial_state,
                })
            }
            IX_REVOKE_GRANT => {
                require_empty(remaining)?;
                Ok(Self::RevokeGrant)
            }
            IX_CLOSE_GRANT => {
                require_empty(remaining)?;
                Ok(Self::CloseGrant)
            }
            IX_RUN_AS_GRANT => {
                let (header, rest) = RunAsGrantHeader::ref_from_prefix(remaining)
                    .map_err(|_| InstructionError::Truncated)?;
                let run_flags = RunFlags::from_raw(header.run_flags)?;
                let bp_len = header.bound_params_len();
                if bp_len > MAX_BOUND_PARAMS_BYTES {
                    return Err(InstructionError::InvalidLength(bp_len));
                }
                let (bound_params, run_data) = rest
                    .split_at_checked(bp_len)
                    .ok_or(InstructionError::Truncated)?;
                if run_data.len() > run_flags.max_run_data_len() {
                    return Err(InstructionError::InvalidLength(run_data.len()));
                }
                Ok(Self::RunAsGrant {
                    run_flags,
                    bound_params,
                    run_data,
                })
            }
            IX_VAULT_OWNER_INVOKE => {
                let (header, rest) = VaultOwnerInvokeHeader::ref_from_prefix(remaining)
                    .map_err(|_| InstructionError::Truncated)?;
                if header.flags & !VAULT_OWNER_INVOKE_FLAGS_MASK != 0 {
                    return Err(InstructionError::InvalidFlags(header.flags));
                }
                let (explicit_masks, cpi_data) = if header.explicit_masks() {
                    let (masks, cpi_data) = VaultOwnerInvokeMasks::ref_from_prefix(rest)
                        .map_err(|_| InstructionError::Truncated)?;
                    (Some((masks.writable_mask(), masks.signer_mask())), cpi_data)
                } else {
                    (None, rest)
                };
                if cpi_data.len() > MAX_CPI_DATA_LEN {
                    return Err(InstructionError::InvalidLength(cpi_data.len()));
                }
                Ok(Self::VaultOwnerInvoke {
                    policy_template: &header.policy_template,
                    salt: header.salt(),
                    vault_bump: header.vault_bump,
                    flags: header.flags,
                    explicit_masks,
                    cpi_data,
                })
            }
            IX_INIT_FEE_CONFIG => {
                let (header, trailing) = FeeConfigIxHeader::ref_from_prefix(remaining)
                    .map_err(|_| InstructionError::Truncated)?;
                require_empty(trailing)?;
                if header.flags & !FEE_UPDATE_FLAGS_MASK != 0 {
                    return Err(InstructionError::InvalidFlags(header.flags));
                }
                Ok(Self::InitFeeConfig {
                    flags: header.flags,
                    authority: &header.authority,
                    treasury: &header.treasury,
                    template_fee_lamports: header.template_fee_lamports(),
                    grant_fee_lamports: header.grant_fee_lamports(),
                })
            }
            IX_UPDATE_FEE_CONFIG => {
                let (header, trailing) = FeeConfigIxHeader::ref_from_prefix(remaining)
                    .map_err(|_| InstructionError::Truncated)?;
                require_empty(trailing)?;
                if header.flags & !FEE_UPDATE_FLAGS_MASK != 0 {
                    return Err(InstructionError::InvalidFlags(header.flags));
                }
                Ok(Self::UpdateFeeConfig {
                    flags: header.flags,
                    new_authority: &header.authority,
                    new_treasury: &header.treasury,
                    template_fee_lamports: header.template_fee_lamports(),
                    grant_fee_lamports: header.grant_fee_lamports(),
                })
            }
            _ => Err(InstructionError::UnknownDiscriminator(discriminator)),
        }
    }
}

pub fn encode_create_template(
    template_id: u16,
    flags: u8,
    payload_hash: &[u8; 32],
    payload: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 2 + 1 + 32 + payload.len());
    out.push(IX_CREATE_TEMPLATE);
    out.extend_from_slice(&template_id.to_le_bytes());
    out.push(flags);
    out.extend_from_slice(payload_hash);
    out.extend_from_slice(payload);
    out
}

pub fn encode_begin_template(
    template_id: u16,
    flags: u8,
    payload_len: u32,
    payload_hash: &[u8; 32],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 2 + 1 + 4 + 32);
    out.push(IX_BEGIN_TEMPLATE);
    out.extend_from_slice(&template_id.to_le_bytes());
    out.push(flags);
    out.extend_from_slice(&payload_len.to_le_bytes());
    out.extend_from_slice(payload_hash);
    out
}

pub fn encode_write_template_chunk(offset: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 4 + bytes.len());
    out.push(IX_WRITE_TEMPLATE_CHUNK);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

pub fn encode_finalize_template() -> Vec<u8> {
    alloc::vec![IX_FINALIZE_TEMPLATE]
}

pub fn encode_cancel_template() -> Vec<u8> {
    alloc::vec![IX_CANCEL_TEMPLATE]
}

pub fn encode_close_template() -> Vec<u8> {
    alloc::vec![IX_CLOSE_TEMPLATE]
}

pub fn encode_run(run_flags: RunFlags, run_data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + run_data.len());
    out.push(IX_RUN);
    out.push(run_flags.raw());
    out.extend_from_slice(run_data);
    out
}

pub fn encode_run_checked(
    run_flags: RunFlags,
    expected_payload_hash: &[u8; 32],
    required_cap_flags: u32,
    run_data: &[u8],
) -> Vec<u8> {
    let header = RunCheckedHeader::new(run_flags, *expected_payload_hash, required_cap_flags);
    let mut out = Vec::with_capacity(1 + RUN_CHECKED_HEADER_LEN + run_data.len());
    out.push(IX_RUN_CHECKED);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(run_data);
    out
}

pub fn encode_run_inline(run_flags: RunFlags, program_bytes: &[u8], run_data: &[u8]) -> Vec<u8> {
    let header = RunInlineHeader::new(run_flags, program_bytes.len() as u16);
    let mut out = Vec::with_capacity(1 + RUN_INLINE_HEADER_LEN + program_bytes.len() + run_data.len());
    out.push(IX_RUN_INLINE);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(program_bytes);
    out.extend_from_slice(run_data);
    out
}

#[allow(clippy::too_many_arguments)]
pub fn encode_create_grant(
    salt: u16,
    grant_id: u16,
    flags: u8,
    state_len: u8,
    max_runs: u32,
    expiry_ts: i64,
    ready_slot: u64,
    delegate: &[u8; 32],
    bound_params_hash: &[u8; 32],
    initial_state: &[u8],
) -> Vec<u8> {
    let header = CreateGrantHeader::new(
        salt,
        grant_id,
        flags,
        state_len,
        max_runs,
        expiry_ts,
        ready_slot,
        *delegate,
        *bound_params_hash,
    );
    let mut out = Vec::with_capacity(1 + CREATE_GRANT_HEADER_LEN + initial_state.len());
    out.push(IX_CREATE_GRANT);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(initial_state);
    out
}

pub fn encode_revoke_grant() -> Vec<u8> {
    alloc::vec![IX_REVOKE_GRANT]
}

pub fn encode_close_grant() -> Vec<u8> {
    alloc::vec![IX_CLOSE_GRANT]
}

pub fn encode_run_as_grant(run_flags: RunFlags, bound_params: &[u8], run_data: &[u8]) -> Vec<u8> {
    let header = RunAsGrantHeader::new(run_flags, bound_params.len() as u16);
    let mut out =
        Vec::with_capacity(1 + RUN_AS_GRANT_HEADER_LEN + bound_params.len() + run_data.len());
    out.push(IX_RUN_AS_GRANT);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(bound_params);
    out.extend_from_slice(run_data);
    out
}

pub fn encode_vault_owner_invoke(
    policy_template: &[u8; 32],
    salt: u16,
    vault_bump: u8,
    explicit_masks: Option<(u64, u64)>,
    cpi_data: &[u8],
) -> Vec<u8> {
    let flags = if explicit_masks.is_some() {
        VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS
    } else {
        0
    };
    let header = VaultOwnerInvokeHeader::new(*policy_template, salt, vault_bump, flags);
    let extra = if explicit_masks.is_some() {
        VAULT_OWNER_INVOKE_MASKS_LEN
    } else {
        0
    };
    let mut out = Vec::with_capacity(1 + VAULT_OWNER_INVOKE_HEADER_LEN + extra + cpi_data.len());
    out.push(IX_VAULT_OWNER_INVOKE);
    out.extend_from_slice(header.as_bytes());
    if let Some((w_mask, s_mask)) = explicit_masks {
        let masks = VaultOwnerInvokeMasks::new(w_mask, s_mask);
        out.extend_from_slice(masks.as_bytes());
    }
    out.extend_from_slice(cpi_data);
    out
}

pub fn encode_init_fee_config(
    flags: u8,
    authority: &[u8; 32],
    treasury: &[u8; 32],
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
) -> Vec<u8> {
    let header = FeeConfigIxHeader::new(
        flags,
        *authority,
        *treasury,
        template_fee_lamports,
        grant_fee_lamports,
    );
    let mut out = Vec::with_capacity(1 + FEE_CONFIG_IX_HEADER_LEN);
    out.push(IX_INIT_FEE_CONFIG);
    out.extend_from_slice(header.as_bytes());
    out
}

pub fn encode_update_fee_config(
    flags: u8,
    new_authority: &[u8; 32],
    new_treasury: &[u8; 32],
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
) -> Vec<u8> {
    let header = FeeConfigIxHeader::new(
        flags,
        *new_authority,
        *new_treasury,
        template_fee_lamports,
        grant_fee_lamports,
    );
    let mut out = Vec::with_capacity(1 + FEE_CONFIG_IX_HEADER_LEN);
    out.push(IX_UPDATE_FEE_CONFIG);
    out.extend_from_slice(header.as_bytes());
    out
}

fn read_u8(data: &[u8]) -> Result<(u8, &[u8]), InstructionError> {
    let (&byte, remaining) = data.split_first().ok_or(InstructionError::Truncated)?;
    Ok((byte, remaining))
}

fn read_u16(data: &[u8]) -> Result<(u16, &[u8]), InstructionError> {
    let (bytes, remaining) = read_array::<2>(data)?;
    Ok((u16::from_le_bytes(*bytes), remaining))
}

fn read_u32(data: &[u8]) -> Result<(u32, &[u8]), InstructionError> {
    let (bytes, remaining) = read_array::<4>(data)?;
    Ok((u32::from_le_bytes(*bytes), remaining))
}

fn read_array<const N: usize>(data: &[u8]) -> Result<(&[u8; N], &[u8]), InstructionError> {
    let (bytes, remaining) = data
        .split_at_checked(N)
        .ok_or(InstructionError::Truncated)?;
    Ok((
        bytes.try_into().map_err(|_| InstructionError::Truncated)?,
        remaining,
    ))
}

fn require_empty(data: &[u8]) -> Result<(), InstructionError> {
    if data.is_empty() {
        Ok(())
    } else {
        Err(InstructionError::TrailingBytes)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstructionError {
    Truncated,
    TrailingBytes,
    UnknownDiscriminator(u8),
    InvalidLength(usize),
    InvalidFlags(u8),
}

impl fmt::Display for InstructionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl core::error::Error for InstructionError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::{
        DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS, EMPTY_BOUND_PARAMS_HASH,
        GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST, GRANT_FLAG_PUBLIC_DELEGATE, GRANT_FLAG_REVOKED,
        MAX_GRANT_FEE_LAMPORTS, MAX_TEMPLATE_FEE_LAMPORTS, TEMPLATE_FLAG_IMMUTABLE,
    };

    #[test]
    fn round_trips_all_sixteen_instructions() {
        let hash = [9u8; 32];
        let create = encode_create_template(7, TEMPLATE_FLAG_IMMUTABLE, &hash, &[1, 2, 3]);
        assert_eq!(
            BallistaInstruction::parse(&create),
            Ok(BallistaInstruction::CreateTemplate {
                template_id: 7,
                flags: TEMPLATE_FLAG_IMMUTABLE,
                payload_hash: &hash,
                payload: &[1, 2, 3],
            })
        );

        let begin = encode_begin_template(8, 0, 100, &hash);
        assert_eq!(begin.len(), 40);
        assert_eq!(
            BallistaInstruction::parse(&begin),
            Ok(BallistaInstruction::BeginTemplate {
                template_id: 8,
                flags: 0,
                payload_len: 100,
                payload_hash: &hash,
            })
        );

        let chunk = encode_write_template_chunk(16, &[4, 5]);
        assert_eq!(
            BallistaInstruction::parse(&chunk),
            Ok(BallistaInstruction::WriteTemplateChunk {
                offset: 16,
                bytes: &[4, 5],
            })
        );

        assert_eq!(
            BallistaInstruction::parse(&encode_finalize_template()),
            Ok(BallistaInstruction::FinalizeTemplate)
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_cancel_template()),
            Ok(BallistaInstruction::CancelTemplate)
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_close_template()),
            Ok(BallistaInstruction::CloseTemplate)
        );

        let run = encode_run(RunFlags::NONE, &[4, 5]);
        assert_eq!(
            BallistaInstruction::parse(&run),
            Ok(BallistaInstruction::Run {
                run_flags: RunFlags::NONE,
                run_data: &[4, 5],
            })
        );

        let checked = encode_run_checked(RunFlags::HAS_TRAILER, &hash, 0x0FFF, &[1, 2, 3]);
        assert_eq!(
            BallistaInstruction::parse(&checked),
            Ok(BallistaInstruction::RunChecked {
                run_flags: RunFlags::HAS_TRAILER,
                expected_payload_hash: &hash,
                required_cap_flags: 0x0FFF,
                run_data: &[1, 2, 3],
            })
        );

        let inline = encode_run_inline(RunFlags::NONE, &[0xAA, 0xBB], &[0xCC]);
        assert_eq!(
            BallistaInstruction::parse(&inline),
            Ok(BallistaInstruction::RunInline {
                run_flags: RunFlags::NONE,
                program_bytes: &[0xAA, 0xBB],
                run_data: &[0xCC],
            })
        );

        // 9: CreateGrant (with empty initial_state for zero-init AND explicit initial_state).
        let delegate = [0x55u8; 32];
        let cg_zero = encode_create_grant(
            3,
            7,
            GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
            16,
            5,
            1_700_000_000,
            42_000,
            &delegate,
            &EMPTY_BOUND_PARAMS_HASH,
            &[],
        );
        assert_eq!(cg_zero.len(), 1 + CREATE_GRANT_HEADER_LEN);
        assert_eq!(
            BallistaInstruction::parse(&cg_zero),
            Ok(BallistaInstruction::CreateGrant {
                salt: 3,
                grant_id: 7,
                flags: GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
                state_len: 16,
                max_runs: 5,
                expiry_ts: 1_700_000_000,
                ready_slot: 42_000,
                delegate: &delegate,
                bound_params_hash: &EMPTY_BOUND_PARAMS_HASH,
                initial_state: &[],
            })
        );

        let init_state = [0x11, 0x22, 0x33, 0x44];
        let cg_init = encode_create_grant(
            0,
            1,
            GRANT_FLAG_PUBLIC_DELEGATE,
            4,
            0,
            0,
            0,
            &[0u8; 32],
            &hash,
            &init_state,
        );
        assert_eq!(cg_init.len(), 1 + CREATE_GRANT_HEADER_LEN + 4);
        assert_eq!(
            BallistaInstruction::parse(&cg_init),
            Ok(BallistaInstruction::CreateGrant {
                salt: 0,
                grant_id: 1,
                flags: GRANT_FLAG_PUBLIC_DELEGATE,
                state_len: 4,
                max_runs: 0,
                expiry_ts: 0,
                ready_slot: 0,
                delegate: &[0u8; 32],
                bound_params_hash: &hash,
                initial_state: &init_state,
            })
        );

        // 10..=11: RevokeGrant, CloseGrant.
        assert_eq!(
            BallistaInstruction::parse(&encode_revoke_grant()),
            Ok(BallistaInstruction::RevokeGrant)
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_close_grant()),
            Ok(BallistaInstruction::CloseGrant)
        );

        // 12: RunAsGrant.
        let rag = encode_run_as_grant(RunFlags::HAS_TRAILER, &[0xDE, 0xAD], &[0xBE, 0xEF]);
        assert_eq!(rag.len(), 1 + RUN_AS_GRANT_HEADER_LEN + 2 + 2);
        assert_eq!(
            BallistaInstruction::parse(&rag),
            Ok(BallistaInstruction::RunAsGrant {
                run_flags: RunFlags::HAS_TRAILER,
                bound_params: &[0xDE, 0xAD],
                run_data: &[0xBE, 0xEF],
            })
        );

        // 13: VaultOwnerInvoke (passthrough & explicit masks).
        let tpl = [0x77u8; 32];
        let voi_pass = encode_vault_owner_invoke(&tpl, 9, 253, None, &[1, 2, 3, 4]);
        assert_eq!(voi_pass.len(), 1 + VAULT_OWNER_INVOKE_HEADER_LEN + 4);
        assert_eq!(
            BallistaInstruction::parse(&voi_pass),
            Ok(BallistaInstruction::VaultOwnerInvoke {
                policy_template: &tpl,
                salt: 9,
                vault_bump: 253,
                flags: 0,
                explicit_masks: None,
                cpi_data: &[1, 2, 3, 4],
            })
        );

        let voi_masked =
            encode_vault_owner_invoke(&tpl, 11, 250, Some((0x0F, 0x05)), &[0xAA, 0xBB]);
        assert_eq!(
            voi_masked.len(),
            1 + VAULT_OWNER_INVOKE_HEADER_LEN + VAULT_OWNER_INVOKE_MASKS_LEN + 2
        );
        assert_eq!(
            BallistaInstruction::parse(&voi_masked),
            Ok(BallistaInstruction::VaultOwnerInvoke {
                policy_template: &tpl,
                salt: 11,
                vault_bump: 250,
                flags: VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS,
                explicit_masks: Some((0x0F, 0x05)),
                cpi_data: &[0xAA, 0xBB],
            })
        );

        // 14: InitFeeConfig (normal & genesis freeze).
        let authority = [0x12u8; 32];
        let treasury = [0x34u8; 32];
        let init_fee = encode_init_fee_config(
            0,
            &authority,
            &treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );
        assert_eq!(init_fee.len(), 82);
        assert_eq!(init_fee[0], IX_INIT_FEE_CONFIG);
        assert_eq!(init_fee[1], 0);
        assert_eq!(&init_fee[2..34], &authority);
        assert_eq!(&init_fee[34..66], &treasury);
        assert_eq!(
            &init_fee[66..74],
            &DEFAULT_TEMPLATE_FEE_LAMPORTS.to_le_bytes()
        );
        assert_eq!(&init_fee[74..82], &DEFAULT_GRANT_FEE_LAMPORTS.to_le_bytes());
        assert_eq!(
            BallistaInstruction::parse(&init_fee),
            Ok(BallistaInstruction::InitFeeConfig {
                flags: 0,
                authority: &authority,
                treasury: &treasury,
                template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
            })
        );

        let init_fee_frozen = encode_init_fee_config(
            FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            &[0u8; 32],
            &treasury,
            MAX_TEMPLATE_FEE_LAMPORTS,
            MAX_GRANT_FEE_LAMPORTS,
        );
        assert_eq!(init_fee_frozen.len(), 82);
        assert_eq!(
            BallistaInstruction::parse(&init_fee_frozen),
            Ok(BallistaInstruction::InitFeeConfig {
                flags: FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                authority: &[0u8; 32],
                treasury: &treasury,
                template_fee_lamports: MAX_TEMPLATE_FEE_LAMPORTS,
                grant_fee_lamports: MAX_GRANT_FEE_LAMPORTS,
            })
        );

        // 15: UpdateFeeConfig (normal & freeze).
        let update_fee = encode_update_fee_config(0, &authority, &treasury, 0, 0);
        assert_eq!(update_fee.len(), 82);
        assert_eq!(update_fee[0], IX_UPDATE_FEE_CONFIG);
        assert_eq!(
            BallistaInstruction::parse(&update_fee),
            Ok(BallistaInstruction::UpdateFeeConfig {
                flags: 0,
                new_authority: &authority,
                new_treasury: &treasury,
                template_fee_lamports: 0,
                grant_fee_lamports: 0,
            })
        );

        let update_fee_frozen = encode_update_fee_config(
            FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            &[0u8; 32],
            &treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );
        assert_eq!(update_fee_frozen.len(), 82);
        assert_eq!(
            BallistaInstruction::parse(&update_fee_frozen),
            Ok(BallistaInstruction::UpdateFeeConfig {
                flags: FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                new_authority: &[0u8; 32],
                new_treasury: &treasury,
                template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
            })
        );

        // Semantic checks (caps, treasury, freeze/zero-authority biconditional) are deferred to kernel.
        let over_cap_wire = encode_update_fee_config(
            0,
            &[0u8; 32],
            &[0u8; 32],
            MAX_TEMPLATE_FEE_LAMPORTS + 1,
            MAX_GRANT_FEE_LAMPORTS + 1,
        );
        assert_eq!(
            BallistaInstruction::parse(&over_cap_wire),
            Ok(BallistaInstruction::UpdateFeeConfig {
                flags: 0,
                new_authority: &[0u8; 32],
                new_treasury: &[0u8; 32],
                template_fee_lamports: MAX_TEMPLATE_FEE_LAMPORTS + 1,
                grant_fee_lamports: MAX_GRANT_FEE_LAMPORTS + 1,
            })
        );
    }

    #[test]
    fn rejects_invalid_flags_lengths_and_discriminators() {
        let hash = [0u8; 32];
        assert_eq!(
            BallistaInstruction::parse(&encode_create_template(0, 0x02, &hash, &[1])),
            Err(InstructionError::InvalidFlags(0x02))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_begin_template(0, 0x80, 10, &hash)),
            Err(InstructionError::InvalidFlags(0x80))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_run(RunFlags(0x02), &[])),
            Err(InstructionError::InvalidFlags(0x02))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_run(RunFlags::NONE, &alloc::vec![0; MAX_INPUT_BYTES + 1])),
            Err(InstructionError::InvalidLength(MAX_INPUT_BYTES + 1))
        );
        assert!(BallistaInstruction::parse(&encode_run(
            RunFlags::HAS_TRAILER,
            &alloc::vec![0; MAX_INPUT_BYTES + MAX_TRAILER_BYTES]
        ))
        .is_ok());
        assert_eq!(
            BallistaInstruction::parse(&encode_run(
                RunFlags::HAS_TRAILER,
                &alloc::vec![0; MAX_INPUT_BYTES + MAX_TRAILER_BYTES + 1]
            )),
            Err(InstructionError::InvalidLength(
                MAX_INPUT_BYTES + MAX_TRAILER_BYTES + 1
            ))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_run_inline(RunFlags::NONE, &[], &[])),
            Err(InstructionError::InvalidLength(0))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_run_inline(
                RunFlags::NONE,
                &alloc::vec![0; MAX_INLINE_PAYLOAD_LEN + 1],
                &[]
            )),
            Err(InstructionError::InvalidLength(MAX_INLINE_PAYLOAD_LEN + 1))
        );

        // Phase 2 instruction validation errors.
        assert_eq!(
            BallistaInstruction::parse(&[IX_CREATE_GRANT]),
            Err(InstructionError::Truncated)
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_create_grant(
                0,
                0,
                GRANT_FLAG_REVOKED,
                0,
                0,
                0,
                0,
                &hash,
                &EMPTY_BOUND_PARAMS_HASH,
                &[]
            )),
            Err(InstructionError::InvalidFlags(GRANT_FLAG_REVOKED))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_create_grant(
                0,
                0,
                0,
                (MAX_GRANT_STATE_LEN + 1) as u8,
                0,
                0,
                0,
                &hash,
                &EMPTY_BOUND_PARAMS_HASH,
                &[]
            )),
            Err(InstructionError::InvalidLength(MAX_GRANT_STATE_LEN + 1))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_create_grant(
                0,
                0,
                0,
                8,
                0,
                0,
                0,
                &hash,
                &EMPTY_BOUND_PARAMS_HASH,
                &[1, 2, 3]
            )),
            Err(InstructionError::InvalidLength(3))
        );
        assert_eq!(
            BallistaInstruction::parse(&[IX_REVOKE_GRANT, 0]),
            Err(InstructionError::TrailingBytes)
        );
        assert_eq!(
            BallistaInstruction::parse(&[IX_CLOSE_GRANT, 0]),
            Err(InstructionError::TrailingBytes)
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_run_as_grant(
                RunFlags::NONE,
                &alloc::vec![0; MAX_BOUND_PARAMS_BYTES + 1],
                &[]
            )),
            Err(InstructionError::InvalidLength(MAX_BOUND_PARAMS_BYTES + 1))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_run_as_grant(
                RunFlags::NONE,
                &[],
                &alloc::vec![0; MAX_INPUT_BYTES + 1]
            )),
            Err(InstructionError::InvalidLength(MAX_INPUT_BYTES + 1))
        );
        assert_eq!(
            BallistaInstruction::parse(&encode_vault_owner_invoke(
                &hash,
                0,
                255,
                None,
                &alloc::vec![0; MAX_CPI_DATA_LEN + 1]
            )),
            Err(InstructionError::InvalidLength(MAX_CPI_DATA_LEN + 1))
        );
        let mut bad_voi = encode_vault_owner_invoke(&hash, 0, 255, None, &[]);
        bad_voi[1 + 35] = 0x02;
        assert_eq!(
            BallistaInstruction::parse(&bad_voi),
            Err(InstructionError::InvalidFlags(0x02))
        );
        // Explicit masks flag set without 16 mask bytes -> Truncated.
        let mut trunc_voi = encode_vault_owner_invoke(&hash, 0, 255, None, &[]);
        trunc_voi[1 + 35] = VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS;
        assert_eq!(
            BallistaInstruction::parse(&trunc_voi),
            Err(InstructionError::Truncated)
        );

        // Phase 3 fee instruction framing & flag validation errors.
        let auth = [0x11u8; 32];
        let tr = [0x22u8; 32];
        for (disc, encoded) in [
            (
                IX_INIT_FEE_CONFIG,
                encode_init_fee_config(0, &auth, &tr, 10, 20),
            ),
            (
                IX_UPDATE_FEE_CONFIG,
                encode_update_fee_config(0, &auth, &tr, 10, 20),
            ),
        ] {
            assert_eq!(encoded.len(), 82);
            // Truncated: 1 byte, 2 bytes, 81 bytes.
            for cut in [1usize, 2, 40, 81] {
                assert_eq!(
                    BallistaInstruction::parse(&encoded[..cut]),
                    Err(InstructionError::Truncated)
                );
            }
            // Trailing bytes: 83 bytes, 90 bytes.
            let mut trailing = encoded.clone();
            trailing.push(0);
            assert_eq!(
                BallistaInstruction::parse(&trailing),
                Err(InstructionError::TrailingBytes)
            );
            trailing.extend_from_slice(&[0u8; 7]);
            assert_eq!(
                BallistaInstruction::parse(&trailing),
                Err(InstructionError::TrailingBytes)
            );
            // Unknown flags (any bit outside FEE_UPDATE_FLAGS_MASK).
            for bad_flag in [0x02u8, 0x03, 0x80, 0xFF] {
                let mut bad = encoded.clone();
                bad[1] = bad_flag;
                assert_eq!(
                    BallistaInstruction::parse(&bad),
                    Err(InstructionError::InvalidFlags(bad_flag))
                );
            }
            assert_eq!(encoded[0], disc);
        }

        // Unknown discriminators (`>= 16`).
        for unknown in [16u8, 17, 128, 255] {
            assert_eq!(
                BallistaInstruction::parse(&[unknown]),
                Err(InstructionError::UnknownDiscriminator(unknown))
            );
        }
    }
}
