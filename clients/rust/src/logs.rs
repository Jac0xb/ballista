//! A run's output and failure attribution in a transaction's logs: which program logged each
//! `Program data:` line, whether a Ballista line is a `BEV2` run event or a 2-slice template
//! `OP_EMIT`, and which invocation (including stack height for nested runs) failed.
//!
//! Mirrors `clients/js/src/events.ts` and `clients/js/src/errors.ts` (`failedInvocation`,
//! `failedProgram`, `decodeBallistaFailure`).

use ballista_common::template::{
    decode_ballista_error, DecodedError, INLINE_EMIT_ORIGIN, MIN_EMIT_TAG_LEN, RUN_EVENT_MAGIC,
    RUN_EVENT_TAG_FAMILY, RUN_EVENT_VERSION,
};
use solana_program::pubkey::Pubkey;
use std::{fmt, str::FromStr};

/// The `BEV2` run event's exact byte length: `BEV2` (4) + version (1) + origin (1) +
/// iterations (1) + expanded (1) + executed (8) + origin_id (32) = 48 bytes.
pub const RUN_EVENT_LEN: usize = ballista_common::template::RUN_EVENT_LEN;
pub use ballista_common::template::{
    GRANT_EMIT_ORIGIN_LEN, RUN_EVENT_ORIGIN_GRANT, RUN_EVENT_ORIGIN_INLINE, RUN_EVENT_ORIGIN_STORED,
};

/// Whether a Ballista execution ran a stored template account (`Run` / `RunChecked`), ephemeral
/// inline bytecode (`RunInline`), or a PolicyVault grant (`RunAsGrant`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunOrigin {
    Stored,
    Inline,
    Grant,
}

/// The 48-byte `BEV2` record a run of a template with `PROGRAM_FLAG_EMIT_EVENT` logs on success.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RunEvent {
    /// Bytecode / event version (`2`).
    pub version: u8,
    /// Whether the run executed a stored template account, inline bytecode, or a PolicyVault grant.
    pub origin: RunOrigin,
    /// The batch rows the run was given (`0..=64`). A `repeat` loop's passes are not counted.
    pub iterations: u8,
    /// The invokes the run reached, counting each loop pass (`0..=64`).
    pub expanded: u8,
    /// One bit per invoke reached, in order from bit 0: set when it ran, clear when its `when`
    /// skipped it.
    pub executed: u64,
    /// Raw 32-byte `origin_id` (`template.address()` when stored, all zeroes when inline,
    /// `grant_pda.address()` when grant).
    pub origin_id: [u8; 32],
    /// The stored template account address, set when `origin == RunOrigin::Stored`.
    pub template_address: Option<Pubkey>,
    /// The `GrantAccount` PDA address, set when `origin == RunOrigin::Grant`.
    pub grant_address: Option<Pubkey>,
}

/// A template-attributed 2-slice `OP_EMIT` data log (`[origin, payload]`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EmitEvent<'a> {
    /// Whether the emit came from a stored template, `RunInline`, or `RunAsGrant`.
    pub origin: RunOrigin,
    /// The stored template account address, set when `origin == RunOrigin::Stored` or
    /// `origin == RunOrigin::Grant`.
    pub template_address: Option<Pubkey>,
    /// The `GrantAccount` PDA address, set when `origin == RunOrigin::Grant` (64-byte slice 0 =
    /// `template[32] || grant_pda[32]`).
    pub grant_address: Option<Pubkey>,
    /// The emitted payload bytes (starting with the template's 4+ byte non-`BEV` literal tag).
    pub data: &'a [u8],
}

