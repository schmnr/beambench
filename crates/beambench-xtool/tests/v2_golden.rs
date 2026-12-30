//! xTool V2 wire framing, codec, job compilers, and loopback sessions compared
//! byte-for-byte against the MIT-licensed PiLight reference (commit `1aed62f`).
//!
//! Fixtures under `tests/v2_golden/` were generated offline from unmodified
//! PiLight@1aed62f (`crates/xtool/src/v2.rs`, `crates/core/src/xtool_gs.rs`,
//! `xtool_p3.rs`, `xtool_v2.rs`). `cargo test` runs completely standalone with
//! zero dependency on PiLight.
//!
//! Passing tests prove wire, codec, and session parity with the reference; they
//! do not constitute physical hardware validation (which remains pending).

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::path::Polyline;
use beambench_planner::{
    DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun,
    Scanline,
};
use beambench_xtool::v2::{
    P3_BED_FOCUS_V, P3_MOST_BELOW, T_BEAT, T_FILE, T_JSON, V2Client, V2DeviceEvent, V2Error,
    V2MeasureRequest, V2PairedCredentials, V2ProcessAction, V2StopOptions, V2UploadTarget,
    V2WorkMode, VirtualPairingMode, VirtualXToolV2, VirtualXToolV2Config, VirtualXToolV2Model,
    crc16_arc, encode_file_data_reply, encode_file_request, frame, parse_frame_verified,
};
use beambench_xtool::v2_pseries::{p3_frame_gcode, raster_overscan};
use beambench_xtool::v2_x1_zip::{
    DEFAULT_BED_FOCUS_V, X1Focus, build_x1_frame_zip, x1_raster_overscan,
};
use beambench_xtool::{
    XToolV2CompileConfig, XToolV2JobFormat, XToolV2LaserSource, XToolV2LayerSettings, XToolV2Model,
    compile_v2_job, decode_bgcode, encode_bgcode,
};
use chrono::Utc;
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn golden_text(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/v2_golden")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing golden fixture {}: {e}", path.display()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0, "odd hex length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut c: u32 = 0xFFFF_FFFF;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn parse_header_and_sections(text: &str) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut headers = BTreeMap::new();
    let mut sections = BTreeMap::new();
    let mut cur_section: Option<String> = None;
    let mut buf = String::new();

    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches('\n');
        if let Some(rest) = trimmed.strip_prefix("--- ")
            && let Some(name) = rest.strip_suffix(" ---")
        {
            if let Some(prev) = cur_section.take() {
                sections.insert(prev, std::mem::take(&mut buf));
            }
            cur_section = Some(name.to_string());
            continue;
        }
        if cur_section.is_some() {
            buf.push_str(line);
        } else if let Some((k, v)) = trimmed.split_once(' ') {
            headers.insert(k.to_string(), v.to_string());
        }
    }
    if let Some(prev) = cur_section {
        sections.insert(prev, buf);
    }
    (headers, sections)
}

fn unpack_tar_ordered(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = tar::Archive::new(Cursor::new(bytes));
    let mut out = Vec::new();
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        let path = entry.path().unwrap().to_string_lossy().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        out.push((path, data));
    }
    out
}

