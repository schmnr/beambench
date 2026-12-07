//! Compare recorded USBPcap replies without opening a controller or interpreting its protocol.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Default, Serialize)]
struct Capture {
    device_frames: u64,
    payload_replies: u64,
    empty_completions: u64,
    failed_completions: u64,
}

#[derive(Default, Serialize)]
struct Occurrences {
    count: u64,
    first_frame: Option<u64>,
}

impl Occurrences {
    fn count_and_frame(&self) -> String {
        self.first_frame
            .map_or_else(|| "0".into(), |frame| format!("{} (#{frame})", self.count))
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct ReplyKey {
    endpoint: u8,
    bytes: usize,
    sha256: String,
}

#[derive(Serialize)]
struct Reply {
    #[serde(flatten)]
    key: ReplyKey,
    idle: Occurrences,
    status: Occurrences,
}

#[derive(Serialize)]
pub(super) struct Comparison {
    bus: u16,
    device: u8,
    idle: Capture,
    status: Capture,
    replies: Vec<Reply>,
}

impl fmt::Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "USB bus {}, device {}", self.bus, self.device)?;
        for (name, c) in [("Idle", &self.idle), ("Status", &self.status)] {
            writeln!(
                f,
                "{name}: {} device frames, {} payload replies, {} empty and {} failed bulk IN completions",
                c.device_frames, c.payload_replies, c.empty_completions, c.failed_completions
            )?;
        }
        if self.idle.device_frames == 0 || self.status.device_frames == 0 {
            writeln!(
                f,
                "An empty capture contains no evidence of the selected device."
            )?;
        }
        if self.replies.is_empty() {
            return writeln!(f, "No payload replies to compare.");
        }
        writeln!(
            f,
            "Seen in      Endpoint  Bytes  Idle (first frame)  Status (first frame)  Payload SHA-256"
        )?;
        for r in &self.replies {
            let seen_in = if r.idle.count == 0 {
                "Status only"
            } else if r.status.count == 0 {
                "Idle only"
            } else {
                "Both"
            };
            writeln!(
                f,
                "{seen_in:<11}  0x{:02x}      {:>5}  {:<18}  {:<20}  {}",
                r.key.endpoint,
                r.key.bytes,
                r.idle.count_and_frame(),
                r.status.count_and_frame(),
                r.key.sha256
            )?;
        }
        Ok(())
    }
}

fn tshark() -> PathBuf {
    #[cfg(windows)]
    if let Some(dir) = std::env::var_os("ProgramFiles") {
        let installed = PathBuf::from(dir).join("Wireshark").join("tshark.exe");
        if installed.is_file() {
            return installed;
        }
    }
    PathBuf::from("tshark")
}

/// TShark handles both pcap and pcapng. Stream rows so the two recordings do
/// not have to fit in memory. Leave decoder errors on stderr for CLI users.
fn rows(
    path: &Path,
    filter: &str,
    fields: &[&str],
    mut visit: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<()> {
    let mut command = Command::new(tshark());
    command
        .args(["-n", "-r"])
        .arg(path)
        .args(["-Y", filter, "-T", "fields", "-E", "occurrence=f"]);
    for field in fields {
        command.args(["-e", field]);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("Starting Wireshark's tshark: {e}")))?;
    let reader = BufReader::new(child.stdout.take().expect("piped stdout"));
    let parsed = reader.lines().try_for_each(|line| visit(&line?));
    if parsed.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    parsed?;
    if !status.success() {
        return Err(io::Error::other(format!("tshark exited with {status}")));
    }
    Ok(())
}

fn invalid(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.into())
}

fn number(s: &str) -> io::Result<u64> {
    let n = match s.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => s.parse(),
    };
    n.map_err(|_| invalid("Unexpected numeric field from tshark"))
}

type ReplyGroups = BTreeMap<ReplyKey, Occurrences>;

fn record_reply(line: &str, counts: &mut Capture, groups: &mut ReplyGroups) -> io::Result<()> {
    let columns: Vec<_> = line.split('\t').collect();
    let [
        frame,
        endpoint,
        status,
        data_len,
        header,
        original_len,
        captured_len,
        raw,
    ] = columns.as_slice()
    else {
        return Err(invalid("Unexpected USBPcap fields from tshark"));
    };
    let frame = number(frame)?;
    if number(status)? != 0 {
        counts.failed_completions += 1;
        return Ok(());
    }
    let bytes =
        usize::try_from(number(data_len)?).map_err(|_| invalid("Invalid transfer length"))?;
    if bytes == 0 {
        counts.empty_completions += 1;
        return Ok(());
    }
    let header =
        usize::try_from(number(header)?).map_err(|_| invalid("Invalid USBPcap header length"))?;
    let truncated = || {
        invalid(format!(
            "Incomplete USBPcap payload at frame {frame}. Record with full snapshot length."
        ))
    };
    let length = header.checked_add(bytes).ok_or_else(truncated)?;
    let captured_len = number(captured_len)?;
    if number(original_len)? != captured_len || length as u64 != captured_len {
        return Err(truncated());
    }
    // @frame works even when a class dissector consumes the payload. Leave
    // the USBPcap pseudoheader (including IRP identifiers) out of the hash.
    let payload: Vec<u8> = raw
        .split(':')
        .skip(header)
        .map(|octet| {
            u8::from_str_radix(octet, 16)
                .map_err(|_| invalid(format!("Invalid octet at frame {frame}")))
        })
        .collect::<io::Result<_>>()?;
    if payload.len() != bytes {
        return Err(truncated());
    }
    let key = ReplyKey {
        endpoint: u8::try_from(number(endpoint)?)
            .map_err(|_| invalid("Invalid endpoint address"))?,
        bytes,
        sha256: format!("{:x}", Sha256::digest(&payload)),
    };
    let seen = groups.entry(key).or_default();
    seen.count += 1;
    seen.first_frame.get_or_insert(frame);
    counts.payload_replies += 1;
    Ok(())
}