/// Decodes Ballista's 48-byte `BEV2` run event from one `Program data:` field.
///
/// Returns `None` for any other bytes (including short/long slices, wrong magic, wrong version,
/// invalid origin byte, or an `OP_EMIT` payload). Take the field from a line [`program_data`]
/// attributes to Ballista.
pub fn decode_run_event(data: &[u8]) -> Option<RunEvent> {
    if data.len() != RUN_EVENT_LEN
        || !data.starts_with(&RUN_EVENT_MAGIC)
        || data[4] != RUN_EVENT_VERSION
    {
        return None;
    }
    let origin = match data[5] {
        RUN_EVENT_ORIGIN_STORED => RunOrigin::Stored,
        RUN_EVENT_ORIGIN_INLINE => RunOrigin::Inline,
        RUN_EVENT_ORIGIN_GRANT => RunOrigin::Grant,
        _ => return None,
    };
    let origin_id: [u8; 32] = data[16..RUN_EVENT_LEN].try_into().ok()?;
    let (template_address, grant_address) = match origin {
        RunOrigin::Stored => (Some(Pubkey::new_from_array(origin_id)), None),
        RunOrigin::Inline => (None, None),
        RunOrigin::Grant => (None, Some(Pubkey::new_from_array(origin_id))),
    };
    Some(RunEvent {
        version: data[4],
        origin,
        iterations: data[6],
        expanded: data[7],
        executed: u64::from_le_bytes(data[8..16].try_into().ok()?),
        origin_id,
        template_address,
        grant_address,
    })
}

/// Decodes Ballista's template-attributed 2-slice `OP_EMIT` log line (`[origin, payload]`), where
/// `origin` is:
/// - 32 bytes (`template.address()`) for `Run` / `RunChecked`
/// - 6 bytes (ASCII `"INLINE"`) for `RunInline`
/// - 64 bytes (`template.address()[32] || grant_pda.address()[32]`) for `RunAsGrant`
pub fn decode_emit_event(fields: &[Vec<u8>]) -> Option<EmitEvent<'_>> {
    let [origin_slice, payload] = fields else {
        return None;
    };
    if origin_slice.len() == 32 {
        let key: [u8; 32] = origin_slice.as_slice().try_into().ok()?;
        return Some(EmitEvent {
            origin: RunOrigin::Stored,
            template_address: Some(Pubkey::new_from_array(key)),
            grant_address: None,
            data: payload.as_slice(),
        });
    }
    if origin_slice.len() == GRANT_EMIT_ORIGIN_LEN {
        let tpl_key: [u8; 32] = origin_slice[0..32].try_into().ok()?;
        let grant_key: [u8; 32] = origin_slice[32..64].try_into().ok()?;
        return Some(EmitEvent {
            origin: RunOrigin::Grant,
            template_address: Some(Pubkey::new_from_array(tpl_key)),
            grant_address: Some(Pubkey::new_from_array(grant_key)),
            data: payload.as_slice(),
        });
    }
    if origin_slice.as_slice() == INLINE_EMIT_ORIGIN {
        return Some(EmitEvent {
            origin: RunOrigin::Inline,
            template_address: None,
            grant_address: None,
            data: payload.as_slice(),
        });
    }
    None
}

/// One `Program data:` line of a transaction's logs, and the program that logged it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProgramDataLine {
    /// The program that logged the line: the innermost invocation open around it.
    pub program: Pubkey,
    /// That invocation's stack height: 1 for one of the transaction's instructions, 2 for a program
    /// it calls, such as a nested Ballista run, and so on.
    pub height: usize,
    /// The invocation's number, counting the transaction's invocations from 0 in log order.
    pub invocation: usize,
    /// The line's fields, decoded from base64. `BEV2` logs 1 field; `OP_EMIT` logs 2 fields
    /// (`[origin, payload]`).
    pub fields: Vec<Vec<u8>>,
}

/// What one of Ballista's `Program data:` lines holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BallistaOutput<'a> {
    /// The 48-byte `BEV2` run event of a template that sets `PROGRAM_FLAG_EMIT_EVENT`.
    RunEvent(RunEvent),
    /// A template-attributed 2-slice `OP_EMIT` event binding `origin` and `template_address`.
    Emit(EmitEvent<'a>),
}