fn make_plan(bed_w: f64, bed_h: f64, segments: Vec<PlanSegment>) -> ExecutionPlan {
    ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        revision_hash: "v2-golden".into(),
        created_at: Utc::now(),
        bounds: Bounds::new(Point2D::zero(), Point2D::new(bed_w, bed_h)),
        total_distance_mm: 0.0,
        estimated_duration_secs: 0.0,
        segments,
        layer_order: Vec::new(),
        warnings: Vec::new(),
        failed_entries: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn closed_rect_seg(
    layer_id: &str,
    cut_entry_id: &str,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    power_pct: f64,
    speed_mm_min: f64,
) -> PlanSegment {
    PlanSegment::Vector {
        polyline: vec![
            Point2D::new(x0, y0),
            Point2D::new(x1, y0),
            Point2D::new(x1, y1),
            Point2D::new(x0, y1),
        ],
        closed: true,
        power_percent: power_pct,
        speed_mm_min,
        layer_id: layer_id.into(),
        cut_entry_id: cut_entry_id.into(),
        perforation_enabled: false,
        perforation_on_ms: 0.0,
        perforation_off_ms: 0.0,
        source_object_id: None,
        source_subpath_index: None,
        wait: Default::default(),
    }
}

#[allow(clippy::too_many_arguments)]
fn two_row_bidir_raster(
    layer_id: &str,
    cut_entry_id: &str,
    y0: f64,
    x0: f64,
    x1: f64,
    interval: f64,
    speed_mm_min: f64,
    power_pct: f64,
    overscan_mm: f64,
    is_fill: bool,
) -> PlanSegment {
    let outlines = if is_fill {
        vec![Polyline::new(
            vec![
                Point2D::new(x0, y0),
                Point2D::new(x1, y0),
                Point2D::new(x1, y0 + interval),
                Point2D::new(x0, y0 + interval),
            ],
            true,
        )]
    } else {
        Vec::new()
    };
    PlanSegment::Raster {
        scanlines: vec![
            Scanline {
                y_mm: y0,
                runs: vec![ScanRun {
                    start_x_mm: x0,
                    end_x_mm: x1,
                    power_values: Vec::new(),
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            },
            Scanline {
                y_mm: y0 + interval,
                runs: vec![ScanRun {
                    start_x_mm: x0,
                    end_x_mm: x1,
                    power_values: Vec::new(),
                }]
                .into(),
                direction: ScanDirection::RightToLeft,
            },
        ],
        line_interval_mm: interval,
        direction_mode: DirectionMode::Bidirectional,
        power_mode: PowerMode::Binary,
        speed_mm_min,
        layer_id: layer_id.into(),
        cut_entry_id: cut_entry_id.into(),
        scan_angle_deg: 0.0,
        scan_origin: Point2D::zero(),
        overscan_mm,
        outlines,
        scan_axis: ScanAxis::Horizontal,
        power_max_percent: power_pct,
        power_min_percent: 0.0,
        dot_width_correction_mm: 0.0,
        ramp_length_mm: 0.0,
        x_pixel_mm: 0.0,
        depth_pass: None,
        wait: Default::default(),
    }
}

// ------------------------------------------------------------------ Case 1
#[test]
fn golden_01_frame_envelope_and_crc16_arc() {
    let text = golden_text("frame_envelope_crc.txt");
    let ping_body = br#"{"data":{},"method":"GET","params":{},"timestamp":1796037923269,"transactionId":65510,"type":"request","url":"/v1/user/ping"}"#;
    let parity_body = br#"{"data":{"timezone":"UTC","token":"","userID":"mk-guest","userKey":"bWFrZWJsb2NrLXh0b29s"},"method":"GET","params":{},"timestamp":1796037923270,"transactionId":1,"type":"request","url":"/v1/user/parity"}"#;
    let pong_body = br#"{"code":0,"message":"pong","transactionId":65510,"type":"response"}"#;
    let file_req_body = encode_file_request(39, 819_072, 2_468);
    let file_data_body = encode_file_data_reply(39, 819_072, b"beambench-golden-chunk");

    let mut crc_checked = 0usize;
    let mut frames_checked = 0usize;

    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0] {
            "CRC16" => {
                let data: &[u8] = match parts[1] {
                    "empty" => b"",
                    "check_123456789" => b"123456789",
                    "ping_json" => ping_body,
                    "beat_byte" => &[0x02],
                    other => panic!("unexpected CRC16 label {other}"),
                };
                assert_eq!(
                    format!("{:04x}", crc16_arc(data)),
                    parts[2],
                    "CRC16 mismatch for {}",
                    parts[1]
                );
                crc_checked += 1;
            }
            "W" | "R" => {
                let label = parts[1];
                let ty = u8::from_str_radix(parts[2], 16).unwrap();
                let expected_hex = parts[3];
                let body: &[u8] = match label {
                    "json_ping_tid65510" => {
                        assert_eq!(ty, T_JSON);
                        ping_body
                    }
                    "json_pong_ack" => {
                        assert_eq!(ty, T_JSON);
                        pong_body
                    }
                    "json_parity_request" => {
                        assert_eq!(ty, T_JSON);
                        parity_body
                    }
                    "file_beat_0x21" => {
                        assert_eq!(ty, T_BEAT);
                        &[0x02]
                    }
                    "file_beat_ack_0xa1" => {
                        assert_eq!(ty, T_FILE);
                        &[0x82]
                    }
                    "file_beat_ack_p2s_0x21" => {
                        assert_eq!(ty, T_BEAT);
                        &[0x82]
                    }
                    "file_pull_request_0xa1" => {
                        assert_eq!(ty, T_FILE);
                        &file_req_body
                    }
                    "file_data_chunk_0xa1" => {
                        assert_eq!(ty, T_FILE);
                        &file_data_body
                    }
                    other => panic!("unexpected frame label {other}"),
                };
                let actual = frame(ty, body);
                assert_eq!(hex(&actual), expected_hex, "frame mismatch for {label}");
                let (parsed_ty, parsed_body, consumed) = parse_frame_verified(&actual)
                    .expect("CRC verification must succeed")
                    .expect("complete frame");
                assert_eq!(
                    (parsed_ty, parsed_body.as_slice(), consumed),
                    (ty, body, actual.len())
                );
                frames_checked += 1;
            }
            other => panic!("unexpected line prefix {other}"),
        }
    }
    assert_eq!(crc_checked, 4);
    assert_eq!(frames_checked, 8);
}

// ------------------------------------------------------------------ Case 2
#[test]
fn golden_02_bgcode_bcd_codec() {
    let text = golden_text("bgcode_codec.txt");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len() % 4, 0);
    let mut checked = 0usize;
    for chunk in lines.as_chunks::<4>().0 {
        let label = chunk[0].strip_prefix("CASE ").unwrap();
        let input = chunk[1].strip_prefix("IN ").unwrap().replace("\\n", "\n");
        let expected_hex = chunk[2].strip_prefix("HEX ").unwrap();
        let expected_dec = chunk[3].strip_prefix("DEC ").unwrap().replace("\\n", "\n");

        let encoded = encode_bgcode(&input);
        assert_eq!(
            hex(&encoded),
            expected_hex,
            "encode_bgcode mismatch for {label}"
        );
        let decoded = decode_bgcode(&encoded);
        assert_eq!(decoded, expected_dec, "decode_bgcode mismatch for {label}");
        assert_eq!(
            encode_bgcode(&decoded),
            encoded,
            "idempotency failed for {label}"
        );
        checked += 1;
    }
    assert_eq!(checked, 10);
}

