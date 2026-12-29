//! Aliencell Wi-Fi backend compared byte for byte against the MIT reference fixtures.
//!
//! The files under `tests/aliencell_golden/` were generated offline by running
//! unmodified MIT-licensed PiLight modules (`crates/core/src/aliencell.rs` and
//! `src-tauri/src/aliencell.rs`, commit `1aed62f8f55d35d440b793a7b6bc4a7a41de14e7`).
//! This test suite runs completely standalone with zero dependency on PiLight.
//!
//! Matching golden fixtures proves wire, archive, multipart upload, MD5, and
//! camera-stitching parity against the reference. It does NOT replace physical
//! hardware validation.

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use beambench_aliencell::mock::VirtualAliencell;
use beambench_aliencell::protocol::{
    ZMTP_FLAG_COMMAND, ZMTP_FLAG_LONG, ZMTP_FLAG_MORE, encode_reply, event_codes, read_device_info,
};
use beambench_aliencell::{
    AlInstruction, AlJobMeta, AlMove, AliencellClient, AliencellError, AliencellMachineState,
    AliencellNetConfig, AliencellSession, AliencellStopOutcome, EVENT_REFUSED,
    FRAME_FEED_MM_PER_MIN, PHOTO_JOIN_X, PHOTO_LEFT, PHOTO_RIGHT, Val, ZmtpSocket, al_info,
    bed_to_photo, border_gcode, build_al, decode, encode, job_bounds, md5_hex, photo_over_bed,
    photos_to_bed, work_gcode,
};
use image::codecs::jpeg::JpegEncoder;
use image::{Rgb, RgbImage};
use sha2::{Digest, Sha256};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn read_golden(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/aliencell_golden")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("missing golden fixture {}: {err}", path.display()))
}

fn parse_kv_lines(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("===") {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(' ') {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

fn parse_sections(content: &str) -> HashMap<String, String> {
    let mut sections = HashMap::new();
    let mut current_name: Option<String> = None;
    let mut current_buf = String::new();
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("=== ")
            && let Some(name) = rest.strip_suffix(" ===")
        {
            if let Some(prev) = current_name.replace(name.to_string()) {
                sections.insert(prev, std::mem::take(&mut current_buf));
            }
            continue;
        }
        if current_name.is_some() {
            current_buf.push_str(line);
            current_buf.push('\n');
        }
    }
    if let Some(prev) = current_name {
        sections.insert(prev, current_buf);
    }
    sections
}

fn zmtp_frame_bytes(flags: u8, body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(body.len() + 9);
    if body.len() > 255 {
        frame.push(flags | ZMTP_FLAG_LONG);
        frame.extend_from_slice(&(body.len() as u64).to_be_bytes());
    } else {
        frame.push(flags & !ZMTP_FLAG_LONG);
        frame.push(body.len() as u8);
    }
    frame.extend_from_slice(body);
    frame
}

fn zmtp_req_wire(body: &[u8]) -> Vec<u8> {
    let mut out = zmtp_frame_bytes(ZMTP_FLAG_MORE, &[]);
    out.extend_from_slice(&zmtp_frame_bytes(0x00, body));
    out
}

fn read_raw_zmtp_frame(stream: &mut TcpStream) -> (u8, Vec<u8>, Vec<u8>) {
    let mut raw = Vec::new();
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).unwrap();
    raw.extend_from_slice(&head);
    let flags = head[0];
    let len = if flags & ZMTP_FLAG_LONG != 0 {
        let mut rest = [0u8; 7];
        stream.read_exact(&mut rest).unwrap();
        raw.extend_from_slice(&rest);
        let mut len_bytes = [0u8; 8];
        len_bytes[0] = head[1];
        len_bytes[1..8].copy_from_slice(&rest);
        u64::from_be_bytes(len_bytes) as usize
    } else {
        head[1] as usize
    };
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body).unwrap();
    raw.extend_from_slice(&body);
    (flags, body, raw)
}

fn server_greeting() -> Vec<u8> {
    let mut g = vec![0xff, 0, 0, 0, 0, 0, 0, 0, 1, 0x7f, 3, 1];
    g.extend_from_slice(b"NULL");
    g.resize(64, 0);
    g
}

fn server_ready(socket_type: &str) -> Vec<u8> {
    let mut ready = vec![5u8];
    ready.extend_from_slice(b"READY\x0bSocket-Type");
    ready.extend_from_slice(&(socket_type.len() as u32).to_be_bytes());
    ready.extend_from_slice(socket_type.as_bytes());
    zmtp_frame_bytes(ZMTP_FLAG_COMMAND, &ready)
}

fn encode_events_raw(codes: &[i32]) -> Vec<u8> {
    let mut data_val = Vec::with_capacity(2 + codes.len() * 4);
    data_val.extend_from_slice(&(codes.len() as u16).to_le_bytes());
    for &c in codes {
        data_val.extend_from_slice(&c.to_le_bytes());
    }
    let mut events_obj = Vec::new();
    events_obj.extend_from_slice(&1u16.to_le_bytes());
    events_obj.extend_from_slice(&(b"d.data".len() as u16).to_le_bytes());
    events_obj.extend_from_slice(b"d.data");
    events_obj.extend_from_slice(&(data_val.len() as u16).to_le_bytes());
    events_obj.extend_from_slice(&data_val);

    let mut out = Vec::new();
    let name = b"Events";
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(b"d.events".len() as u16).to_le_bytes());
    out.extend_from_slice(b"d.events");
    out.extend_from_slice(&(events_obj.len() as u16).to_le_bytes());
    out.extend_from_slice(&events_obj);
    out
}

