//! Local, single-device replay. A recording cannot be used for a live session.
pub use beambench_galvo::bsl::classic::simulate;
use beambench_galvo::bsl::classic::{Replay, Report};
use serde::Deserialize;
use std::io::{BufRead, Read};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    us: u64,
    endpoint: u8,
    direction: String,
    hex: String,
}

/// One JSON frame per line, using the fields in a USB recording. Bound each
/// line independently so long recordings need never fit in memory.
pub fn replay(mut reader: impl BufRead) -> Result<Report, String> {
    const MAX_LINE: u64 = 4 * 1024 * 1024 + 1024;
    let mut replay = Replay::default();
    let mut last = None;
    let mut line = Vec::new();
    for number in 1u64.. {
        line.clear();
        let len = reader
            .by_ref()
            .take(MAX_LINE)
            .read_until(b'\n', &mut line)
            .map_err(|_| format!("Cannot read frame {number}"))?;
        if len == 0 {
            break;
        }
        let invalid = || format!("Invalid USB frame at line {number}");
        if len as u64 == MAX_LINE {
            return Err(invalid());
        }
        let frame: Frame = serde_json::from_slice(&line).map_err(|_| invalid())?;
        if last.is_some_and(|us| us > frame.us)
            || frame.endpoint & 0x70 != 0
            || frame.direction
                != if frame.endpoint & 128 == 0 {
                    "out"
                } else {
                    "in"
                }
            || frame.hex.is_empty()
            || !frame.hex.len().is_multiple_of(2)
            || !frame.hex.is_ascii()
        {
            return Err(invalid());
        }
        let bytes = frame
            .hex
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let [a, b] = [pair[0] as char, pair[1] as char];
                Ok(((a.to_digit(16).ok_or_else(invalid)? << 4)
                    | b.to_digit(16).ok_or_else(invalid)?) as u8)
            })
            .collect::<Result<Vec<_>, String>>()?;
        replay.observe(frame.us, frame.endpoint, &bytes);
        last = Some(frame.us);
    }
    if last.is_none() {
        return Err("Empty recording".into());
    }
    Ok(replay.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_replay_requires_consistent_complete_frames() {
        let request = r#"{"us":1,"endpoint":6,"direction":"out","hex":"010500000000000000000000"}"#;
        let reply = r#"{"us":2,"endpoint":136,"direction":"in","hex":"010500000000000000000000"}"#;
        let trace = format!("{request}\n{reply}");
        let report = replay(trace.as_bytes()).unwrap();
        assert_eq!(report.observations["stop_exact_echo"], 1);
        for broken in [
            String::new(),
            trace.replace("{", r#"{"device":1,"#),
            trace.replace("136", "6"),
            trace.replace(":2,", ":0,"),
            trace.replace("0105", "010"),
            trace.replace("0105", "zz05"),
            trace.replace("0105", "😀"),
        ] {
            assert!(replay(broken.as_bytes()).is_err());
        }
    }
}