// ------------------------------------------------------------------ Case 3
#[test]
fn golden_03_xf_f2_ultra_dual_source_mopa_and_diode() {
    let text = golden_text("xf_f2u_dual_source.txt");
    let (headers, sections) = parse_header_and_sections(&text);

    let plan = make_plan(
        220.0,
        220.0,
        vec![
            closed_rect_seg("mopa", "cut-mopa", 80.0, 94.0, 90.0, 104.0, 1.0, 1200.0),
            closed_rect_seg(
                "diode",
                "cut-diode",
                100.0,
                94.0,
                110.0,
                104.0,
                50.0,
                3000.0,
            ),
        ],
    );
    let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2Ultra);
    cfg.layer_settings.insert(
        "cut-mopa".into(),
        XToolV2LayerSettings {
            laser_source: XToolV2LaserSource::Mopa,
            frequency_khz: 65.0,
            pulse_width_ns: 200.0,
            repeat: 3,
            ..XToolV2LayerSettings::default_for_model(XToolV2Model::F2Ultra)
        },
    );
    cfg.layer_settings.insert(
        "cut-diode".into(),
        XToolV2LayerSettings {
            laser_source: XToolV2LaserSource::Diode,
            frequency_khz: 30.0,
            pulse_width_ns: 200.0,
            repeat: 1,
            ..XToolV2LayerSettings::default_for_model(XToolV2Model::F2Ultra)
        },
    );

    let compiled = compile_v2_job(&plan, &cfg).unwrap();
    assert_eq!(compiled.format, XToolV2JobFormat::XfTar);
    assert_eq!(compiled.filename, "tmp.xf");
    assert_eq!(&compiled.bytes[257..262], b"ustar");

    let members = unpack_tar_ordered(&compiled.bytes);
    let names: Vec<&str> = members.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.join(","), headers["TAR_MEMBERS"]);

    let map: BTreeMap<String, Vec<u8>> = members.into_iter().collect();
    // preview.jpg is normalized: verify valid JPEG SOI + EOI markers.
    let jpg = &map["preview.jpg"];
    assert!(jpg.starts_with(&[0xFF, 0xD8, 0xFF, 0xE0]));
    assert!(jpg.ends_with(&[0xFF, 0xD9]));

    let motion_bg = &map["motion.bgcode"];
    assert_eq!(motion_bg.len().to_string(), headers["MOTION_BGCODE_LEN"]);
    assert_eq!(sha256_hex(motion_bg), headers["MOTION_BGCODE_SHA256"]);
    assert_eq!(
        decode_bgcode(motion_bg),
        decode_bgcode(&encode_bgcode(&sections["MOTION_GCODE"]))
    );
    assert_eq!(
        String::from_utf8(map["description.json"].clone()).unwrap(),
        headers["DESCRIPTION_JSON"]
    );
    assert_eq!(
        String::from_utf8(map["border.gcode"].clone()).unwrap(),
        sections["BORDER_GCODE"]
    );
}