fn replace_bytes(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack[i..].starts_with(needle) {
            out.extend_from_slice(replacement);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

fn meta() -> AlJobMeta {
    AlJobMeta {
        laser_model: "X1-PW20-01".into(),
        laser_watts: 20.0,
        bed_width_mm: 610.0,
        bed_height_mm: 465.0,
        date: "2026-12-08".into(),
        time: "09:52:28".into(),
        software_version: "test".into(),
    }
}

fn vector_rect_instructions() -> Vec<AlInstruction> {
    let (x, y, w, h) = (251.981293, 239.34111, 47.032715, 36.771011);
    let mv = |x, y, rapid: bool| {
        AlInstruction::Move(AlMove {
            x,
            y,
            power: if rapid { 0.0 } else { 0.273 },
            feed: if rapid { 6000.0 } else { 24000.0 },
            rapid,
        })
    };
    vec![
        mv(x, y, true),
        mv(x + w, y, false),
        mv(x + w, y + h, false),
        mv(x, y + h, false),
        mv(x, y, false),
    ]
}

fn mixed_raster_vector_instructions() -> Vec<AlInstruction> {
    let mut out = Vec::new();
    let raster_feed = 7200.0;
    let rapid_feed = 6000.0;
    for row in 0..5 {
        let y = 120.333333 + f64::from(row) * 5.1234567;
        let x_left = 100.123456;
        let x_mid1 = 112.456789;
        let x_mid2 = 128.789123;
        let x_right = 140.987654;
        if row % 2 == 0 {
            out.push(AlInstruction::Move(AlMove {
                x: x_left,
                y,
                power: 0.0,
                feed: rapid_feed,
                rapid: true,
            }));
            out.push(AlInstruction::Move(AlMove {
                x: x_mid1,
                y,
                power: 0.0,
                feed: raster_feed,
                rapid: false,
            }));
            out.push(AlInstruction::Move(AlMove {
                x: x_mid2,
                y,
                power: 0.15,
                feed: raster_feed,
                rapid: false,
            }));
            out.push(AlInstruction::Move(AlMove {
                x: x_right,
                y,
                power: 0.455,
                feed: raster_feed,
                rapid: false,
            }));
        } else {
            out.push(AlInstruction::Move(AlMove {
                x: x_right,
                y,
                power: 0.0,
                feed: rapid_feed,
                rapid: true,
            }));
            out.push(AlInstruction::Move(AlMove {
                x: x_mid2,
                y,
                power: 0.0,
                feed: raster_feed,
                rapid: false,
            }));
            out.push(AlInstruction::Move(AlMove {
                x: x_mid1,
                y,
                power: 0.455,
                feed: raster_feed,
                rapid: false,
            }));
            out.push(AlInstruction::Move(AlMove {
                x: x_left,
                y,
                power: 0.15,
                feed: raster_feed,
                rapid: false,
            }));
        }
    }

    let (x0, y0, x1, y1) = (95.0, 115.0, 145.678, 155.432);
    let cut_feed = 900.0;
    for (x, y, power, feed, rapid) in [
        (x0, y0, 0.0, rapid_feed, true),
        (x1, y0, 0.85, cut_feed, false),
        (x1, y1, 0.85, cut_feed, false),
        (x0, y1, 0.85, cut_feed, false),
        (x0, y0, 0.85, cut_feed, false),
    ] {
        out.push(AlInstruction::Move(AlMove {
            x,
            y,
            power,
            feed,
            rapid,
        }));
    }
    out
}

fn assert_al_archive_matches_golden(fixture_name: &str, instructions: &[AlInstruction]) {
    let expected = parse_sections(&read_golden(fixture_name));
    let m = meta();
    let bounds = job_bounds(instructions).expect("non-empty bounds");

    let actual_bounds = format!(
        "x0={:.6} y0={:.6} x1={:.6} y1={:.6} w={:.6} h={:.6}\n",
        bounds.x0,
        bounds.y0,
        bounds.x1,
        bounds.y1,
        bounds.width(),
        bounds.height()
    );
    assert_eq!(actual_bounds, expected["BOUNDS"], "{fixture_name} BOUNDS");

    let actual_border = border_gcode(bounds.width(), bounds.height(), FRAME_FEED_MM_PER_MIN);
    assert_eq!(
        actual_border, expected["BORDER_GCODE"],
        "{fixture_name} BORDER_GCODE"
    );

    let actual_work = work_gcode(instructions, &bounds);
    // Leave the lid interlock under controller control, including during parking.
    assert!(!actual_work.contains("DISABLE_LID_DETECTION"));
    assert_eq!(
        actual_work,
        expected["WORK_GCODE"].replace("DISABLE_LID_DETECTION\n", ""),
        "{fixture_name} WORK_GCODE"
    );

    // Only intentional difference in al_info.json is `software_product`: "Beam Bench" vs "PiLight".
    let actual_info = al_info(instructions, &m, &bounds);
    let expected_info = expected["AL_INFO_JSON"].trim_end().replace(
        "\"software_product\": \"PiLight\"",
        "\"software_product\": \"Beam Bench\"",
    );
    assert_eq!(actual_info, expected_info, "{fixture_name} AL_INFO_JSON");

    let al_zip = build_al(instructions, &m).expect("build_al");
    assert_eq!(&al_zip[..4], b"PK\x03\x04");
    let mut archive = zip::ZipArchive::new(Cursor::new(&al_zip)).expect("valid ZIP");

    let mut members = String::new();
    let mut png_manifest = String::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let method = format!("{:?}", entry.compression());
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        members.push_str(&format!("{name} {method}\n"));
        match name.as_str() {
            "work.gcode" => assert_eq!(String::from_utf8(bytes).unwrap(), actual_work),
            "border.gcode" => assert_eq!(String::from_utf8(bytes).unwrap(), actual_border),
            "al_info.json" => assert_eq!(String::from_utf8(bytes).unwrap(), actual_info),
            _ if name.ends_with(".png") => {
                let img = image::load_from_memory(&bytes).unwrap().to_rgba8();
                let ink = img.pixels().filter(|p| p.0[3] > 0).count();
                png_manifest.push_str(&format!(
                    "{name} {}x{} ink={} rgba_sha256={}\n",
                    img.width(),
                    img.height(),
                    ink,
                    sha256_hex(img.as_raw())
                ));
            }
            other => panic!("unexpected ZIP member {other}"),
        }
    }
    assert_eq!(
        members, expected["ZIP_MEMBERS"],
        "{fixture_name} ZIP_MEMBERS"
    );
    assert_eq!(
        png_manifest, expected["PNG_MANIFEST"],
        "{fixture_name} PNG_MANIFEST"
    );
}

#[test]
fn zmtp_codec_and_fields_match_golden() {
    let content = read_golden("zmtp_codec_and_fields.txt");
    let expected = parse_kv_lines(&content);
    let expected_rpcs: Vec<String> = content
        .lines()
        .filter(|l| l.starts_with("RPC "))
        .map(str::to_owned)
        .collect();

    assert_eq!(
        format!("0x{EVENT_REFUSED:06x}"),
        expected["EVENT_REFUSED"],
        "EVENT_REFUSED constant"
    );

    // 1) Verify ZMTP 3.1 NULL greeting, REQ READY, send_request LONG framing, and PING/PONG.
    let who = "639c61e4-7c0f-4929-8dbc-535d5e6d6ad6";
    let walk_border_body = encode(
        "WalkBorder",
        &[
            (
                "d.base".into(),
                Val::Obj(vec![
                    ("d.from_who".into(), Val::Str(who.into())),
                    ("d.to_who".into(), Val::Str(who.into())),
                    ("d.req_id".into(), Val::Str("1a255ecfd2335efba".into())),
                ]),
            ),
            (
                "d.start_x".into(),
                Val::F64(f64::from_le_bytes([
                    0x8f, 0xc2, 0xf5, 0x28, 0x5c, 0x7f, 0x6f, 0x40,
                ])),
            ),
            (
                "d.start_y".into(),
                Val::F64(f64::from_le_bytes([
                    0x7b, 0x14, 0xae, 0x47, 0xe1, 0xea, 0x6d, 0x40,
                ])),
            ),
            ("d.store_type".into(), Val::I32(0)),
            (
                "d.file_path".into(),
                Val::Str("/mnt/UDISK/al_files/border.gcode".into()),
            ),
            ("d.work_mode".into(), Val::I32(1)),
        ],
    );
    assert_eq!(hex(&walk_border_body), expected["BODY_WALK_BORDER"]);
    assert_eq!(
        hex(&zmtp_req_wire(&walk_border_body)),
        expected["ZMTP_REQ_WALK_BORDER"]
    );

    let l_req = TcpListener::bind("127.0.0.1:0").unwrap();
    let port_req = l_req.local_addr().unwrap().port();
    let rec = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let rec_srv = Arc::clone(&rec);
    let srv_req = thread::spawn(move || {
        let (mut s, _) = l_req.accept().unwrap();
        let mut greeting = [0u8; 64];
        s.read_exact(&mut greeting).unwrap();
        rec_srv
            .lock()
            .unwrap()
            .insert("ZMTP_GREETING".into(), hex(&greeting));
        s.write_all(&server_greeting()).unwrap();

        let (flags, _, raw_ready) = read_raw_zmtp_frame(&mut s);
        assert_eq!(flags, ZMTP_FLAG_COMMAND);
        rec_srv
            .lock()
            .unwrap()
            .insert("ZMTP_READY_REQ".into(), hex(&raw_ready));
        s.write_all(&server_ready("ROUTER")).unwrap();

        let (_, _, raw_delim) = read_raw_zmtp_frame(&mut s);
        let (_, _, raw_body) = read_raw_zmtp_frame(&mut s);
        let mut req_wire = raw_delim;
        req_wire.extend_from_slice(&raw_body);
        rec_srv
            .lock()
            .unwrap()
            .insert("ZMTP_REQ_WALK_BORDER_WIRE".into(), hex(&req_wire));

        let mut ping_cmd = vec![4u8];
        ping_cmd.extend_from_slice(b"PING");
        ping_cmd.extend_from_slice(&100u16.to_be_bytes());
        ping_cmd.extend_from_slice(b"hi");
        let raw_ping = zmtp_frame_bytes(ZMTP_FLAG_COMMAND, &ping_cmd);
        rec_srv
            .lock()
            .unwrap()
            .insert("ZMTP_PING_FRAME".into(), hex(&raw_ping));
        s.write_all(&raw_ping).unwrap();

        let (pong_flags, _, raw_pong) = read_raw_zmtp_frame(&mut s);
        assert_eq!(pong_flags, ZMTP_FLAG_COMMAND);
        rec_srv
            .lock()
            .unwrap()
            .insert("ZMTP_PONG_FRAME".into(), hex(&raw_pong));

        let reply = encode_reply(&[(
            "d.base".into(),
            Val::Obj(vec![
                ("d.err_code".into(), Val::I32(0)),
                ("d.err_msg".into(), Val::Str(String::new())),
                ("d.req_id".into(), Val::Str("1a255ecfd2335efba".into())),
            ]),
        )]);
        s.write_all(&zmtp_frame_bytes(ZMTP_FLAG_MORE, &[])).unwrap();
        s.write_all(&zmtp_frame_bytes(0x00, &reply)).unwrap();
    });

    let addr = format!("127.0.0.1:{port_req}").parse().unwrap();
    let mut z_req =
        ZmtpSocket::connect(&addr, "REQ", Duration::from_secs(2), Duration::from_secs(2)).unwrap();
    z_req.send_request(&walk_border_body).unwrap();
    let reply_frames = z_req.read_message().unwrap();
    let (reply_name, reply_fields) = decode(reply_frames.last().unwrap()).unwrap();
    assert!(reply_name.is_empty());
    assert_eq!(
        reply_fields.obj("d.base").unwrap().i32("d.err_code"),
        Some(0)
    );
    srv_req.join().unwrap();

    for key in [
        "ZMTP_GREETING",
        "ZMTP_READY_REQ",
        "ZMTP_REQ_WALK_BORDER_WIRE",
        "ZMTP_PING_FRAME",
        "ZMTP_PONG_FRAME",
    ] {
        assert_eq!(rec.lock().unwrap()[key], expected[key], "{key} mismatch");
    }

    // 2) Verify SUB READY + SUBSCRIBE frames.
    let l_sub = TcpListener::bind("127.0.0.1:0").unwrap();
    let port_sub = l_sub.local_addr().unwrap().port();
    let sub_rec = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let sub_srv_rec = Arc::clone(&sub_rec);
    let srv_sub = thread::spawn(move || {
        let (mut s, _) = l_sub.accept().unwrap();
        let mut greeting = [0u8; 64];
        s.read_exact(&mut greeting).unwrap();
        s.write_all(&server_greeting()).unwrap();

        let (_, _, raw_ready) = read_raw_zmtp_frame(&mut s);
        sub_srv_rec
            .lock()
            .unwrap()
            .insert("ZMTP_READY_SUB".into(), hex(&raw_ready));
        s.write_all(&server_ready("PUB")).unwrap();

        let (_, _, raw_sub) = read_raw_zmtp_frame(&mut s);
        sub_srv_rec
            .lock()
            .unwrap()
            .insert("ZMTP_SUBSCRIBE_ALL".into(), hex(&raw_sub));
    });

    let sub_addr = format!("127.0.0.1:{port_sub}").parse().unwrap();
    let mut z_sub = ZmtpSocket::connect(
        &sub_addr,
        "SUB",
        Duration::from_secs(2),
        Duration::from_secs(2),
    )
    .unwrap();
    z_sub.subscribe_all().unwrap();
    srv_sub.join().unwrap();
    for key in ["ZMTP_READY_SUB", "ZMTP_SUBSCRIBE_ALL"] {
        assert_eq!(
            sub_rec.lock().unwrap()[key],
            expected[key],
            "{key} mismatch"
        );
    }

    // 3) Verify Fields codec for GetAllInfo, ExecFile, CancelReadyTask, TakePhoto, Events, Status, RealtimeData.
    let get_all_info_body = encode(
        "GetAllInfo",
        &[(
            "d.base".into(),
            Val::Obj(vec![
                ("d.from_who".into(), Val::Str("UI".into())),
                ("d.to_who".into(), Val::Str("UI".into())),
                ("d.req_id".into(), Val::Str("1a255ecfd2335ef01".into())),
            ]),
        )],
    );
    assert_eq!(hex(&get_all_info_body), expected["BODY_GET_ALL_INFO"]);
    assert_eq!(
        hex(&zmtp_req_wire(&get_all_info_body)),
        expected["ZMTP_REQ_GET_ALL_INFO"]
    );

    let get_all_info_reply = encode_reply(&[
        (
            "d.base".into(),
            Val::Obj(vec![
                ("d.err_code".into(), Val::I32(0)),
                ("d.err_msg".into(), Val::Str(String::new())),
                ("d.req_id".into(), Val::Str("1a255ecfd2335ef01".into())),
            ]),
        ),
        (
            "d.status".into(),
            Val::Obj(vec![("d.state".into(), Val::I32(2))]),
        ),
        (
            "d.basics".into(),
            Val::Obj(vec![
                ("d.dev_name".into(), Val::Str("Aliencell X1".into())),
                ("d.firmware_version".into(), Val::Str("1.7.8".into())),
                (
                    "d.laser_info".into(),
                    Val::Obj(vec![
                        ("d.model".into(), Val::Str("X1-PW20-01".into())),
                        ("d.indicator_offset_x".into(), Val::F64(10.5)),
                        ("d.indicator_offset_y".into(), Val::F64(-4.25)),
                    ]),
                ),
            ]),
        ),
    ]);
    assert_eq!(
        hex(&get_all_info_reply),
        expected["BODY_GET_ALL_INFO_REPLY"]
    );
    let (_, decoded_info_fields) = decode(&get_all_info_reply).unwrap();
    let info = read_device_info(&decoded_info_fields);
    assert_eq!(
        format!(
            "name={} firmware={} laser_model={} cross_x={} cross_y={} state={}",
            info.name,
            info.firmware_version,
            info.laser_model,
            info.cross_offset.0,
            info.cross_offset.1,
            info.raw_state
        ),
        expected["INFO_DECODED"]
    );

    let exec_file_body = encode(
        "ExecFile",
        &[
            (
                "d.base".into(),
                Val::Obj(vec![
                    ("d.from_who".into(), Val::Str(who.into())),
                    ("d.to_who".into(), Val::Str(who.into())),
                    ("d.req_id".into(), Val::Str("1a255ecfd2335ef02".into())),
                ]),
            ),
            (
                "d.path".into(),
                Val::Str("/mnt/UDISK/al_files/job.al".into()),
            ),
            ("d.start_xy_type".into(), Val::I32(0)),
            ("d.start_x".into(), Val::F64(-1.0)),
            ("d.start_y".into(), Val::F64(-1.0)),
            ("d.start_z_type".into(), Val::I32(0)),
            ("d.start_z".into(), Val::F64(0.0)),
            ("d.engrave_factor".into(), Val::F64(1.0)),
            ("d.cut_factor".into(), Val::F64(1.0)),
            ("d.ls_used_time".into(), Val::I32(0)),
            ("d.ls_clear_time".into(), Val::I32(0)),
        ],
    );
    assert_eq!(hex(&exec_file_body), expected["BODY_EXEC_FILE"]);
    assert_eq!(
        hex(&zmtp_req_wire(&exec_file_body)),
        expected["ZMTP_REQ_EXEC_FILE"]
    );

    let cancel_ready_task_body = encode(
        "CancelReadyTask",
        &[(
            "d.base".into(),
            Val::Obj(vec![
                ("d.from_who".into(), Val::Str(who.into())),
                ("d.to_who".into(), Val::Str("UI".into())),
                ("d.req_id".into(), Val::Str("1a255ecfd2335ef03".into())),
            ]),
        )],
    );
    assert_eq!(
        hex(&cancel_ready_task_body),
        expected["BODY_CANCEL_READY_TASK"]
    );
    assert_eq!(
        hex(&zmtp_req_wire(&cancel_ready_task_body)),
        expected["ZMTP_REQ_CANCEL_READY_TASK"]
    );

    let take_photo_body = encode(
        "TakePhoto",
        &[(
            "d.base".into(),
            Val::Obj(vec![
                ("d.from_who".into(), Val::Str(who.into())),
                ("d.to_who".into(), Val::Str(who.into())),
                ("d.req_id".into(), Val::Str("1a255ecfd2335ef04".into())),
            ]),
        )],
    );
    assert_eq!(hex(&take_photo_body), expected["BODY_TAKE_PHOTO"]);
    assert_eq!(
        hex(&zmtp_req_wire(&take_photo_body)),
        expected["ZMTP_REQ_TAKE_PHOTO"]
    );

    let events_body = encode_events_raw(&[0x19f8d4, EVENT_REFUSED, 0x635614]);
    assert_eq!(hex(&events_body), expected["BODY_EVENTS"]);
    let (ev_name, ev_fields) = decode(&events_body).unwrap();
    assert_eq!(ev_name, "Events");
    let decoded_codes = event_codes(&ev_fields);
    assert_eq!(
        decoded_codes
            .iter()
            .map(|c| format!("0x{c:06x}"))
            .collect::<Vec<_>>()
            .join(","),
        expected["EVENTS_DECODED"]
    );

    let status_body = encode("Status", &[("d.state".into(), Val::I32(4))]);
    assert_eq!(hex(&status_body), expected["BODY_STATUS"]);

    let realtime_body = encode(
        "RealtimeData",
        &[
            (
                "d.pos".into(),
                Val::Obj(vec![
                    ("d.x".into(), Val::F64(-8.2)),
                    ("d.y".into(), Val::F64(16.7)),
                    ("d.z".into(), Val::F64(0.0)),
                ]),
            ),
            ("d.task_exec_seconds".into(), Val::I64(17_500)),
        ],
    );
    assert_eq!(hex(&realtime_body), expected["BODY_REALTIME_DATA"]);
    let (rt_name, rt_fields) = decode(&realtime_body).unwrap();
    assert_eq!(rt_name, "RealtimeData");
    assert_eq!(
        format!(
            "x={} y={} z={} task_exec_ms={}",
            rt_fields.obj("d.pos").unwrap().f64("d.x").unwrap(),
            rt_fields.obj("d.pos").unwrap().f64("d.y").unwrap(),
            rt_fields.obj("d.pos").unwrap().f64("d.z").unwrap(),
            rt_fields.i64("d.task_exec_seconds").unwrap()
        ),
        expected["REALTIME_DECODED"]
    );

    // 4) Verify live AliencellClient RPC routing & field names match reference RPC log.
    let l_rpc = TcpListener::bind("127.0.0.1:0").unwrap();
    let port_rpc = l_rpc.local_addr().unwrap().port();
    let rpc_log = Arc::new(Mutex::new(Vec::<String>::new()));
    let rpc_log_srv = Arc::clone(&rpc_log);
    let srv_rpc = thread::spawn(move || {
        let (mut s, _) = l_rpc.accept().unwrap();
        let mut g = [0u8; 64];
        s.read_exact(&mut g).unwrap();
        s.write_all(&server_greeting()).unwrap();
        let _ = read_raw_zmtp_frame(&mut s);
        s.write_all(&server_ready("ROUTER")).unwrap();

        for _ in 0..5 {
            let _ = read_raw_zmtp_frame(&mut s);
            let (_, body, _) = read_raw_zmtp_frame(&mut s);
            let (name, f) = decode(&body).unwrap();
            let base = f.obj("d.base").unwrap();
            let req_id = base.str("d.req_id").unwrap();
            let from_is_ui = base.str("d.from_who").unwrap() == "UI";
            let to_is_ui = base.str("d.to_who").unwrap() == "UI";
            let keys: Vec<String> = f.0.iter().map(|(k, _)| k.clone()).collect();
            rpc_log_srv.lock().unwrap().push(format!(
                "RPC {name} from_ui={from_is_ui} to_ui={to_is_ui} keys={}",
                keys.join(",")
            ));
            let reply = encode_reply(&[
                (
                    "d.base".into(),
                    Val::Obj(vec![
                        ("d.err_code".into(), Val::I32(0)),
                        ("d.err_msg".into(), Val::Str(String::new())),
                        ("d.req_id".into(), Val::Str(req_id)),
                    ]),
                ),
                (
                    "d.status".into(),
                    Val::Obj(vec![("d.state".into(), Val::I32(2))]),
                ),
            ]);
            s.write_all(&zmtp_frame_bytes(ZMTP_FLAG_MORE, &[])).unwrap();
            s.write_all(&zmtp_frame_bytes(0x00, &reply)).unwrap();
        }
    });

    let cfg = AliencellNetConfig {
        cmd_port: port_rpc,
        post_upload_delay: Duration::ZERO,
        ..AliencellNetConfig::default()
    };
    let mut client = AliencellClient::connect_with_config("127.0.0.1", cfg).unwrap();
    let _ = client.get_all_info().unwrap();
    client
        .walk_border(251.98, 239.34, "/mnt/UDISK/al_files/border.gcode")
        .unwrap();
    client.exec_file("/mnt/UDISK/al_files/job.al").unwrap();
    client.cancel_ready_task().unwrap();
    client.take_photo().unwrap();
    srv_rpc.join().unwrap();

    assert_eq!(*rpc_log.lock().unwrap(), expected_rpcs);
}

#[test]
fn al_job_vector_rect_matches_golden() {
    assert_al_archive_matches_golden("al_job_vector_rect.txt", &vector_rect_instructions());
}

#[test]
fn al_job_raster_and_multi_layer_matches_golden() {
    let instructions = mixed_raster_vector_instructions();
    assert_al_archive_matches_golden("al_job_raster_and_multi_layer.txt", &instructions);

    // Also verify cumulative relative rounding accuracy (< 0.0006 mm drift).
    let bounds = job_bounds(&instructions).unwrap();
    let gcode = work_gcode(&instructions, &bounds);
    let (mut x, mut y) = (bounds.x0, bounds.y0);
    for line in gcode.lines().filter(|l| {
        l.starts_with("G0X") || l.starts_with("G0Y") || l.starts_with("G1X") || l.starts_with("G1Y")
    }) {
        let parse_axis = |axis: char| -> f64 {
            line.find(axis)
                .map(|idx| {
                    line[idx + 1..]
                        .split(|ch: char| ch.is_ascii_alphabetic())
                        .next()
                        .unwrap()
                        .parse::<f64>()
                        .unwrap()
                })
                .unwrap_or(0.0)
        };
        x += parse_axis('X');
        y += parse_axis('Y');
    }
    let AlInstruction::Move(last) = *instructions.last().unwrap() else {
        unreachable!()
    };
    assert!(
        (x - last.x).abs() < 0.0006 && (y - last.y).abs() < 0.0006,
        "cumulative rounding drift exceeded tolerance: ({x}, {y}) vs ({}, {})",
        last.x,
        last.y
    );
}

fn capture_beambench_http_upload(
    endpoint: &str,
    filename: &str,
    payload: &[u8],
) -> (String, String, Vec<u8>) {
    let l_cmd = TcpListener::bind("127.0.0.1:0").unwrap();
    let cmd_port = l_cmd.local_addr().unwrap().port();
    let srv_cmd = thread::spawn(move || {
        let (mut s, _) = l_cmd.accept().unwrap();
        let mut g = [0u8; 64];
        s.read_exact(&mut g).unwrap();
        s.write_all(&server_greeting()).unwrap();
        let _ = read_raw_zmtp_frame(&mut s);
        s.write_all(&server_ready("ROUTER")).unwrap();
    });

    let l_http = TcpListener::bind("127.0.0.1:0").unwrap();
    let http_port = l_http.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::<u8>::new()));
    let cap_srv = Arc::clone(&captured);
    let srv_http = thread::spawn(move || {
        let (mut s, _) = l_http.accept().unwrap();
        let mut buf = Vec::new();
        let mut tmp = [0u8; 8192];
        let header_end = loop {
            let n = s.read(&mut tmp).unwrap();
            assert!(n > 0);
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
        };
        let head_lower = String::from_utf8_lossy(&buf[..header_end]).to_lowercase();
        let content_len = head_lower
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                (k.trim() == "content-length").then(|| v.trim().parse::<usize>().ok())?
            })
            .unwrap();
        while buf.len() < header_end + 4 + content_len {
            let n = s.read(&mut tmp).unwrap();
            assert!(n > 0);
            buf.extend_from_slice(&tmp[..n]);
        }
        *cap_srv.lock().unwrap() = buf;
        let json = r#"{"data":{"path":"/mnt/UDISK/al_files/uploaded"},"success":true}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{json}",
            json.len()
        );
        s.write_all(resp.as_bytes()).unwrap();
    });

    let cfg = AliencellNetConfig {
        cmd_port,
        http_port,
        post_upload_delay: Duration::ZERO,
        ..AliencellNetConfig::default()
    };
    let client = AliencellClient::connect_with_config("127.0.0.1", cfg).unwrap();
    let uuid = client.session_uuid().to_string();
    let path = match endpoint {
        "/Gcode/upload" => client.upload_gcode(filename, payload).unwrap(),
        "/ALFile/upload" => client.upload_al_file(filename, payload).unwrap(),
        other => client.upload(other, filename, payload).unwrap(),
    };
    assert_eq!(path, "/mnt/UDISK/al_files/uploaded");
    srv_cmd.join().unwrap();
    srv_http.join().unwrap();

    let raw = captured.lock().unwrap().clone();
    let header_end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head_text = String::from_utf8(raw[..header_end].to_vec()).unwrap();
    let body = raw[header_end + 4..].to_vec();

    let req_line = head_text.lines().next().unwrap().to_string();
    let ct_line = head_text
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("content-type:"))
        .unwrap();
    let boundary = ct_line
        .split("boundary=")
        .nth(1)
        .unwrap()
        .trim()
        .to_string();
    let norm_ct = ct_line
        .split_once(':')
        .unwrap()
        .1
        .trim()
        .replace(&boundary, "<BOUNDARY>");
    let norm_body = replace_bytes(
        &replace_bytes(&body, boundary.as_bytes(), b"<BOUNDARY>"),
        uuid.as_bytes(),
        b"<UUID>",
    );
    (req_line, norm_ct, norm_body)
}

