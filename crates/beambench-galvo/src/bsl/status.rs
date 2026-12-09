//! One read-only status transaction for the DBK2JP family. The Windows entry
//! point is restricted to the identified UNO fixture until a G3 is validated.
use serde::Serialize;
use std::io;

#[cfg(windows)]
mod windows;

#[derive(Debug, PartialEq, Serialize)]
pub struct StatusFields {
    pub free_slots: u8,
    pub inputs_high: [bool; 3],
    pub repeat_input_high: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Status {
    #[serde(flatten)]
    pub fields: StatusFields,
    pub skipped_replies: usize,
}

const REQUEST: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn parse_status(reply: &[u8]) -> io::Result<Option<StatusFields>> {
    if reply.len() != REQUEST.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Expected a 12-byte status frame, received {} bytes",
                reply.len()
            ),
        ));
    }
    if reply[..2] != REQUEST[..2] {
        return Ok(None);
    }
    let levels = reply[5];
    Ok(Some(StatusFields {
        free_slots: reply[6],
        inputs_high: [levels & 1 != 0, levels & 2 != 0, levels & 4 != 0],
        repeat_input_high: levels & 8 != 0,
    }))
}

/// Interpret one previously captured reply under the DBK2JP layout.
/// The caller establishes device, endpoint and direction from the capture.
pub fn decode_status_frame(reply: &[u8]) -> io::Result<StatusFields> {
    parse_status(reply)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Frame does not echo the status opcode",
        )
    })
}

#[cfg(any(windows, test))]
fn receive_status(mut read: impl FnMut() -> io::Result<Vec<u8>>) -> io::Result<Status> {
    for skipped_replies in 0..3 {
        if let Some(fields) = parse_status(&read()?)? {
            return Ok(Status {
                fields,
                skipped_replies,
            });
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "No matching status reply in three complete frames",
    ))
}

pub fn read_fixture_status() -> io::Result<Status> {
    #[cfg(windows)]
    {
        windows::query()
    }
    #[cfg(not(windows))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "The UNO Q fixture transport requires Windows CYUSB3",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_only_complete_matching_status_frames() {
        let mut frame = REQUEST;
        frame[5] = 0xfa;
        frame[6] = 37;
        let mut frames = [vec![0xee; 12], frame.to_vec()].into_iter();
        assert_eq!(
            receive_status(|| Ok(frames.next().unwrap())).unwrap(),
            Status {
                fields: StatusFields {
                    free_slots: 37,
                    inputs_high: [false, true, false],
                    repeat_input_high: true
                },
                skipped_replies: 1
            }
        );
        for n in [0, 1, 11, 13] {
            assert!(receive_status(|| Ok(vec![1; n])).is_err());
        }
    }

    #[test]
    fn stops_on_timeout_or_three_stale_replies() {
        let mut reads = 0;
        assert!(
            receive_status(|| {
                reads += 1;
                Ok(vec![0; 12])
            })
            .is_err()
        );
        assert_eq!(reads, 3);
        let error = receive_status(|| Err(io::ErrorKind::TimedOut.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}