// ------------------------------------------------------------------ Case 4
#[test]
fn golden_04_xf_f2_ultra_uv_gs009_and_uv_frame() {
    let text = golden_text("xf_f2u_uv_gs009.txt");
    let (headers, sections) = parse_header_and_sections(&text);

    let plan = make_plan(
        200.0,
        200.0,
        vec![closed_rect_seg(
            "uv", "cut-uv", 99.379, 79.577, 106.586, 85.25, 17.0, 6000.0,
        )],
    );
    let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2UltraUv);
    let compiled = compile_v2_job(&plan, &cfg).unwrap();
    assert_eq!(compiled.format, XToolV2JobFormat::XfTar);

    let members = unpack_tar_ordered(&compiled.bytes);
    let names: Vec<&str> = members.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.join(","), headers["TAR_MEMBERS"]);

    let map: BTreeMap<String, Vec<u8>> = members.into_iter().collect();
    let motion_bg = &map["motion.bgcode"];
    assert_eq!(motion_bg.len().to_string(), headers["MOTION_BGCODE_LEN"]);
    assert_eq!(sha256_hex(motion_bg), headers["MOTION_BGCODE_SHA256"]);
    assert_eq!(
        decode_bgcode(motion_bg),
        decode_bgcode(&encode_bgcode(&sections["MOTION_GCODE"]))
    );
    assert_eq!(
        String::from_utf8(map["description.json"].clone()).unwrap(),
        headers["DESCRIPTION_JSON"]
    );
    // The recorded border carries power. Retain the motion fixture, but
    // deliberately omit every frame command from UV archives.
    assert!(!sections["BORDER_GCODE"].is_empty());
    assert!(map["border.gcode"].is_empty());
    assert!(compiled.frame_gcode.is_empty());
}

// ------------------------------------------------------------------ Case 5
#[test]
fn golden_05_xf_center_start_stray_line_regression_guard() {
    let text = golden_text("xf_f2u_center_start_guard.txt");
    let (headers, sections) = parse_header_and_sections(&text);

    // Path starting right at the 200x200 UV field center (100, 100).
    let plan = make_plan(
        200.0,
        200.0,
        vec![closed_rect_seg(
            "uv", "cut-uv", 100.0, 100.0, 120.0, 120.0, 30.0, 6000.0,
        )],
    );
    let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2UltraUv);
    let compiled = compile_v2_job(&plan, &cfg).unwrap();
    let members = unpack_tar_ordered(&compiled.bytes);
    let map: BTreeMap<String, Vec<u8>> = members.into_iter().collect();
    let motion_bg = &map["motion.bgcode"];

    assert_eq!(motion_bg.len().to_string(), headers["MOTION_BGCODE_LEN"]);
    assert_eq!(sha256_hex(motion_bg), headers["MOTION_BGCODE_SHA256"]);
    assert_eq!(
        decode_bgcode(motion_bg),
        decode_bgcode(&encode_bgcode(&sections["MOTION_GCODE"]))
    );
    assert_eq!(
        decode_bgcode(motion_bg)
            .matches("G00X0100Y0100")
            .count()
            .to_string(),
        headers["G0X100Y100_COUNT"]
    );
}

