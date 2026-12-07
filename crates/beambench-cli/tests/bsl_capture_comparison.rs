use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

type BulkRecord<'a> = (u16, u16, u8, u8, &'a [u8]);

// Classic pcap, little endian, LINKTYPE_USBPCAP. Construct full bulk transfer
// records so the test exercises the installed TShark's dissector and CLI flags.
fn capture(path: &Path, records: &[BulkRecord<'_>]) {
    let mut pcap = vec![
        0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0, 0, 249, 0, 0, 0,
    ];
    for (i, &(bus, device, endpoint, completion, data)) in records.iter().enumerate() {
        let len = 27 + data.len() as u32;
        pcap.extend_from_slice(&(i as u32).to_le_bytes()); // timestamp
        pcap.extend_from_slice(&0u32.to_le_bytes());
        pcap.extend_from_slice(&len.to_le_bytes()); // captured and original lengths
        pcap.extend_from_slice(&len.to_le_bytes());
        pcap.extend_from_slice(&27u16.to_le_bytes()); // USBPcap header length
        pcap.extend_from_slice(&(i as u64).to_le_bytes()); // IRP ID
        pcap.extend_from_slice(&0u32.to_le_bytes()); // USBD_STATUS_SUCCESS
        pcap.extend_from_slice(&9u16.to_le_bytes()); // URB_FUNCTION_BULK_OR_INTERRUPT_TRANSFER
        pcap.push(completion);
        pcap.extend_from_slice(&bus.to_le_bytes());
        pcap.extend_from_slice(&device.to_le_bytes());
        pcap.extend_from_slice(&[endpoint, 3]); // endpoint and bulk transfer type
        pcap.extend_from_slice(&(data.len() as u32).to_le_bytes());
        pcap.extend_from_slice(data);
    }
    fs::write(path, pcap).unwrap();
}

fn compare(idle: &Path, status: &Path, device: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_beambench-cli"))
        .args(["machine", "compare-bsl-captures"])
        .arg(idle)
        .arg(status)
        .args(["--bus", "2", "--device", device, "--json"])
        .output()
        .unwrap()
}

#[test]
#[ignore = "requires Wireshark's tshark"]
fn compares_saved_windows_replies_and_keeps_original_frame_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let idle = dir.path().join("idle test.pcap");
    let status = dir.path().join("status test.pcap");
    capture(&idle, &[(2, 5, 0x81, 1, b"abc"), (2, 5, 0x82, 1, b"idle")]);
    capture(
        &status,
        &[
            (2, 6, 0x81, 1, b"other device"),
            (1, 5, 0x81, 1, b"other bus"),
            (2, 5, 0x01, 0, b"outbound"),
            (2, 5, 0x81, 0, b""),
            (2, 5, 0x81, 1, b"abc"),
            (2, 5, 0x81, 1, b"cba"),
            (2, 5, 0x81, 1, b"abc"),
            (2, 5, 0x81, 1, b""),
        ],
    );
    let run = compare(&idle, &status, "5");
    assert!(
        run.status.success(),
        "{} {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(report["status"]["device_frames"], 6);
    assert_eq!(report["status"]["payload_replies"], 3);
    assert_eq!(report["status"]["empty_completions"], 1);
    let replies = report["replies"].as_array().unwrap();
    assert_eq!(replies.len(), 3);
    let shared = replies.iter().find(|r| r["status"]["count"] == 2).unwrap();
    assert_eq!(
        shared["sha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(shared["idle"]["first_frame"], 1);
    assert_eq!(shared["status"]["first_frame"], 5);
    let status_only = replies.iter().find(|r| r["idle"]["count"] == 0).unwrap();
    assert_eq!(status_only["status"]["first_frame"], 6);
    let idle_only = replies.iter().find(|r| r["status"]["count"] == 0).unwrap();
    assert_eq!(idle_only["endpoint"], 0x82);
    let missing_device = compare(&idle, &status, "7");
    assert!(!missing_device.status.success());
    let error: Value = serde_json::from_slice(&missing_device.stdout).unwrap();
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("No Windows USBPcap frames")
    );
}