#[test]
fn http_multipart_upload_and_md5_match_golden() {
    let sections = parse_sections(&read_golden("http_multipart_upload.txt"));
    let md5s = parse_kv_lines(&sections["MD5_VECTORS"]);

    let rect_bounds = job_bounds(&vector_rect_instructions()).unwrap();
    let vector_border = border_gcode(
        rect_bounds.width(),
        rect_bounds.height(),
        FRAME_FEED_MM_PER_MIN,
    );
    let recorded_border = "G00 G17 G40 G21 G54 G90\nG91\nG1X47.03F9000\nG1Y36.77F9000\nG1X-47.03F9000\nG1Y-36.77F9000\nG90\nM2\n";
    let al_sample =
        b"PK\x03\x04\x14\x00\x00\x00\x08\x00aliencell-synthetic-al-payload\x00\xff\xfe\x7f";

    assert_eq!(md5_hex(b""), md5s["MD5_EMPTY"]);
    assert_eq!(
        md5_hex(b"The quick brown fox jumps over the lazy dog"),
        md5s["MD5_FOX"]
    );
    assert_eq!(
        md5_hex(recorded_border.as_bytes()),
        md5s["MD5_RECORDED_BORDER"]
    );
    assert_eq!(md5_hex(vector_border.as_bytes()), md5s["MD5_VECTOR_BORDER"]);
    assert_eq!(md5_hex(al_sample), md5s["MD5_AL_SAMPLE"]);

    for (section_key, endpoint, filename, payload) in [
        (
            "GCODE_UPLOAD",
            "/Gcode/upload",
            "border.gcode",
            vector_border.as_bytes(),
        ),
        ("ALFILE_UPLOAD", "/ALFile/upload", "job.al", &al_sample[..]),
    ] {
        let expected = parse_kv_lines(&sections[section_key]);
        let (req_line, norm_ct, norm_body) =
            capture_beambench_http_upload(endpoint, filename, payload);
        assert_eq!(req_line, expected["REQUEST_LINE"], "{section_key} request");
        assert_eq!(
            norm_ct, expected["CONTENT_TYPE"],
            "{section_key} content-type"
        );
        assert_eq!(
            norm_body.len().to_string(),
            expected["NORMALIZED_BODY_LEN"],
            "{section_key} body len"
        );
        assert_eq!(
            sha256_hex(&norm_body),
            expected["NORMALIZED_BODY_SHA256"],
            "{section_key} body sha256"
        );
        assert_eq!(
            hex(&norm_body),
            expected["NORMALIZED_BODY_HEX"],
            "{section_key} body hex"
        );
    }
}

