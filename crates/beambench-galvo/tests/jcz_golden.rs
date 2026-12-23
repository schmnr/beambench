//! The JCZ backend compared byte for byte with the open reference.
//!
//! The files under `tests/jcz_golden/` are transcripts recorded from the
//! MIT-licensed MeerK40t galvo controller (commit 76106c5) by
//! `tests/jcz_golden/generate.py`, with its USB connection replaced by a
//! recorder that answers every read with "ready, not busy". Each line is a
//! write (`W`, 12 or 3072 bytes) or the reply that was returned (`R`).
//!
//! The same jobs are run here through the Rust session against the same
//! kind of recorder. Matching transcripts mean the encoding, the command
//! order and the exchange order are the reference's. They do not show how a
//! physical board behaves.

use std::io;
use std::time::Duration;

use beambench_core::galvo::GalvoTiming;
use beambench_galvo::jcz::correction::JczCorrectionTable;
use beambench_galvo::jcz::io::JczUsbIo;
use beambench_galvo::jcz::list::{JczJob, JczListConfig, JczSourceMode, build_jcz_job};
use beambench_galvo::jcz::protocol::JczUnits;
use beambench_galvo::jcz::session::{JczSession, JczSessionConfig, JczStopOutcome};
use beambench_galvo::{FieldPoint, GalvoCommand, GalvoCommandList, GalvoListParams};
use sha2::{Digest, Sha256};