// ------------------------------------------------------------------ Case 6
#[test]
fn golden_06_p3_vector_and_horizontal_bitmap_bgcode() {
    let text = golden_text("p3_vector_and_bitmap.txt");
    let (headers, sections) = parse_header_and_sections(&text);

    // Deliberately pass overscan_mm = 0.0 to prove Beam Bench enforces P3's
    // minimum raster_overscan(300.0) = 8.798 mm automatically.
    assert_eq!(
        format!("{:.6}", raster_overscan(300.0)),
        headers["RASTER_OVERSCAN_300"]
    );
    let plan = make_plan(
        915.0,
        458.0,
        vec![
            closed_rect_seg(
                "vec", "cut-vec", 494.92, 204.95, 506.383, 214.236, 10.0, 6000.0,
            ),
            two_row_bidir_raster(
                "fill", "cut-fill", 220.0, 500.0, 520.0, 0.1, 18_000.0, 40.0, 0.0, true,
            ),
        ],
    );
    let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::P3);
    cfg.material_thickness_mm = 5.95;
    let air_50 = XToolV2LayerSettings {
        air_assist: true,
        air_level_percent: 50.0,
        ..XToolV2LayerSettings::default_for_model(XToolV2Model::P3)
    };
    cfg.layer_settings.insert("cut-vec".into(), air_50.clone());
    cfg.layer_settings.insert("cut-fill".into(), air_50);

    let compiled = compile_v2_job(&plan, &cfg).unwrap();
    assert_eq!(compiled.format, XToolV2JobFormat::PSeriesBgcode);
    assert_eq!(compiled.filename, "tmp.bgcode");
    assert_eq!(compiled.bytes.len().to_string(), headers["BGCODE_LEN"]);
    assert_eq!(sha256_hex(&compiled.bytes), headers["BGCODE_SHA256"]);
    let expected_p3_gcode = sections["P3_GCODE"].trim_end_matches('\n');
    assert_eq!(
        decode_bgcode(&compiled.bytes),
        decode_bgcode(&encode_bgcode(expected_p3_gcode))
    );

    // P3 frame trace must match Studio/PiLight byte-for-byte (including CRLF).
    let expected_frame = unhex(sections["P3_FRAME_GCODE_HEX"].trim());
    let lift: f64 = headers["LIFT_V"].parse().unwrap();
    let (actual_frame, held) = p3_frame_gcode(
        &[
            (494.92, 204.95),
            (520.0, 204.95),
            (520.0, 220.1),
            (494.92, 220.1),
            (494.92, 204.95),
        ],
        &cfg,
        lift,
    )
    .unwrap();
    assert!(!held);
    assert_eq!(sha256_hex(actual_frame.as_bytes()), headers["FRAME_SHA256"]);
    assert_eq!(actual_frame.as_bytes(), expected_frame.as_slice());
    assert_eq!(compiled.frame_gcode.as_bytes(), expected_frame.as_slice());
}

// ------------------------------------------------------------------ Case 7
#[test]
fn golden_07_p2s_head_focus_vector_bgcode() {
    let text = golden_text("p2s_head_focus_vector.txt");
    let (headers, sections) = parse_header_and_sections(&text);

    let plan = make_plan(
        600.0,
        305.0,
        vec![closed_rect_seg(
            "vec", "cut-vec", 224.108, 85.307, 249.004, 118.324, 5.0, 6000.0,
        )],
    );
    let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::P2S);
    cfg.material_thickness_mm = 3.0;
    cfg.default_layer = XToolV2LayerSettings {
        air_assist: true,
        air_level_percent: 6.4,
        ..XToolV2LayerSettings::default_for_model(XToolV2Model::P2S)
    };

    let compiled = compile_v2_job(&plan, &cfg).unwrap();
    assert_eq!(compiled.format, XToolV2JobFormat::PSeriesBgcode);
    assert_eq!(compiled.filename, "tmp.bgcode");
    assert_eq!(compiled.bytes.len().to_string(), headers["BGCODE_LEN"]);
    assert_eq!(sha256_hex(&compiled.bytes), headers["BGCODE_SHA256"]);
    assert_eq!(
        decode_bgcode(&compiled.bytes),
        decode_bgcode(&encode_bgcode(&sections["P2S_GCODE"]))
    );
    assert!(!decode_bgcode(&compiled.bytes).contains("G00 V"));
}