impl ProgramDataLine {
    /// What the line holds, if the deployment at `program_id` logged it:
    /// - 1 field starting with `BEV2` (48 bytes, version 2) → [`BallistaOutput::RunEvent`]
    /// - 2 fields `[origin, payload]` where `origin` is a 32-byte template address or `"INLINE"`
    ///   and `payload` is at least 4 bytes not starting with `BEV` → [`BallistaOutput::Emit`]
    pub fn ballista_output(&self, program_id: &Pubkey) -> Option<BallistaOutput<'_>> {
        if self.program != *program_id {
            return None;
        }
        match self.fields.as_slice() {
            [field] => decode_run_event(field).map(BallistaOutput::RunEvent),
            [_, _] => {
                let emit = decode_emit_event(&self.fields)?;
                if emit.data.len() < MIN_EMIT_TAG_LEN
                    || emit.data.starts_with(&RUN_EVENT_TAG_FAMILY)
                {
                    return None;
                }
                Some(BallistaOutput::Emit(emit))
            }
            _ => None,
        }
    }
}

/// The invocation whose failure ended a transaction, tracking stack `height` and `invocation`
/// number so nested Ballista calls can be distinguished from top-level calls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FailedInvocation {
    pub program: Pubkey,
    pub height: usize,
    pub invocation: usize,
}

/// Finds the first failed invocation in a transaction's logs, along with its call-stack `height`
/// and `invocation` index.
pub fn failed_invocation<S: AsRef<str>>(logs: &[S]) -> Option<FailedInvocation> {
    let mut stack: Vec<(Pubkey, usize, usize)> = Vec::new();
    let mut invocations = 0usize;
    for line in logs {
        let Some(rest) = line.as_ref().strip_prefix("Program ") else {
            continue;
        };
        let Some((program_str, event)) = rest.split_once(' ') else {
            continue;
        };
        let Ok(program) = Pubkey::from_str(program_str) else {
            continue;
        };
        if let Some(height) = event.strip_prefix("invoke [") {
            if let Some(height) = height.strip_suffix(']').and_then(|h| h.parse::<usize>().ok()) {
                stack.push((program, height, invocations));
                invocations += 1;
            }
        } else if event == "success" {
            if stack.last().map(|&(p, _, _)| p) == Some(program) {
                stack.pop();
            }
        } else if event.starts_with("failed: ") {
            if let Some(&(top_program, height, invocation)) = stack.last() {
                if top_program == program {
                    return Some(FailedInvocation {
                        program: top_program,
                        height,
                        invocation,
                    });
                }
            }
            return Some(FailedInvocation {
                program,
                height: stack.len().max(1),
                invocation: invocations.saturating_sub(1),
            });
        }
    }
    None
}

/// The program whose failure ended a transaction, named by its first `Program <address> failed:`
/// log line.
pub fn failed_program<S: AsRef<str>>(logs: &[S]) -> Option<Pubkey> {
    failed_invocation(logs).map(|inv| inv.program)
}

/// Decodes `code` as a Ballista error only when `logs` show that `program_id` is the program that
/// failed.
pub fn decode_ballista_failure<S: AsRef<str>>(
    code: u32,
    logs: &[S],
    program_id: &Pubkey,
) -> Option<DecodedError> {
    if failed_program(logs) == Some(*program_id) {
        decode_ballista_error(code)
    } else {
        None
    }
}

/// Logs that do not nest, which [`program_data`] refuses. Each variant holds the index of the line
/// that does not fit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogError {
    /// A `Program data:` line outside every invocation.
    OutsideEveryInvocation(usize),
    /// An `invoke` line whose stack height skips a level.
    SkipsALevel(usize),
    /// A `success` or `failed` line for a program other than the innermost one open.
    NotTheInnermost(usize),
    /// A `Program data:` field that is not base64.
    NotBase64(usize),
}