/// Records every write and answers every read with "ready, not busy".
#[derive(Default)]
struct Recorder {
    log: Vec<String>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl JczUsbIo for Recorder {
    fn write(&mut self, data: &[u8], _timeout: Duration) -> io::Result<()> {
        self.log.push(format!("W {}", hex(data)));
        Ok(())
    }

    fn read_reply(&mut self, _timeout: Duration) -> io::Result<[u8; 8]> {
        let reply = [0, 0, 0, 0, 0, 0, 0x20, 0];
        self.log.push(format!("R {}", hex(&reply)));
        Ok(reply)
    }
}

fn golden(name: &str) -> Vec<String> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/jcz_golden")
        .join(format!("{name}.txt"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("missing {}: {error}", path.display()))
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Compare transcripts line by line so a mismatch names the exchange.
fn assert_transcript(name: &str, actual: &[String], expected: &[String]) {
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(
            actual, expected,
            "`{name}` differs from the reference at line {index}"
        );
    }
    assert_eq!(
        actual.len(),
        expected.len(),
        "`{name}` has a different number of exchanges than the reference"
    );
}

fn list_config(source: JczSourceMode) -> JczListConfig {
    JczListConfig {
        inactive_port: 0,
        units: JczUnits {
            units_per_mm: 65_534.0 / 100.0,
        },
        source,
        pointer_port_bit: 8,
        open_mo_delay_us: 8_000,
        frame_timing: GalvoTiming::default(),
        start: FieldPoint::CENTRE,
    }
}

fn params(
    power_percent: f64,
    mark_speed_mm_s: f64,
    frequency_khz: f64,
    pulse_width_ns: Option<u32>,
) -> GalvoListParams {
    GalvoListParams {
        source_index: 0,
        power_percent,
        mark_speed_mm_s,
        frequency_khz,
        pulse_width_ns,
        timing: GalvoTiming::default(),
    }
}

fn point(x: u16, y: u16) -> FieldPoint {
    FieldPoint::new(x, y)
}

fn job(commands: Vec<GalvoCommand>, source: JczSourceMode) -> JczJob {
    build_jcz_job(&GalvoCommandList { commands }, &list_config(source)).unwrap()
}

/// A session that is initialized, with the recorder's log emptied.
fn ready(source: JczSourceMode) -> JczSession<Recorder> {
    let mut session =
        JczSession::connect(Recorder::default(), JczSessionConfig::new(source)).unwrap();
    session.initialize(None).unwrap();
    session.io_mut().log.clear();
    session
}

fn run(source: JczSourceMode, job: JczJob) -> Vec<String> {
    let mut session = ready(source);
    session.start(job).unwrap();
    for _ in 0..100_000 {
        if session.advance().unwrap().completed {
            return session.into_io().log;
        }
    }
    panic!("job did not finish");
}

fn rectangle() -> Vec<GalvoCommand> {
    vec![
        GalvoCommand::set_parameters(params(40.0, 1000.0, 30.0, None)),
        GalvoCommand::Jump(point(0x4000, 0x4000)),
        GalvoCommand::Mark(point(0xC000, 0x4000)),
        GalvoCommand::Mark(point(0xC000, 0xC000)),
        GalvoCommand::Mark(point(0x4000, 0xC000)),
        GalvoCommand::Mark(point(0x4000, 0x4000)),
        GalvoCommand::End,
    ]
}

#[test]
fn identity_and_initialization() {
    let mut session = JczSession::connect(
        Recorder::default(),
        JczSessionConfig::new(JczSourceMode::Fiber),
    )
    .unwrap();
    session.initialize(None).unwrap();
    assert_transcript("init_fiber", &session.into_io().log, &golden("init_fiber"));
}

#[test]
fn marked_rectangle_fiber() {
    let actual = run(JczSourceMode::Fiber, job(rectangle(), JczSourceMode::Fiber));
    assert_transcript(
        "marked_rectangle_fiber",
        &actual,
        &golden("marked_rectangle_fiber"),
    );
}

#[test]
fn hatch_fill_with_mopa_pulse_width() {
    let mut commands = vec![GalvoCommand::set_parameters(params(
        30.0,
        2000.0,
        30.0,
        Some(100),
    ))];
    for (from, to) in [
        ((0x4000, 0x8000), (0x6667, 0x8000)),
        ((0x9999, 0x8000), (0xC000, 0x8000)),
        ((0xC000, 0x8148), (0x9999, 0x8148)),
        ((0x6667, 0x8148), (0x4000, 0x8148)),
        ((0x4000, 0x828F), (0xC000, 0x828F)),
    ] {
        commands.push(GalvoCommand::Jump(point(from.0, from.1)));
        commands.push(GalvoCommand::Mark(point(to.0, to.1)));
    }
    commands.push(GalvoCommand::End);
    let actual = run(JczSourceMode::Fiber, job(commands, JczSourceMode::Fiber));
    assert_transcript("hatch_fill_mopa", &actual, &golden("hatch_fill_mopa"));
}

#[test]
fn two_parameter_sets_fiber() {
    let commands = vec![
        GalvoCommand::set_parameters(params(40.0, 1000.0, 30.0, None)),
        GalvoCommand::Jump(point(0x4000, 0x4000)),
        GalvoCommand::Mark(point(0xC000, 0x4000)),
        GalvoCommand::set_parameters(params(80.0, 500.0, 60.0, None)),
        GalvoCommand::Jump(point(0x4000, 0x8000)),
        GalvoCommand::Mark(point(0xC000, 0x8000)),
        GalvoCommand::End,
    ];
    let actual = run(JczSourceMode::Fiber, job(commands, JczSourceMode::Fiber));
    assert_transcript(
        "two_parameter_sets_fiber",
        &actual,
        &golden("two_parameter_sets_fiber"),
    );
}

#[test]
fn marked_line_co2() {
    let commands = vec![
        GalvoCommand::set_parameters(params(40.0, 1000.0, 20.0, None)),
        GalvoCommand::Jump(point(0x4000, 0x4000)),
        GalvoCommand::Mark(point(0xC000, 0x4000)),
        GalvoCommand::End,
    ];
    let actual = run(JczSourceMode::Co2, job(commands, JczSourceMode::Co2));
    assert_transcript("marked_line_co2", &actual, &golden("marked_line_co2"));
}

#[test]
fn framed_rectangle() {
    let commands = vec![
        GalvoCommand::Pointer { on: true },
        GalvoCommand::Jump(point(0x4000, 0x4000)),
        GalvoCommand::Jump(point(0xC000, 0x4000)),
        GalvoCommand::Jump(point(0xC000, 0xC000)),
        GalvoCommand::Jump(point(0x4000, 0xC000)),
        GalvoCommand::Jump(point(0x4000, 0x4000)),
        GalvoCommand::Pointer { on: false },
        GalvoCommand::End,
    ];
    let actual = run(JczSourceMode::Fiber, job(commands, JczSourceMode::Fiber));
    assert_transcript("framed_rectangle", &actual, &golden("framed_rectangle"));
}

#[test]
fn a_fill_longer_than_three_packets() {
    let mut commands = vec![GalvoCommand::set_parameters(params(
        40.0, 1000.0, 30.0, None,
    ))];
    for row in 0..400_u16 {
        let y = 0x4000 + row * 16;
        commands.push(GalvoCommand::Jump(point(0x4000, y)));
        commands.push(GalvoCommand::Mark(point(0xC000, y)));
    }
    commands.push(GalvoCommand::End);
    let actual = run(JczSourceMode::Fiber, job(commands, JczSourceMode::Fiber));
    assert_transcript("long_fill_fiber", &actual, &golden("long_fill_fiber"));
}

#[test]
fn stop_before_the_list_was_sent() {
    let mut session = ready(JczSourceMode::Fiber);
    session
        .start(job(rectangle(), JczSourceMode::Fiber))
        .unwrap();
    // Reset the list, raise the marking bit, open the source: the point at
    // which the reference transcript was aborted.
    for _ in 0..3 {
        session.advance().unwrap();
    }
    assert_eq!(session.stop(), JczStopOutcome::Stopped);
    let actual = session.into_io().log;
    let expected = golden("abort_mid_list");
    // The reference's stop, exchange for exchange.
    assert_transcript("abort_mid_list", &actual[..expected.len()], &expected);
    // Then one thing the reference does not do: ask the board whether it is
    // idle before reporting the stop as done.
    assert_eq!(
        &actual[expected.len()..],
        [
            "W 070000000000000000000000".to_owned(),
            "R 0000000000002000".to_owned()
        ]
    );
}

#[test]
fn pause_and_resume() {
    let mut session = ready(JczSourceMode::Fiber);
    session
        .start(job(rectangle(), JczSourceMode::Fiber))
        .unwrap();
    session.advance().unwrap();
    session.io_mut().log.clear();
    session.pause().unwrap();
    session.resume().unwrap();
    assert_transcript(
        "pause_resume",
        &session.into_io().log,
        &golden("pause_resume"),
    );
}

#[test]
fn correction_table_upload() {
    // The same synthetic table the reference script uploads.
    let entries = (0..4225_i32)
        .map(|index| {
            let (row, column) = (index / 65, index % 65);
            let word = |value: i32| (if value >= 0 { value } else { -value + 0x8000 }) as u16;
            [word(index % 300 - 150), word(column * 3 - row * 2)]
        })
        .collect::<Vec<_>>();
    let table = JczCorrectionTable::from_entries(entries).unwrap();

    let mut session = JczSession::connect(
        Recorder::default(),
        JczSessionConfig::new(JczSourceMode::Fiber),
    )
    .unwrap();
    session.initialize(Some(&table)).unwrap();
    let log = session.into_io().log;
    let start = log
        .iter()
        .position(|line| line.starts_with("W 1500"))
        .expect("the upload starts with the table command");
    let end = log
        .iter()
        .rposition(|line| line.starts_with("W 1000"))
        .expect("the upload has correction lines");
    let upload = &log[start..=end];

    let expected = golden("correction_table");
    assert_eq!(&upload[..4], &expected[..4]);
    assert_eq!(&upload[upload.len() - 2..], &expected[4..6]);
    assert_eq!(expected[6], format!("LINES {}", upload.len()));
    let digest = Sha256::digest(format!("{}\n", upload.join("\n")).as_bytes());
    assert_eq!(expected[7], format!("SHA256 {}", hex(&digest)));
    // Everything around the upload is the ordinary initialization.
    let mut without_upload = log[..start].to_vec();
    without_upload.extend_from_slice(&[
        "W 150000000000000000000000".to_owned(),
        "R 0000000000002000".to_owned(),
    ]);
    without_upload.extend_from_slice(&log[end + 1..]);
    assert_transcript("init_fiber", &without_upload, &golden("init_fiber"));
}
