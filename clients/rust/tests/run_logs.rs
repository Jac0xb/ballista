//! The `BVM2` log decoders on `BEV2` + 2-slice template-attributed `OP_EMIT` logs in
//! `tests/fixtures/run-logs.json`.

use ballista_sdk::{
    program_data, BallistaOutput, EmitEvent, ProgramDataLine, RunEvent, RunOrigin, ID,
};
use solana_program::pubkey::Pubkey;
use std::str::FromStr;

const FIXTURE: &str = include_str!("fixtures/run-logs.json");

fn lines(key: &str) -> Vec<&'static str> {
    let marker = format!("\"{key}\": [");
    let start = FIXTURE.find(&marker).unwrap_or_else(|| panic!("no {key}")) + marker.len();
    let body = &FIXTURE[start..];
    body[..body.find("\n  ]").unwrap()]
        .split('"')
        .skip(1)
        .step_by(2)
        .collect()
}

fn address(key: &str) -> Pubkey {
    let marker = format!("\"{key}\": \"");
    let start = FIXTURE.find(&marker).unwrap_or_else(|| panic!("no {key}")) + marker.len();
    let end = start + FIXTURE[start..].find('"').unwrap();
    Pubkey::from_str(&FIXTURE[start..end]).unwrap()
}

fn emit(tag: &[u8; 4], values: &[u64]) -> Vec<u8> {
    let mut bytes = tag.to_vec();
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// An outer run logs 2-slice `OUTR`, runs an inner template that logs 2-slice `INNR` and its
/// `BEV2` event, calls the Token program, then logs 2-slice `DONE` and its own `BEV2` event.
#[test]
fn a_nested_run_s_lines_are_told_from_the_outer_run_s() {
    let logs = lines("nested");
    assert_eq!(address("ballista"), ID);
    let found = program_data(&logs).unwrap();
    assert!(found.iter().all(|line| line.program == ID), "{found:?}");

    let outputs: Vec<(usize, usize, BallistaOutput)> = found
        .iter()
        .map(|line| {
            let output = line.ballista_output(&ID).unwrap();
            (line.height, line.invocation, output)
        })
        .collect();
    let (outr, innr, done) = (
        emit(b"OUTR", &[1]),
        emit(b"INNR", &[7]),
        emit(b"DONE", &[7, 165]),
    );
    let outer = address("outer");
    let inner = address("inner");
    fn stored_emit<'a>(template: Pubkey, data: &'a [u8]) -> BallistaOutput<'a> {
        BallistaOutput::Emit(EmitEvent {
            origin: RunOrigin::Stored,
            template_address: Some(template),
            grant_address: None,
            data,
        })
    }
    let event = |expanded, executed, template: Pubkey| RunEvent {
        version: 2,
        origin: RunOrigin::Stored,
        iterations: 0,
        expanded,
        executed,
        origin_id: template.to_bytes(),
        template_address: Some(template),
        grant_address: None,
    };
    assert_eq!(
        outputs,
        [
            (1, 0, stored_emit(outer, &outr)),
            (2, 1, stored_emit(inner, &innr)),
            (2, 1, BallistaOutput::RunEvent(event(0, 0, inner))),
            (1, 0, stored_emit(outer, &done)),
            (1, 0, BallistaOutput::RunEvent(event(2, 0b11, outer))),
        ]
    );
}

/// The `Program return:` line names the program whose invocation ended, not the one that set the
/// bytes: the outer run sets no return data, so its line holds what the Token program returned.
#[test]
fn a_run_s_return_line_can_hold_another_program_s_bytes() {
    let logs = lines("nested");
    let token = address("token");
    let returns: Vec<&str> = logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program return: "))
        .collect();
    assert_eq!(
        returns,
        [
            format!("{ID} BwAAAAAAAAA="),
            format!("{token} pQAAAAAAAAA="),
            format!("{ID} pQAAAAAAAAA="),
        ]
    );
}

/// A failed run's lines are still logged, so a reader must check that the transaction succeeded.
#[test]
fn a_failed_run_still_logs_what_came_before_the_failure() {
    let logs = lines("failed");
    let failing = address("failing");
    let found = program_data(&logs).unwrap();
    let outputs: Vec<_> = found.iter().map(|line| line.ballista_output(&ID)).collect();
    let expected = emit(b"TRY1", &[0]);
    assert_eq!(
        outputs,
        [Some(BallistaOutput::Emit(EmitEvent {
            origin: RunOrigin::Stored,
            template_address: Some(failing),
            grant_address: None,
            data: &expected,
        }))]
    );
}

/// Logs cut at Solana's limit parse up to the cut, so a reader that needs every event checks for
/// the `Log truncated` line itself.
#[test]
fn cut_logs_parse_up_to_the_cut() {
    let logs = lines("nested");
    let whole = program_data(&logs).unwrap();
    let mut cut = logs[..6].to_vec();
    cut.push("Log truncated");
    let before: Vec<ProgramDataLine> = whole[..3].to_vec();
    assert_eq!(program_data(&cut), Ok(before.clone()));
    assert_eq!(program_data(&logs[..6]), Ok(before));
}
