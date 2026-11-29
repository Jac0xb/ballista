//! An owned model of a `BVM2` template payload, decoded strictly by byte offset from the
//! `BVM2` wire-format specification.
//!
//! It deliberately does not use the zerocopy records in `ballista_common::template::wire`: the
//! checker, ceiling pass, and mutators work on this model, so a mistake in `wire.rs` cannot hide
//! itself by being shared. Every multi-byte field is little-endian.

/// Payload magic and the one bytecode version `BVM2` accepts.
pub const MAGIC: [u8; 4] = *b"BVM2";
pub const VERSION: u8 = 2;
pub const HEADER_LEN: usize = 48;
pub const ACCOUNT_LEN: usize = 16;
pub const INPUT_LEN: usize = 4;
pub const CONST_U64_LEN: usize = 8;
pub const CODE_WORD_LEN: usize = 4;
pub const CPI_LEN: usize = 12;
pub const CPI_ACCOUNT_LEN: usize = 2;
pub const SEGMENT_LEN: usize = 6;
pub const PUBKEY_LEN: usize = 32;

/// The 48-byte `BVM2` program header, field for field.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Header {
    pub magic: [u8; 4],
    pub version: u8,
    pub flags: u8,
    pub fixed_accounts: u8,
    pub batch_stride: u8,
    pub min_rows: u8,
    pub max_rows: u8,
    pub fixed_inputs: u8,
    pub row_inputs: u8,
    pub account_groups: u8,
    pub regs_w64: u8,
    pub regs_w128: u8,
    pub regs_pk: u8,
    pub regs_bytes: u8,
    pub carry_limit_w64: u8,
    pub carry_limit_w128: u8,
    pub carry_limit_pk: u8,
    pub carry_limit_bytes: u8,
    pub const_u64_count: u8,
    pub cpi_count: u8,
    pub pubkey_count: u8,
    pub code_word_count: u16,
    pub cpi_account_count: u16,
    pub segment_count: u16,
    pub blob_len: u16,
    pub off_inputs: u16,
    pub off_consts: u16,
    pub off_code: u16,
    pub off_cpis: u16,
    pub off_cpi_accounts: u16,
    pub off_segments: u16,
    pub off_pubkeys: u16,
    pub off_blob: u16,
}

impl Header {
    pub const fn regs_for_bank(&self, bank: u8) -> usize {
        match bank {
            0 => self.regs_w64 as usize,
            1 => self.regs_w128 as usize,
            2 => self.regs_pk as usize,
            3 => self.regs_bytes as usize,
            _ => 0,
        }
    }

    pub const fn carry_limit_for_bank(&self, bank: u8) -> usize {
        match bank {
            0 => self.carry_limit_w64 as usize,
            1 => self.carry_limit_w128 as usize,
            2 => self.carry_limit_pk as usize,
            3 => self.carry_limit_bytes as usize,
            _ => 0,
        }
    }

    fn decode(bytes: &[u8]) -> Self {
        Self {
            magic: [bytes[0], bytes[1], bytes[2], bytes[3]],
            version: bytes[4],
            flags: bytes[5],
            fixed_accounts: bytes[6],
            batch_stride: bytes[7],
            min_rows: bytes[8],
            max_rows: bytes[9],
            fixed_inputs: bytes[10],
            row_inputs: bytes[11],
            account_groups: bytes[12],
            regs_w64: bytes[13],
            regs_w128: bytes[14],
            regs_pk: bytes[15],
            regs_bytes: bytes[16],
            carry_limit_w64: bytes[17],
            carry_limit_w128: bytes[18],
            carry_limit_pk: bytes[19],
            carry_limit_bytes: bytes[20],
            const_u64_count: bytes[21],
            cpi_count: bytes[22],
            pubkey_count: bytes[23],
            code_word_count: u16_at(bytes, 24),
            cpi_account_count: u16_at(bytes, 26),
            segment_count: u16_at(bytes, 28),
            blob_len: u16_at(bytes, 30),
            off_inputs: u16_at(bytes, 32),
            off_consts: u16_at(bytes, 34),
            off_code: u16_at(bytes, 36),
            off_cpis: u16_at(bytes, 38),
            off_cpi_accounts: u16_at(bytes, 40),
            off_segments: u16_at(bytes, 42),
            off_pubkeys: u16_at(bytes, 44),
            off_blob: u16_at(bytes, 46),
        }
    }

    fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.magic);
        out.push(self.version);
        out.push(self.flags);
        out.push(self.fixed_accounts);
        out.push(self.batch_stride);
        out.push(self.min_rows);
        out.push(self.max_rows);
        out.push(self.fixed_inputs);
        out.push(self.row_inputs);
        out.push(self.account_groups);
        out.push(self.regs_w64);
        out.push(self.regs_w128);
        out.push(self.regs_pk);
        out.push(self.regs_bytes);
        out.push(self.carry_limit_w64);
        out.push(self.carry_limit_w128);
        out.push(self.carry_limit_pk);
        out.push(self.carry_limit_bytes);
        out.push(self.const_u64_count);
        out.push(self.cpi_count);
        out.push(self.pubkey_count);
        out.extend_from_slice(&self.code_word_count.to_le_bytes());
        out.extend_from_slice(&self.cpi_account_count.to_le_bytes());
        out.extend_from_slice(&self.segment_count.to_le_bytes());
        out.extend_from_slice(&self.blob_len.to_le_bytes());
        out.extend_from_slice(&self.off_inputs.to_le_bytes());
        out.extend_from_slice(&self.off_consts.to_le_bytes());
        out.extend_from_slice(&self.off_code.to_le_bytes());
        out.extend_from_slice(&self.off_cpis.to_le_bytes());
        out.extend_from_slice(&self.off_cpi_accounts.to_le_bytes());
        out.extend_from_slice(&self.off_segments.to_le_bytes());
        out.extend_from_slice(&self.off_pubkeys.to_le_bytes());
        out.extend_from_slice(&self.off_blob.to_le_bytes());
    }
}

/// 16-byte `AccountConstraint` v2.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Account {
    pub flags: u8,
    pub address: u8,
    pub owner_a: u8,
    pub owner_b: u8,
    pub min_len: u32,
    pub disc_offset: u16,
    pub disc_blob_offset: u16,
    pub disc_len: u8,
    pub reserved: [u8; 3],
}

/// 4-byte `InputDescriptor` v2.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Input {
    pub input_type: u8,
    pub reserved: u8,
    pub max_len: u16,
}

/// 12-byte `CpiDescriptor`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Cpi {
    pub program: u8,
    pub group: u8,
    pub account_start: u16,
    pub account_len: u8,
    pub segment_len: u8,
    pub segment_start: u16,
    pub max_data_len: u16,
    pub reserved: [u8; 2],
}

/// 2-byte `CpiAccountRecord`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CpiAccount {
    pub account: u8,
    pub flags: u8,
}

/// 6-byte `DataSegment`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Segment {
    pub kind: u8,
    pub register: u8,
    pub offset: u16,
    pub len: u16,
}

/// A whole `BVM2` payload. `accounts` holds fixed accounts then batch row accounts; `inputs` holds
/// fixed inputs then row inputs; `code` holds 4-byte LE instruction words.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Program {
    pub header: Header,
    pub accounts: Vec<Account>,
    pub inputs: Vec<Input>,
    pub consts_u64: Vec<u64>,
    pub code: Vec<u32>,
    pub cpis: Vec<Cpi>,
    pub cpi_accounts: Vec<CpiAccount>,
    pub segments: Vec<Segment>,
    pub pubkeys: Vec<[u8; 32]>,
    pub blob: Vec<u8>,
}

/// Why a byte slice is not a `BVM2` payload of the documented layout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeError {
    /// Shorter than the header, or shorter than the sections its counts declare.
    Truncated,
    /// Precomputed `off_*` section offsets in the header do not match header counts.
    OffsetMismatch,
    /// Extra bytes remain after the blob the header declares.
    LengthMismatch,
}