fn read_capture(path: &Path, bus: u16, device: u8) -> io::Result<(Capture, ReplyGroups)> {
    // An absolute file name also prevents a literal "-" from selecting stdin.
    // Preserve ordinary Windows paths. TShark's wildcard expansion can
    // misinterpret the question mark in a canonical verbatim path prefix.
    let path = std::path::absolute(path)?;
    if !path.is_file() {
        return Err(invalid("Expected a saved capture file"));
    }
    let selected =
        format!("usb.usbpcap_header_len && usb.bus_id == {bus} && usb.device_address == {device}");
    let mut counts = Capture::default();
    let mut any_frame = false;
    let mut capture_interface = None;
    rows(
        &path,
        &format!("frame.number == 1 || ({selected})"),
        &[
            "usb.usbpcap_header_len",
            "usb.bus_id",
            "usb.device_address",
            "frame.interface_id",
        ],
        |line| {
            any_frame = true;
            let fields: Vec<_> = line.split('\t').collect();
            let [header, b, d, interface] = fields.as_slice() else {
                return Err(invalid("Unexpected USB interface fields"));
            };
            if !header.is_empty() && number(b)? == u64::from(bus) && number(d)? == u64::from(device)
            {
                if capture_interface
                    .as_deref()
                    .is_some_and(|previous| previous != *interface)
                {
                    return Err(invalid(
                        "Selected bus and device occur on multiple capture interfaces",
                    ));
                }
                capture_interface.get_or_insert_with(|| (*interface).to_owned());
                counts.device_frames += 1;
            }
            Ok(())
        },
    )?;
    let mut groups = ReplyGroups::new();
    if counts.device_frames == 0 {
        if any_frame {
            return Err(invalid(format!(
                "No Windows USBPcap frames for bus {bus}, device {device}. Check the recorded bus and address."
            )));
        }
        return Ok((counts, groups));
    }
    let filter = format!(
        "{selected} && usb.transfer_type == 3 && usb.irp_info.direction == 1 && usb.endpoint_address.direction == 1"
    );
    rows(
        &path,
        &filter,
        &[
            "frame.number",
            "usb.endpoint_address",
            "usb.usbd_status",
            "usb.data_len",
            "usb.usbpcap_header_len",
            "frame.len",
            "frame.cap_len",
            "@frame",
        ],
        |line| record_reply(line, &mut counts, &mut groups),
    )?;
    Ok((counts, groups))
}

pub(super) fn compare(
    idle_path: &Path,
    status_path: &Path,
    bus: u16,
    device: u8,
) -> io::Result<Comparison> {
    let read = |name, path| {
        read_capture(path, bus, device)
            .map_err(|e| io::Error::new(e.kind(), format!("{name} capture: {e}")))
    };
    let (idle, mut idle_groups) = read("Idle", idle_path)?;
    let (status, status_groups) = read("Status", status_path)?;
    let mut replies = Vec::new();
    for (key, status) in status_groups {
        let idle = idle_groups.remove(&key).unwrap_or_default();
        replies.push(Reply { key, idle, status });
    }
    replies.extend(idle_groups.into_iter().map(|(key, idle)| Reply {
        key,
        idle,
        status: Occurrences::default(),
    }));
    Ok(Comparison {
        bus,
        device,
        idle,
        status,
        replies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_exact_payload_on_each_endpoint_ignoring_headers() {
        let (mut c, mut g) = (Capture::default(), ReplyGroups::new());
        for (frame, ep, header, payload) in [
            (7, "81", "01", "61:62:63"),
            (10, "81", "99", "61:62:63"),
            (12, "82", "01", "61:62:63"),
            (15, "81", "99", "63:62:61"),
        ] {
            record_reply(
                &format!("{frame}\t0x{ep}\t0x00\t3\t1\t4\t4\t{header}:{payload}"),
                &mut c,
                &mut g,
            )
            .unwrap();
        }
        assert_eq!(g.len(), 3);
        assert_eq!(c.payload_replies, 4);
        let (key, seen) = g.iter().find(|(_, v)| v.count == 2).unwrap();
        assert_eq!(seen.first_frame, Some(7));
        assert_eq!(
            key.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn separates_empty_and_failed_transfers_and_rejects_partial_payloads() {
        let (mut c, mut g) = (Capture::default(), ReplyGroups::new());
        record_reply("1\t0x81\t0x0\t0\t1\t1\t1\t00", &mut c, &mut g).unwrap();
        record_reply("2\t0x81\t0xc0000001\t1\t1\t2\t2\t00:aa", &mut c, &mut g).unwrap();
        assert!(record_reply("3\t0x81\t0\t2\t1\t3\t2\t00:aa", &mut c, &mut g).is_err());
        assert_eq!(
            (c.empty_completions, c.failed_completions, c.payload_replies),
            (1, 1, 0)
        );
        assert!(g.is_empty());
    }
}