impl fmt::Display for LogError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LogError::OutsideEveryInvocation(line) => {
                write!(formatter, "log line {line} is outside every invocation")
            }
            LogError::SkipsALevel(line) => write!(formatter, "log line {line} skips a level"),
            LogError::NotTheInnermost(line) => write!(
                formatter,
                "log line {line} ends an invocation that is not the innermost open one"
            ),
            LogError::NotBase64(line) => write!(formatter, "log line {line} is not base64"),
        }
    }
}

impl std::error::Error for LogError {}

/// Every `Program data:` line in a transaction's logs, in order, with the program that logged it.
pub fn program_data<S: AsRef<str>>(logs: &[S]) -> Result<Vec<ProgramDataLine>, LogError> {
    let mut stack: Vec<(Pubkey, usize)> = Vec::new();
    let mut invocations = 0;
    let mut lines = Vec::new();
    for (index, line) in logs.iter().enumerate() {
        let Some(rest) = line.as_ref().strip_prefix("Program ") else {
            continue;
        };
        if let Some(fields) = rest.strip_prefix("data: ") {
            let &(program, invocation) = stack
                .last()
                .ok_or(LogError::OutsideEveryInvocation(index))?;
            let fields = fields
                .split(' ')
                .map(decode_base64)
                .collect::<Option<_>>()
                .ok_or(LogError::NotBase64(index))?;
            lines.push(ProgramDataLine {
                program,
                height: stack.len(),
                invocation,
                fields,
            });
            continue;
        }
        let Some((program, event)) = rest.split_once(' ') else {
            continue;
        };
        let Ok(program) = Pubkey::from_str(program) else {
            continue;
        };
        if let Some(height) = event.strip_prefix("invoke [") {
            let height = height
                .strip_suffix(']')
                .and_then(|height| height.parse().ok());
            if height != Some(stack.len() + 1) {
                return Err(LogError::SkipsALevel(index));
            }
            stack.push((program, invocations));
            invocations += 1;
        } else if event == "success" || event.starts_with("failed: ") {
            if stack.last().map(|&(open, _)| open) != Some(program) {
                return Err(LogError::NotTheInnermost(index));
            }
            stack.pop();
        }
    }
    Ok(lines)
}