fn synthetic_camera_jpeg(width: u32, height: u32, is_right: bool) -> Vec<u8> {
    let mut img = RgbImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let rx = ((x * 200) / width.max(1)) as u8;
            let gy = ((y * 200) / height.max(1)) as u8;
            let px = if is_right {
                Rgb([20 + (rx / 4), 40 + gy, 220 - (rx / 2)])
            } else {
                Rgb([220 - (rx / 2), 40 + gy, 20 + (rx / 4)])
            };
            img.put_pixel(x, y, px);
        }
    }
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, 90)
        .encode_image(&img)
        .unwrap();
    buf
}

fn assert_sampled_pixels_close(section: &str, img: &RgbImage, max_delta: i16) {
    for line in section.lines() {
        if let Some(rest) = line.strip_prefix("DIMS ") {
            assert_eq!(format!("{}x{}", img.width(), img.height()), rest);
        } else if let Some(rest) = line.strip_prefix("PX (") {
            let (coords, rgb_str) = rest.split_once(") ").unwrap();
            let (u_str, v_str) = coords.split_once(',').unwrap();
            let (u, v): (u32, u32) = (u_str.parse().unwrap(), v_str.parse().unwrap());
            let expected: Vec<u8> = rgb_str.split(',').map(|s| s.parse().unwrap()).collect();
            let actual = img.get_pixel(u, v).0;
            for ch in 0..3 {
                let diff = (i16::from(actual[ch]) - i16::from(expected[ch])).abs();
                assert!(
                    diff <= max_delta,
                    "pixel ({u},{v}) channel {ch} differed by {diff} > {max_delta}: actual={actual:?} expected={expected:?}"
                );
            }
        }
    }
}