// ------------------------------------------------------------------ Case 8
#[test]
fn golden_08_x1_processing_zip_and_red_dot_frame() {
    let text = golden_text("x1_processing_zip.txt");
    let (headers, sections) = parse_header_and_sections(&text);

    assert_eq!(
        format!("{:.6}", x1_raster_overscan(300.0)),
        headers["X1_OVERSCAN_300"]
    );
    // Deliberately pass overscan_mm = 0.0 on the fill/image layers to prove
    // Beam Bench automatically enforces x1_raster_overscan(300.0) = v^2/2727 + 7.
    let plan = make_plan(
        615.0,
        320.0,
        vec![
            closed_rect_seg("vec", "cut-vec", 100.0, 100.0, 120.0, 120.0, 20.0, 6000.0),
            two_row_bidir_raster(
                "fill", "cut-fill", 140.0, 150.0, 180.0, 0.1, 18_000.0, 30.0, 0.0, true,
            ),
            two_row_bidir_raster(
                "img", "cut-img", 160.0, 200.0, 230.0, 0.1, 18_000.0, 50.0, 0.0, false,
            ),
        ],
    );
    let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
    cfg.focus_v_mm = Some(DEFAULT_BED_FOCUS_V);
    cfg.material_thickness_mm = 3.0;
    cfg.layer_settings.insert(
        "cut-vec".into(),
        XToolV2LayerSettings {
            air_assist: true,
            air_level_percent: 10.0,
            ..XToolV2LayerSettings::default_for_model(XToolV2Model::X1)
        },
    );

    let compiled = compile_v2_job(&plan, &cfg).unwrap();
    assert_eq!(compiled.format, XToolV2JobFormat::X1Zip);
    assert_eq!(compiled.filename, "PROCESSING.zip");

    let mut archive = zip::ZipArchive::new(Cursor::new(&compiled.bytes)).unwrap();
    let mut names = Vec::new();
    let mut actual_crcs = BTreeMap::new();
    let mut members = BTreeMap::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let zip_crc = file.crc32();
        let mut data = Vec::new();
        file.read_to_end(&mut data).unwrap();
        assert_eq!(crc32_ieee(&data), zip_crc, "ZIP CRC mismatch for {name}");
        actual_crcs.insert(name.clone(), (zip_crc, data.len()));
        names.push(name.clone());
        members.insert(name, data);
    }
    assert_eq!(names.join(","), headers["ZIP_MEMBERS"]);

    // Verify each CRC32 header line from golden fixture.
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("CRC32 ") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            let (name, exp_crc, exp_len) = (parts[0], parts[1], parts[2]);
            let (got_crc, got_len) = actual_crcs[name];
            assert_eq!(
                format!("{got_crc:08x}"),
                exp_crc,
                "CRC32 mismatch for {name}"
            );
            assert_eq!(got_len.to_string(), exp_len, "size mismatch for {name}");
        }
    }

    assert!(members["galvo_0.gc"].is_empty());
    let motor_gc = String::from_utf8(members["motor_0.gc"].clone()).unwrap();
    assert_eq!(motor_gc, sections["MOTOR_GC"]);
    assert_eq!(sha256_hex(motor_gc.as_bytes()), headers["MOTOR_GC_SHA256"]);

    let task_json = String::from_utf8(members["task_multi.json"].clone()).unwrap();
    assert_eq!(
        task_json,
        sections["TASK_MULTI_JSON"].trim_end_matches('\n')
    );

    // Also verify X1 red-dot border.zip frame trace.
    cfg.x1_dot_offset_mm = (76.599, 50.003);
    let frame_path = [
        (214.931, 188.761),
        (267.477, 188.761),
        (267.477, 198.705),
        (214.931, 198.705),
        (214.931, 188.761),
    ];
    let frame_zip = build_x1_frame_zip(&frame_path, &cfg, X1Focus::from_config(&cfg)).unwrap();
    let mut f_arc = zip::ZipArchive::new(Cursor::new(frame_zip)).unwrap();
    let mut f_motor = String::new();
    f_arc
        .by_name("motor.gc")
        .unwrap()
        .read_to_string(&mut f_motor)
        .unwrap();
    assert_eq!(f_motor, sections["FRAME_MOTOR_GC"]);
    assert_eq!(
        sha256_hex(f_motor.as_bytes()),
        headers["FRAME_MOTOR_GC_SHA256"]
    );
}