/// Decodes a field as the TypeScript SDK's `atob` does (WHATWG forgiving-base64): whitespace is
/// ignored, and the padding is optional. The runtime always writes padded standard base64.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut text: Vec<u8> = text
        .bytes()
        .filter(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r'))
        .collect();
    if text.len().is_multiple_of(4) {
        let padding = text
            .iter()
            .rev()
            .take(2)
            .take_while(|&&byte| byte == b'=')
            .count();
        text.truncate(text.len() - padding);
    }
    if text.len() % 4 == 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in text {
        buffer = buffer << 6 | u32::from(sextet(byte)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(bytes)
}

fn sextet(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BALLISTA: &str = "BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR";
    const JUPITER: &str = "JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4";

    fn key(text: &str) -> Pubkey {
        Pubkey::from_str(text).unwrap()
    }

    fn encode_b64(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0];
            let b1 = *chunk.get(1).unwrap_or(&0);
            let b2 = *chunk.get(2).unwrap_or(&0);
            let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[((n >> 6) & 63) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(n & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    fn stored_event_bytes(template: Pubkey) -> Vec<u8> {
        let mut event = b"BEV2".to_vec();
        event.extend_from_slice(&[2, RUN_EVENT_ORIGIN_STORED, 2, 3]);
        event.extend_from_slice(&0b101u64.to_le_bytes());
        event.extend_from_slice(template.as_ref());
        event
    }

    fn inline_event_bytes() -> Vec<u8> {
        let mut event = b"BEV2".to_vec();
        event.extend_from_slice(&[2, RUN_EVENT_ORIGIN_INLINE, 0, 1]);
        event.extend_from_slice(&1u64.to_le_bytes());
        event.extend_from_slice(&[0u8; 32]);
        event
    }

    fn grant_event_bytes(grant_pda: Pubkey) -> Vec<u8> {
        let mut event = b"BEV2".to_vec();
        event.extend_from_slice(&[2, RUN_EVENT_ORIGIN_GRANT, 0, 2]);
        event.extend_from_slice(&0b11u64.to_le_bytes());
        event.extend_from_slice(grant_pda.as_ref());
        event
    }

    #[test]
    fn base64_decodes_as_atob_does() {
        let cases: [(&str, &[u8]); 9] = [
            ("", b""),
            ("QQ==", b"A"),
            ("QQ", b"A"),
            ("QUI", b"AB"),
            ("QUJD\n", b"ABC"),
            (" QQ== ", b"A"),
            ("+/8=", &[0xfb, 0xff]),
            ("T1VUUgEAAAAAAAAA", b"OUTR\x01\0\0\0\0\0\0\0"),
            ("QUI=", b"AB"),
        ];
        for (text, bytes) in cases {
            assert_eq!(decode_base64(text).as_deref(), Some(bytes), "{text:?}");
        }
        for text in ["Q", "QQ=", "Q===", "QQ==QQ==", "Q=QQ", "!!!"] {
            assert_eq!(decode_base64(text), None, "{text:?}");
        }
    }

    #[test]
    fn bev2_run_event_is_48_bytes_with_origin_and_template_binding() {
        let template_address = Pubkey::new_from_array([7; 32]);
        let stored = stored_event_bytes(template_address);
        assert_eq!(stored.len(), 48);
        assert_eq!(
            decode_run_event(&stored),
            Some(RunEvent {
                version: 2,
                origin: RunOrigin::Stored,
                iterations: 2,
                expanded: 3,
                executed: 0b101,
                origin_id: [7; 32],
                template_address: Some(template_address),
                grant_address: None,
            })
        );

        let inline = inline_event_bytes();
        assert_eq!(
            decode_run_event(&inline),
            Some(RunEvent {
                version: 2,
                origin: RunOrigin::Inline,
                iterations: 0,
                expanded: 1,
                executed: 1,
                origin_id: [0; 32],
                template_address: None,
                grant_address: None,
            })
        );

        let grant_address = Pubkey::new_from_array([0x42; 32]);
        let grant = grant_event_bytes(grant_address);
        assert_eq!(grant.len(), 48);
        assert_eq!(
            decode_run_event(&grant),
            Some(RunEvent {
                version: 2,
                origin: RunOrigin::Grant,
                iterations: 0,
                expanded: 2,
                executed: 0b11,
                origin_id: [0x42; 32],
                template_address: None,
                grant_address: Some(grant_address),
            })
        );

        assert_eq!(decode_run_event(&stored[..47]), None, "short");
        let long = [stored.as_slice(), &[0]].concat();
        assert_eq!(decode_run_event(&long), None, "long");
        let mut bev1 = stored.clone();
        bev1[3] = b'1';
        assert_eq!(decode_run_event(&bev1), None, "BEV1 rejected");
        let mut bad_version = stored.clone();
        bad_version[4] = 1;
        assert_eq!(decode_run_event(&bad_version), None, "version != 2 rejected");
        let mut bad_origin = stored.clone();
        bad_origin[5] = 3;
        assert_eq!(
            decode_run_event(&bad_origin),
            None,
            "origin != 0|1|2 rejected"
        );
        assert_eq!(decode_run_event(b"PAID"), None);
    }

    #[test]
    fn each_data_line_belongs_to_the_invocation_around_it_and_decodes_two_slice_emit() {
        let template_address = Pubkey::new_from_array([7; 32]);
        let grant_address = Pubkey::new_from_array([0x42; 32]);
        let event_raw = stored_event_bytes(template_address);
        let event_b64 = encode_b64(&event_raw);
        let grant_event_raw = grant_event_bytes(grant_address);
        let grant_event_b64 = encode_b64(&grant_event_raw);
        let emit_origin_b64 = encode_b64(template_address.as_ref());
        let mut grant_emit_origin = Vec::with_capacity(GRANT_EMIT_ORIGIN_LEN);
        grant_emit_origin.extend_from_slice(template_address.as_ref());
        grant_emit_origin.extend_from_slice(grant_address.as_ref());
        let grant_emit_origin_b64 = encode_b64(&grant_emit_origin);
        let emit_payload = b"INNR\x07\0\0\0\0\0\0\0";
        let emit_payload_b64 = encode_b64(emit_payload);
        let inline_origin_b64 = encode_b64(&INLINE_EMIT_ORIGIN);

        let logs = [
            format!("Program {BALLISTA} invoke [1]"),
            format!("Program {BALLISTA} invoke [2]"),
            format!("Program {JUPITER} invoke [3]"),
            format!("Program data: {event_b64}"),
            format!("Program {JUPITER} success"),
            format!("Program data: {emit_origin_b64} {emit_payload_b64}"),
            format!("Program data: {inline_origin_b64} {emit_payload_b64}"),
            format!("Program data: {grant_emit_origin_b64} {emit_payload_b64}"),
            "Program log: data: not a data line".to_owned(),
            format!("Program return: {BALLISTA} BwAAAAAAAAA="),
            format!("Program {BALLISTA} consumed 1466 of 1397452 compute units"),
            format!("Program {BALLISTA} success"),
            format!("Program data: {event_b64}"),
            format!("Program data: {grant_event_b64}"),
            format!("Program {BALLISTA} success"),
        ];
        let lines = program_data(&logs).unwrap();
        let attributed: Vec<(Pubkey, usize, usize)> = lines
            .iter()
            .map(|line| (line.program, line.height, line.invocation))
            .collect();
        assert_eq!(
            attributed,
            [
                (key(JUPITER), 3, 2),
                (key(BALLISTA), 2, 1),
                (key(BALLISTA), 2, 1),
                (key(BALLISTA), 2, 1),
                (key(BALLISTA), 1, 0),
                (key(BALLISTA), 1, 0),
            ]
        );
        let ballista = key(BALLISTA);
        let outputs: Vec<_> = lines
            .iter()
            .map(|line| line.ballista_output(&ballista))
            .collect();
        let run_event = decode_run_event(&event_raw).unwrap();
        let grant_run_event = decode_run_event(&grant_event_raw).unwrap();
        assert_eq!(
            outputs,
            [
                None,
                Some(BallistaOutput::Emit(EmitEvent {
                    origin: RunOrigin::Stored,
                    template_address: Some(template_address),
                    grant_address: None,
                    data: emit_payload,
                })),
                Some(BallistaOutput::Emit(EmitEvent {
                    origin: RunOrigin::Inline,
                    template_address: None,
                    grant_address: None,
                    data: emit_payload,
                })),
                Some(BallistaOutput::Emit(EmitEvent {
                    origin: RunOrigin::Grant,
                    template_address: Some(template_address),
                    grant_address: Some(grant_address),
                    data: emit_payload,
                })),
                Some(BallistaOutput::RunEvent(run_event)),
                Some(BallistaOutput::RunEvent(grant_run_event)),
            ],
            "Jupiter's copy of the event is not Ballista's"
        );
    }

    #[test]
    fn failed_invocation_tracks_nested_stack_height() {
        let logs = [
            format!("Program {BALLISTA} invoke [1]"),
            format!("Program {BALLISTA} invoke [2]"),
            format!("Program {BALLISTA} failed: custom program error: 0x31782"),
            format!("Program {BALLISTA} failed: custom program error: 0x31782"),
        ];
        let failed = failed_invocation(&logs).unwrap();
        assert_eq!(
            failed,
            FailedInvocation {
                program: key(BALLISTA),
                height: 2,
                invocation: 1,
            }
        );
        assert_eq!(failed_program(&logs), Some(key(BALLISTA)));
        assert_eq!(
            decode_ballista_failure((3 << 16) | 6018, &logs, &key(BALLISTA))
                .unwrap()
                .name,
            "RequirementFailed"
        );
        assert_eq!(
            decode_ballista_failure((3 << 16) | 6018, &logs, &key(JUPITER)),
            None
        );
    }

    #[test]
    fn logs_that_do_not_nest_are_refused() {
        let invoke = |height: usize| format!("Program {BALLISTA} invoke [{height}]");
        let jupiter_success = format!("Program {JUPITER} success");
        let cases: [(Vec<String>, LogError); 6] = [
            (
                vec!["Program data: AQI=".into()],
                LogError::OutsideEveryInvocation(0),
            ),
            (vec![invoke(2)], LogError::SkipsALevel(0)),
            (vec![invoke(1), invoke(3)], LogError::SkipsALevel(1)),
            (
                vec![invoke(1), jupiter_success.clone()],
                LogError::NotTheInnermost(1),
            ),
            (vec![jupiter_success], LogError::NotTheInnermost(0)),
            (
                vec![invoke(1), "Program data: !!!".into()],
                LogError::NotBase64(1),
            ),
        ];
        for (logs, error) in cases {
            assert_eq!(program_data(&logs), Err(error), "{logs:?}");
        }
    }

    #[test]
    fn a_ballista_line_is_a_bev2_event_a_two_slice_emit_or_neither() {
        let ballista = key(BALLISTA);
        let tpl = Pubkey::new_from_array([9u8; 32]);
        let grant = Pubkey::new_from_array([0x55u8; 32]);
        let mut grant_origin = Vec::with_capacity(GRANT_EMIT_ORIGIN_LEN);
        grant_origin.extend_from_slice(tpl.as_ref());
        grant_origin.extend_from_slice(grant.as_ref());
        let line = |fields: &[&[u8]]| ProgramDataLine {
            program: ballista,
            height: 1,
            invocation: 0,
            fields: fields.iter().map(|field| field.to_vec()).collect(),
        };
        assert_eq!(
            line(&[tpl.as_ref(), b"PAID"]).ballista_output(&ballista),
            Some(BallistaOutput::Emit(EmitEvent {
                origin: RunOrigin::Stored,
                template_address: Some(tpl),
                grant_address: None,
                data: b"PAID",
            }))
        );
        assert_eq!(
            line(&[b"INLINE", b"PAID"]).ballista_output(&ballista),
            Some(BallistaOutput::Emit(EmitEvent {
                origin: RunOrigin::Inline,
                template_address: None,
                grant_address: None,
                data: b"PAID",
            }))
        );
        assert_eq!(
            line(&[grant_origin.as_slice(), b"PAID"]).ballista_output(&ballista),
            Some(BallistaOutput::Emit(EmitEvent {
                origin: RunOrigin::Grant,
                template_address: Some(tpl),
                grant_address: Some(grant),
                data: b"PAID",
            }))
        );
        assert_eq!(
            line(&[b"PAID"]).ballista_output(&ballista),
            None,
            "single-slice non-BEV2 is not a BVM2 emit"
        );
        assert_eq!(
            line(&[tpl.as_ref(), b"PAI"]).ballista_output(&ballista),
            None,
            "shorter than any emit tag"
        );
        assert_eq!(
            line(&[tpl.as_ref(), b"BEV2"]).ballista_output(&ballista),
            None,
            "BEV prefix forbidden in emit"
        );
        assert_eq!(
            line(&[b"BAD_ORIGIN", b"PAID"]).ballista_output(&ballista),
            None,
            "invalid origin slice"
        );
        assert_eq!(line(&[]).ballista_output(&ballista), None);
        assert_eq!(
            line(&[tpl.as_ref(), b"PAID"]).ballista_output(&key(JUPITER)),
            None,
            "another deployment"
        );
    }
}