#[test]
fn dual_camera_affine_mapping_and_stitch_match_golden() {
    let sections = parse_sections(&read_golden("dual_camera_affine_mapping.txt"));
    let actual_constants = format!(
        "PHOTO_LEFT_U {:.5} {:.5} {:.5}\nPHOTO_LEFT_V {:.5} {:.5} {:.5}\nPHOTO_RIGHT_U {:.5} {:.5} {:.5}\nPHOTO_RIGHT_V {:.5} {:.5} {:.5}\nPHOTO_JOIN_X {:.3}\n",
        PHOTO_LEFT.0[0],
        PHOTO_LEFT.0[1],
        PHOTO_LEFT.0[2],
        PHOTO_LEFT.1[0],
        PHOTO_LEFT.1[1],
        PHOTO_LEFT.1[2],
        PHOTO_RIGHT.0[0],
        PHOTO_RIGHT.0[1],
        PHOTO_RIGHT.0[2],
        PHOTO_RIGHT.1[0],
        PHOTO_RIGHT.1[1],
        PHOTO_RIGHT.1[2],
        PHOTO_JOIN_X
    );
    assert_eq!(actual_constants, sections["CONSTANTS"]);

    let points = [
        (0.0, 0.0),
        (610.0, 0.0),
        (0.0, 465.0),
        (610.0, 465.0),
        (100.0, 100.0),
        (200.0, 120.0),
        (220.0, 140.0),
        (260.0, 330.0),
        (280.0, 350.0),
        (311.9, 0.0),
        (311.999, 200.0),
        (312.0, 200.0),
        (312.001, 200.0),
        (312.0, 465.0),
        (400.0, 120.0),
        (420.0, 140.0),
        (500.0, 330.0),
        (520.0, 350.0),
        (550.0, 400.0),
    ];
    let mut actual_points = String::new();
    for (x, y) in points {
        let (right, (u, v)) = bed_to_photo(x, y);
        actual_points.push_str(&format!(
            "({x:.3},{y:.3}) right={right} u={u:.6} v={v:.6}\n"
        ));
    }
    assert_eq!(actual_points, sections["AFFINE_POINTS"]);

    // 1) Dual-camera 3200x2200 synthetic JPEG stitch -> exact dimensions, valid JPEG, and
    // seam/color pixel parity across left and right halves (allowing <= 2 RGB tolerance for
    // zune-jpeg patch/SIMD IDCT rounding differences across platforms).
    let left_jpg = synthetic_camera_jpeg(3200, 2200, false);
    let right_jpg = synthetic_camera_jpeg(3200, 2200, true);
    let stitched = photos_to_bed(&left_jpg, &right_jpg, 610.0, 465.0, 0.25).unwrap();
    assert!(stitched.starts_with(&[0xff, 0xd8]) && stitched.ends_with(&[0xff, 0xd9]));
    let stitched_img = image::load_from_memory(&stitched).unwrap().to_rgb8();
    assert_sampled_pixels_close(&sections["DUAL_STITCH"], &stitched_img, 2);

    // 2) Single-camera E1 scaling -> exact dimensions, valid JPEG, and sampled pixel parity.
    let single_jpg = synthetic_camera_jpeg(64, 48, false);
    let scaled = photo_over_bed(&single_jpg, 305.0, 305.0, 0.5).unwrap();
    assert!(scaled.starts_with(&[0xff, 0xd8]) && scaled.ends_with(&[0xff, 0xd9]));
    let scaled_img = image::load_from_memory(&scaled).unwrap().to_rgb8();
    assert_sampled_pixels_close(&sections["SINGLE_SCALE"], &scaled_img, 2);
}