// ------------------------------------------------------------------ Case 9
#[test]
fn golden_09_loopback_session_pair_upload_stop_and_transitions() {
    let golden_lines: Vec<String> = golden_text("session_pair_upload_stop_gs.txt")
        .lines()
        .map(str::to_owned)
        .collect();

    // 1. Verify exact wire-request parity against PiLight for pair -> machineInfo -> upload/arm -> stop.
    let mut mock_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2Ultra);
    mock_cfg.pairing_mode = VirtualPairingMode::RequireButtonPress {
        delay: Duration::from_millis(20),
    };
    let server = VirtualXToolV2::start(mock_cfg).unwrap();
    let cancel = AtomicBool::new(false);
    let (mut client, creds, info) = V2Client::request_pairing(
        server.host(),
        server.port(),
        Duration::from_secs(5),
        &cancel,
    )
    .unwrap();
    assert!(client.is_paired());
    assert!(!creds.token.is_empty());
    assert_eq!(info.device_model.as_deref(), Some("F2 Ultra"));

    let payload = b"GOLDEN-XF-PAYLOAD-0123456789abcdef";
    let armed = client
        .upload_and_prepare_job(
            &V2UploadTarget::GsXf {
                task_id: "golden-task-001".into(),
            },
            payload,
        )
        .unwrap();
    assert_eq!(armed.mode, V2WorkMode::WorkReady);
    assert_eq!(
        server.uploaded_files(),
        vec![("tmp.xf".to_string(), payload.to_vec())]
    );

    // Trigger physical start button and verify WORK_STARTED -> Stop -> WORK_STOPPED.
    server.trigger_start_button();
    let mut saw_started = false;
    for _ in 0..20 {
        for ev in client.next_event(Duration::from_millis(50)).unwrap() {
            if matches!(
                ev,
                V2DeviceEvent::Process {
                    action: V2ProcessAction::Start
                }
            ) {
                saw_started = true;
            }
        }
        if saw_started {
            break;
        }
    }
    assert!(saw_started, "expected WORK_STARTED transition");

    let stop_report = client.stop().unwrap();
    assert!(stop_report.confirmed_idle);
    assert_eq!(server.current_state().mode, V2WorkMode::Idle);

    // Every PiLight golden `W ...` request must appear verbatim in Beam Bench's wire transcript
    // (Beam Bench additionally polls `/v1/device/runtime-infos` to confirm idle state).
    let actual_writes: Vec<String> = server
        .instruction_transcript()
        .into_iter()
        .filter(|l| l.starts_with("W "))
        .collect();
    let expected_writes: Vec<&String> = golden_lines
        .iter()
        .filter(|l| l.starts_with("W "))
        .collect();
    let mut cursor = 0usize;
    for exp in &expected_writes {
        let found = actual_writes[cursor..].iter().position(|w| w == *exp);
        assert!(
            found.is_some(),
            "golden request `{exp}` not found in order in Beam Bench transcript:\n{}",
            actual_writes.join("\n")
        );
        cursor += found.unwrap() + 1;
    }

    // 2. Verify WORK_FINISHED vs WORK_STOPPED distinction + confirmed Stop retry.
    let mut retry_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2Ultra);
    retry_cfg.fail_stop_attempts = 2;
    let retry_server = VirtualXToolV2::start(retry_cfg).unwrap();
    let creds = V2PairedCredentials {
        client_id: "golden-retry".into(),
        token: "test-pair-token".into(),
        device_sn: None,
        device_model: None,
    };
    let (mut client2, _) =
        V2Client::connect_and_identify(retry_server.host(), retry_server.port(), Some(&creds))
            .unwrap();
    // Job 1 finishes normally -> WORK_FINISHED -> Finish event (not Cancel).
    client2
        .upload_and_prepare_job(
            &V2UploadTarget::GsXf {
                task_id: "golden-task-002".into(),
            },
            payload,
        )
        .unwrap();
    retry_server.trigger_start_button();
    retry_server.trigger_job_finish();
    let mut saw_finish = false;
    for _ in 0..20 {
        for ev in client2.next_event(Duration::from_millis(50)).unwrap() {
            assert!(
                !matches!(
                    ev,
                    V2DeviceEvent::Process {
                        action: V2ProcessAction::Cancel
                    }
                ),
                "normal WORK_FINISHED must not translate as Cancel"
            );
            if matches!(
                ev,
                V2DeviceEvent::Process {
                    action: V2ProcessAction::Finish
                }
            ) {
                saw_finish = true;
            }
        }
        if saw_finish {
            break;
        }
    }
    assert!(saw_finish, "expected WORK_FINISHED -> Finish");

    // Job 2 is stopped while active with 2 initial 503 stop refusals -> retries until confirmed idle.
    client2
        .upload_and_prepare_job(
            &V2UploadTarget::GsXf {
                task_id: "golden-task-003".into(),
            },
            payload,
        )
        .unwrap();
    retry_server.trigger_start_button();
    let report = client2
        .stop_with_options(V2StopOptions {
            max_attempts: 4,
            retry_delay: Duration::from_millis(20),
            confirm_timeout: Duration::from_secs(3),
        })
        .unwrap();
    assert!(report.confirmed_idle);
    assert_eq!(report.attempts, 3);
    assert_eq!(retry_server.stop_requests_received(), 3);
}

