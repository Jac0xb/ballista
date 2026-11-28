//! Wire-level Ballista instruction parser (`0..=8`) and header types.

use alloc::vec::Vec;
use core::{fmt, mem::size_of};

use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout, Unaligned};

pub use crate::template::trailer::*;
use crate::template::{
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
    use crate::template::TEMPLATE_FLAG_IMMUTABLE;

    #[test]
    fn round_trips_all_nine_instructions() {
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
        assert_eq!(
            BallistaInstruction::parse(&[9]),
            Err(InstructionError::UnknownDiscriminator(9))
        );
    }
}