#[test]
fn physical_stop_required_safety_gating_matches_spec() {
    let spec = read_golden("safety_stop_gating.txt");
    let rows: Vec<(&str, &str, &str)> = spec
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
        .map(|line| {
            let mut parts = line.split('|').map(str::trim);
            (
                parts.next().unwrap(),
                parts.next().unwrap(),
                parts.next().unwrap(),
            )
        })
        .collect();
    assert_eq!(rows.len(), 19);

    for (scenario, expected_outcome, expected_cmds) in rows {
        let (actual_outcome, cmds): (String, Vec<String>) = match scenario {
            "stop_idle_2" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                let outcome = match session.stop().unwrap() {
                    AliencellStopOutcome::AlreadyIdle => "AlreadyIdle",
                    AliencellStopOutcome::CancelledArmedTask => "CancelledArmedTask",
                };
                (outcome.to_string(), mock.asked_commands())
            }
            "stop_armed_4_disarm_to_2" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                session
                    .start_gcode_job("armed.gcode", b"G1 X5 F1000\nM2\n")
                    .unwrap();
                mock.state().lock().unwrap().asked_commands.clear();
                let outcome = match session.stop().unwrap() {
                    AliencellStopOutcome::AlreadyIdle => "AlreadyIdle",
                    AliencellStopOutcome::CancelledArmedTask => "CancelledArmedTask",
                };
                assert_eq!(session.machine_state(), AliencellMachineState::Idle);
                (outcome.to_string(), mock.asked_commands())
            }
            s if s.starts_with("stop_preparing_")
                || s.starts_with("stop_running_")
                || s.starts_with("stop_paused_")
                || s.starts_with("stop_finishing_")
                || s.starts_with("stop_taking_photo_")
                || s.starts_with("stop_framing_")
                || s.starts_with("stop_uploading_")
                || s.starts_with("stop_unknown_") =>
            {
                let raw_state: i32 = s.rsplit('_').next().unwrap().parse().unwrap();
                let mock = VirtualAliencell::start().unwrap();
                mock.set_raw_state(raw_state);
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                mock.state().lock().unwrap().asked_commands.clear();
                let err = session.stop().unwrap_err();
                assert!(matches!(err, AliencellError::PhysicalStopRequired));
                ("PhysicalStopRequired".to_string(), mock.asked_commands())
            }
            "stop_stale_armed_4_live_running_6" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                session
                    .start_gcode_job("armed.gcode", b"G1 X5 F1000\nM2\n")
                    .unwrap();
                {
                    let state = mock.state();
                    let mut guard = state.lock().unwrap();
                    guard.asked_commands.clear();
                    guard.suppress_feed_status = true;
                    guard.raw_state = 6;
                }
                let err = session.stop().unwrap_err();
                assert!(matches!(err, AliencellError::PhysicalStopRequired));
                ("PhysicalStopRequired".to_string(), mock.asked_commands())
            }
            "stop_race_cancel_4_to_6" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                session
                    .start_gcode_job("race.gcode", b"G1 X5 F1000\nM2\n")
                    .unwrap();
                {
                    let state = mock.state();
                    let mut guard = state.lock().unwrap();
                    guard.asked_commands.clear();
                    guard.suppress_feed_status = true;
                    guard.cancel_ready_task_next_state = Some(6);
                }
                let err = session.stop().unwrap_err();
                assert!(matches!(err, AliencellError::PhysicalStopRequired));
                ("PhysicalStopRequired".to_string(), mock.asked_commands())
            }
            "stop_stuck_cancel_4_to_4" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                session
                    .start_gcode_job("stuck.gcode", b"G1 X5 F1000\nM2\n")
                    .unwrap();
                {
                    let state = mock.state();
                    let mut guard = state.lock().unwrap();
                    guard.asked_commands.clear();
                    guard.cancel_ready_task_next_state = Some(4);
                }
                let err = session.stop().unwrap_err();
                assert!(matches!(err, AliencellError::PhysicalStopRequired));
                ("PhysicalStopRequired".to_string(), mock.asked_commands())
            }
            "stop_disconnected_live_info_error" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut cfg = mock.config();
                cfg.command_timeout = Duration::from_millis(120);
                cfg.connect_timeout = Duration::from_millis(120);
                let mut session = AliencellSession::connect_with_config(mock.host(), cfg).unwrap();
                session
                    .start_gcode_job("drop.gcode", b"G1 X5 F1000\nM2\n")
                    .unwrap();
                let state = mock.state();
                state.lock().unwrap().asked_commands.clear();
                drop(mock);
                thread::sleep(Duration::from_millis(80));
                let err = session.stop().unwrap_err();
                assert!(matches!(err, AliencellError::PhysicalStopRequired));
                (
                    "PhysicalStopRequired".to_string(),
                    state.lock().unwrap().asked_commands.clone(),
                )
            }
            "pause_wifi" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                let err = session.pause().unwrap_err();
                assert!(matches!(err, AliencellError::UnsupportedOverWifi("Pause")));
                (
                    "UnsupportedOverWifi:Pause".to_string(),
                    mock.asked_commands(),
                )
            }
            "resume_wifi" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                let err = session.resume().unwrap_err();
                assert!(matches!(err, AliencellError::UnsupportedOverWifi("Resume")));
                (
                    "UnsupportedOverWifi:Resume".to_string(),
                    mock.asked_commands(),
                )
            }
            "jog_wifi" => {
                let mock = VirtualAliencell::start().unwrap();
                let mut session =
                    AliencellSession::connect_with_config(mock.host(), mock.config()).unwrap();
                let err = session.jog(5.0, 0.0, 1200.0).unwrap_err();
                assert!(matches!(err, AliencellError::UnsupportedOverWifi("Jog")));
                ("UnsupportedOverWifi:Jog".to_string(), mock.asked_commands())
            }
            other => panic!("unhandled safety scenario {other}"),
        };

        assert_eq!(actual_outcome, expected_outcome, "scenario {scenario}");
        let actual_cmds = if cmds.is_empty() {
            "NONE".to_string()
        } else {
            cmds.join(",")
        };
        assert_eq!(actual_cmds, expected_cmds, "wire commands for {scenario}");
    }
}