// ------------------------------------------------------------------ Case 10
#[test]
fn golden_10_loopback_p3_two_pass_measure_and_bare_bed_rejection() {
    let text = golden_text("session_p3_measure_bed_lift.txt");
    let lines: Vec<&str> = text.lines().collect();

    let expected_result = lines[0];
    let expected_bare_bed = lines[1];
    assert_eq!(
        format!("BARE_BED_LIMIT {:.2}", P3_BED_FOCUS_V + P3_MOST_BELOW),
        expected_bare_bed.split(" REJECT_SAMPLE ").next().unwrap()
    );

    let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
    cfg.pairing_mode = VirtualPairingMode::PreAuthorized {
        token: "golden-pair-token".into(),
    };
    cfg.simulated_p3_surface_distance_mm = 148.3;
    let server = VirtualXToolV2::start(cfg).unwrap();
    let creds = V2PairedCredentials {
        client_id: "golden-p3".into(),
        token: "golden-pair-token".into(),
        device_sn: None,
        device_model: None,
    };
    let (mut client, _) =
        V2Client::connect_and_identify(server.host(), server.port(), Some(&creds)).unwrap();
    server.clear_instruction_transcript();

    let measured = client
        .measure_distance(V2MeasureRequest::P3BedLift {
            x_mm: 450.0,
            y_mm: 220.0,
            bed_width_mm: 915.0,
        })
        .unwrap();
    assert_eq!(
        format!(
            "RESULT focus_v={:.3} height_mm={:.1} d1=148.300 d2={:.3}",
            measured.focus_axis_mm.unwrap(),
            measured.material_height_mm,
            measured.sensor_distance_mm.unwrap()
        ),
        expected_result
    );

    // Compare the exact two-pass Measure RPC transcript line-for-line against PiLight@1aed62f
    // (skipping the initial parity lines 2..4 in the fixture since connect_and_identify already paired).
    let expected_measure_transcript: Vec<&str> = lines[4..].to_vec();
    let actual_transcript = server.instruction_transcript();
    assert_eq!(
        actual_transcript.len(),
        expected_measure_transcript.len(),
        "P3 Measure exchange count mismatch:\nactual:\n{}\nexpected:\n{}",
        actual_transcript.join("\n"),
        expected_measure_transcript.join("\n")
    );
    for (idx, (actual, expected)) in actual_transcript
        .iter()
        .zip(expected_measure_transcript.iter())
        .enumerate()
    {
        assert_eq!(
            actual, expected,
            "P3 Measure transcript differs from PiLight@1aed62f at line {idx}"
        );
    }

    // Bare-bed rejection (> 181.85 mm): must fail closed WITHOUT sending a bed-lift `go_to` V move,
    // and must still switch the IR sensor off and return the head to (0, 0).
    let mut bad_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
    bad_cfg.simulated_p3_surface_distance_mm = 157.0; // target lift = 182.70 > 181.85
    let bad_server = VirtualXToolV2::start(bad_cfg).unwrap();
    let bad_creds = V2PairedCredentials {
        client_id: "golden-p3-bad".into(),
        token: "test-pair-token".into(),
        device_sn: None,
        device_model: None,
    };
    let (mut bad_client, _) =
        V2Client::connect_and_identify(bad_server.host(), bad_server.port(), Some(&bad_creds))
            .unwrap();
    bad_server.clear_instruction_transcript();

    let err = bad_client
        .measure_distance(V2MeasureRequest::P3BedLift {
            x_mm: 450.0,
            y_mm: 220.0,
            bed_width_mm: 915.0,
        })
        .unwrap_err();
    assert!(
        matches!(err, V2Error::InvalidMeasurement(_)),
        "expected InvalidMeasurement for bare bed > 181.85 mm, got {err:?}"
    );
    let bad_transcript = bad_server.instruction_transcript();
    assert!(
        !bad_transcript.iter().any(|l| l.contains("\"f\":2400")),
        "bare-bed rejection must never move the bed lift:\n{}",
        bad_transcript.join("\n")
    );
    assert!(
        bad_transcript
            .iter()
            .any(|l| l.contains("\"action\":\"ir_light_control\",\"type\":\"off\"")),
        "bare-bed rejection must still turn IR off"
    );
}