#[inline(always)]
pub const fn pack_b4(op: u8, f1: u8, f2: u8, f3: u8) -> u32 {
    u32::from_le_bytes([op, f1, f2, f3])
}

#[inline(always)]
pub const fn unpack_b4(w: u32) -> (u8, u8, u8, u8) {
    let [b0, b1, b2, b3] = w.to_le_bytes();
    (b0, b1, b2, b3)
}

#[inline(always)]
pub const fn pack_r3(op: u8, dst: u8, a: u8, b: u8, sub: u8) -> u32 {
    (op as u32)
        | (((dst & 0x3F) as u32) << 8)
        | (((a & 0x3F) as u32) << 14)
        | (((b & 0x3F) as u32) << 20)
        | (((sub & 0x3F) as u32) << 26)
}

#[inline(always)]
pub const fn unpack_r3(w: u32) -> (u8, u8, u8, u8, u8) {
    (
        (w & 0xFF) as u8,
        ((w >> 8) & 0x3F) as u8,
        ((w >> 14) & 0x3F) as u8,
        ((w >> 20) & 0x3F) as u8,
        ((w >> 26) & 0x3F) as u8,
    )
}

/// Independent pure-`match` word length (`1`, `2`, or `3` 4-byte words) for `BVM2` opcodes `1..=42`.
pub const fn word_len(w0: u32) -> Option<usize> {
    let op = (w0 & 0xFF) as u8;
    match op {
        1 | 3 | 7 | 8 | 11 | 13 | 14 | 15 | 16 | 17 | 19 | 20 | 22 | 25 | 26 | 31 | 34 | 38 => {
            Some(1)
        }
        2 => {
            let kind = ((w0 >> 8) & 0xFF) as u8;
            match kind {
                0..=3 => Some(1),
                4..=6 => Some(2),
                _ => None,
            }
        }
        4 | 5 | 9 | 10 => {
            let sub = ((w0 >> 26) & 0x3F) as u8;
            if sub & 0x20 != 0 {
                Some(2)
            } else {
                Some(1)
            }
        }
        6 | 12 | 18 | 21 | 23 | 24 | 27 | 28 | 29 | 30 | 32 | 33 | 36 | 37 | 39 | 40 | 41
        | 42 => Some(2),
        35 => Some(3),
        _ => None,
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut value = [0u8; 8];
    value.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(value)
}

impl Program {
    /// Splits `bytes` into the 10 `BVM2` sections by header counts and checks exact precomputed
    /// section offsets. Magic, version, flags and the payload size cap are left to the checker so
    /// mutators can decode anything shaped right.
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        if bytes.len() < HEADER_LEN {
            return Err(DecodeError::Truncated);
        }
        let header = Header::decode(bytes);
        let account_count = header.fixed_accounts as usize + header.batch_stride as usize;
        let input_count = header.fixed_inputs as usize + header.row_inputs as usize;

        let exp_off_inputs = HEADER_LEN + account_count * ACCOUNT_LEN;
        let exp_off_consts = exp_off_inputs + input_count * INPUT_LEN;
        let exp_off_code = exp_off_consts + header.const_u64_count as usize * CONST_U64_LEN;
        let exp_off_cpis = exp_off_code + header.code_word_count as usize * CODE_WORD_LEN;
        let exp_off_cpi_accounts = exp_off_cpis + header.cpi_count as usize * CPI_LEN;
        let exp_off_segments =
            exp_off_cpi_accounts + header.cpi_account_count as usize * CPI_ACCOUNT_LEN;
        let exp_off_pubkeys = exp_off_segments + header.segment_count as usize * SEGMENT_LEN;
        let exp_off_blob = exp_off_pubkeys + header.pubkey_count as usize * PUBKEY_LEN;
        let exp_total = exp_off_blob + header.blob_len as usize;

        if header.off_inputs as usize != exp_off_inputs
            || header.off_consts as usize != exp_off_consts
            || header.off_code as usize != exp_off_code
            || header.off_cpis as usize != exp_off_cpis
            || header.off_cpi_accounts as usize != exp_off_cpi_accounts
            || header.off_segments as usize != exp_off_segments
            || header.off_pubkeys as usize != exp_off_pubkeys
            || header.off_blob as usize != exp_off_blob
        {
            return Err(DecodeError::OffsetMismatch);
        }

        if bytes.len() < exp_total {
            return Err(DecodeError::Truncated);
        }
        if bytes.len() > exp_total {
            return Err(DecodeError::LengthMismatch);
        }

        let accounts = (0..account_count)
            .map(|index| {
                let at = HEADER_LEN + index * ACCOUNT_LEN;
                Account {
                    flags: bytes[at],
                    address: bytes[at + 1],
                    owner_a: bytes[at + 2],
                    owner_b: bytes[at + 3],
                    min_len: u32_at(bytes, at + 4),
                    disc_offset: u16_at(bytes, at + 8),
                    disc_blob_offset: u16_at(bytes, at + 10),
                    disc_len: bytes[at + 12],
                    reserved: [bytes[at + 13], bytes[at + 14], bytes[at + 15]],
                }
            })
            .collect();
        let inputs = (0..input_count)
            .map(|index| {
                let at = exp_off_inputs + index * INPUT_LEN;
                Input {
                    input_type: bytes[at],
                    reserved: bytes[at + 1],
                    max_len: u16_at(bytes, at + 2),
                }
            })
            .collect();
        let consts_u64 = (0..header.const_u64_count as usize)
            .map(|index| u64_at(bytes, exp_off_consts + index * CONST_U64_LEN))
            .collect();
        let code = (0..header.code_word_count as usize)
            .map(|index| u32_at(bytes, exp_off_code + index * CODE_WORD_LEN))
            .collect();
        let cpis = (0..header.cpi_count as usize)
            .map(|index| {
                let at = exp_off_cpis + index * CPI_LEN;
                Cpi {
                    program: bytes[at],
                    group: bytes[at + 1],
                    account_start: u16_at(bytes, at + 2),
                    account_len: bytes[at + 4],
                    segment_len: bytes[at + 5],
                    segment_start: u16_at(bytes, at + 6),
                    max_data_len: u16_at(bytes, at + 8),
                    reserved: [bytes[at + 10], bytes[at + 11]],
                }
            })
            .collect();
        let cpi_accounts = (0..header.cpi_account_count as usize)
            .map(|index| {
                let at = exp_off_cpi_accounts + index * CPI_ACCOUNT_LEN;
                CpiAccount {
                    account: bytes[at],
                    flags: bytes[at + 1],
                }
            })
            .collect();
        let segments = (0..header.segment_count as usize)
            .map(|index| {
                let at = exp_off_segments + index * SEGMENT_LEN;
                Segment {
                    kind: bytes[at],
                    register: bytes[at + 1],
                    offset: u16_at(bytes, at + 2),
                    len: u16_at(bytes, at + 4),
                }
            })
            .collect();
        let pubkeys = (0..header.pubkey_count as usize)
            .map(|index| {
                let at = exp_off_pubkeys + index * PUBKEY_LEN;
                let mut key = [0u8; 32];
                key.copy_from_slice(&bytes[at..at + 32]);
                key
            })
            .collect();

        Ok(Self {
            header,
            accounts,
            inputs,
            consts_u64,
            code,
            cpis,
            cpi_accounts,
            segments,
            pubkeys,
            blob: bytes[exp_off_blob..exp_total].to_vec(),
        })
    }

    /// Writes the header as it stands and every section in order. Call [`Program::sync_counts`]
    /// first for a payload whose counts and precomputed offsets match its sections.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            HEADER_LEN + self.code.len() * CODE_WORD_LEN + self.blob.len(),
        );
        self.header.encode(&mut out);
        for account in &self.accounts {
            out.push(account.flags);
            out.push(account.address);
            out.push(account.owner_a);
            out.push(account.owner_b);
            out.extend_from_slice(&account.min_len.to_le_bytes());
            out.extend_from_slice(&account.disc_offset.to_le_bytes());
            out.extend_from_slice(&account.disc_blob_offset.to_le_bytes());
            out.push(account.disc_len);
            out.extend_from_slice(&account.reserved);
        }
        for input in &self.inputs {
            out.push(input.input_type);
            out.push(input.reserved);
            out.extend_from_slice(&input.max_len.to_le_bytes());
        }
        for &c in &self.consts_u64 {
            out.extend_from_slice(&c.to_le_bytes());
        }
        for &w in &self.code {
            out.extend_from_slice(&w.to_le_bytes());
        }
        for cpi in &self.cpis {
            out.push(cpi.program);
            out.push(cpi.group);
            out.extend_from_slice(&cpi.account_start.to_le_bytes());
            out.push(cpi.account_len);
            out.push(cpi.segment_len);
            out.extend_from_slice(&cpi.segment_start.to_le_bytes());
            out.extend_from_slice(&cpi.max_data_len.to_le_bytes());
            out.extend_from_slice(&cpi.reserved);
        }
        for record in &self.cpi_accounts {
            out.push(record.account);
            out.push(record.flags);
        }
        for segment in &self.segments {
            out.push(segment.kind);
            out.push(segment.register);
            out.extend_from_slice(&segment.offset.to_le_bytes());
            out.extend_from_slice(&segment.len.to_le_bytes());
        }
        for key in &self.pubkeys {
            out.extend_from_slice(key);
        }
        out.extend_from_slice(&self.blob);
        out
    }

    /// Synchronizes all header counts and precomputed `off_*` section offsets with the section
    /// vectors.
    pub fn sync_counts(&mut self) {
        let header = &mut self.header;
        header.batch_stride = header.batch_stride.min(self.accounts.len().min(255) as u8);
        header.fixed_accounts = (self.accounts.len() - header.batch_stride as usize) as u8;
        header.row_inputs = header.row_inputs.min(self.inputs.len().min(255) as u8);
        header.fixed_inputs = (self.inputs.len() - header.row_inputs as usize) as u8;
        header.const_u64_count = self.consts_u64.len() as u8;
        header.cpi_count = self.cpis.len() as u8;
        header.pubkey_count = self.pubkeys.len() as u8;
        header.code_word_count = self.code.len() as u16;
        header.cpi_account_count = self.cpi_accounts.len() as u16;
        header.segment_count = self.segments.len() as u16;
        header.blob_len = self.blob.len() as u16;

        let acct_count = header.fixed_accounts as usize + header.batch_stride as usize;
        let input_count = header.fixed_inputs as usize + header.row_inputs as usize;
        let off_inputs = HEADER_LEN + acct_count * ACCOUNT_LEN;
        let off_consts = off_inputs + input_count * INPUT_LEN;
        let off_code = off_consts + header.const_u64_count as usize * CONST_U64_LEN;
        let off_cpis = off_code + header.code_word_count as usize * CODE_WORD_LEN;
        let off_cpi_accounts = off_cpis + header.cpi_count as usize * CPI_LEN;
        let off_segments = off_cpi_accounts + header.cpi_account_count as usize * CPI_ACCOUNT_LEN;
        let off_pubkeys = off_segments + header.segment_count as usize * SEGMENT_LEN;
        let off_blob = off_pubkeys + header.pubkey_count as usize * PUBKEY_LEN;

        header.off_inputs = off_inputs as u16;
        header.off_consts = off_consts as u16;
        header.off_code = off_code as u16;
        header.off_cpis = off_cpis as u16;
        header.off_cpi_accounts = off_cpi_accounts as u16;
        header.off_segments = off_segments as u16;
        header.off_pubkeys = off_pubkeys as u16;
        header.off_blob = off_blob as u16;
    }

    pub fn fixed_count(&self) -> usize {
        self.header.fixed_accounts as usize
    }

    pub fn stride(&self) -> usize {
        self.header.batch_stride as usize
    }
}
