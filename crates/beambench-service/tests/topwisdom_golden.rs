//! Byte-for-byte golden parity tests for Beam Bench's offline TopWisdom `.out`
//! encoder against MIT-licensed PiLight (`1aed62f`, `pilight_core::topwisdom_job::out`).
//!
//! Only the 21-byte fixed job-name slot (`b"beambench"` vs. `b"pilight"` at plain
//! bytes `8..29`) is normalized before asserting 100% byte-for-byte equality.
//! The `0xE3 0x02` XOR checksum seeded at `0x2A` is verified verbatim.
//!
//! Offline file export only — never run on physical hardware by the project.

use std::path::PathBuf;

use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::{MachineProfile, WorkspaceOrigin};
use beambench_planner::{
    DepthPassTag, DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection,
    ScanRun, Scanline,
};
use beambench_service::ops::offline_exporters::{
    MAX_PARTS, OfflineExportMetadata, OfflineMachineFileFormat,
    compile_offline_machine_file_with_metadata,
};
use chrono::Utc;
use sha2::{Digest, Sha256};
use uuid::Uuid;

const TOPWISDOM_KEY: u8 = 0x63;
const TOPWISDOM_CHECKSUM_SEED: u8 = 0x2A;
const NORMALIZED_JOB_NAME: [u8; 21] = [0u8; 21];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn split_commands(plain: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=plain.len() {
        if i == plain.len() || plain[i] >= 0x80 {
            out.push(&plain[start..i]);
            start = i;
        }
    }
    out
}

fn golden_lines(name: &str) -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/topwisdom_golden")
        .join(format!("{name}.txt"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("missing {}: {err}", path.display()))
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn normalize_topwisdom(scrambled: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut plain: Vec<u8> = scrambled.iter().map(|&b| b ^ TOPWISDOM_KEY).collect();
    assert!(plain.len() >= 33, "TopWisdom output too short");
    assert_eq!(
        &plain[0..2],
        &[0xE2, 0x00],
        "missing 0xE2 0x00 length header"
    );
    assert_eq!(
        &plain[6..8],
        &[0xE2, 0x01],
        "missing 0xE2 0x01 job name header"
    );
    assert_eq!(&plain[8..17], b"beambench", "expected Beam Bench job name");
    assert!(
        plain[17..29].iter().all(|&b| b == 0),
        "job name slot must be zero-padded"
    );

    // Verify checksum over payload after the 21-byte name slot using seed 0x2A.
    let payload = &plain[29..plain.len() - 4];
    let checksum = payload
        .iter()
        .fold(TOPWISDOM_CHECKSUM_SEED, |acc, &b| acc ^ b);
    let tail = &plain[plain.len() - 4..];
    assert_eq!(&tail[0..2], &[0xE3, 0x02], "missing 0xE3 0x02 checksum");
    assert_eq!(tail[2], checksum >> 7, "checksum high 7-bit byte mismatch");
    assert_eq!(tail[3], checksum & 0x7F, "checksum low 7-bit byte mismatch");

    // Normalize only the 21-byte job-name slot.
    plain[8..29].copy_from_slice(&NORMALIZED_JOB_NAME);
    let norm_scrambled: Vec<u8> = plain.iter().map(|&b| b ^ TOPWISDOM_KEY).collect();
    (plain, norm_scrambled)
}

fn assert_topwisdom_golden(name: &str, raw: &[u8]) -> Vec<Vec<u8>> {
    let (plain, norm_scrambled) = normalize_topwisdom(raw);
    let cmds: Vec<Vec<u8>> = split_commands(&plain)
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();

    let mut actual_lines: Vec<String> =
        cmds.iter().map(|cmd| format!("CMD {}", hex(cmd))).collect();
    actual_lines.push(format!("BYTES {}", norm_scrambled.len()));
    actual_lines.push(format!("SHA256 {}", sha256_hex(&norm_scrambled)));

    let expected_lines = golden_lines(name);
    for (idx, (actual, expected)) in actual_lines.iter().zip(&expected_lines).enumerate() {
        assert_eq!(
            actual, expected,
            "TopWisdom golden `{name}` differs at line {idx}"
        );
    }
    assert_eq!(
        actual_lines.len(),
        expected_lines.len(),
        "TopWisdom golden `{name}` line count differs"
    );
    cmds
}

fn read_num35_signed(b: &[u8]) -> i64 {
    let mut v: u64 = 0;
    for &byte in b.iter().take(5) {
        v = (v << 7) | u64::from(byte & 0x7F);
    }
    if v & (1 << 34) != 0 {
        (v | !((1u64 << 35) - 1)) as i64
    } else {
        v as i64
    }
}

fn profile_900x600() -> MachineProfile {
    MachineProfile {
        bed_width_mm: 900.0,
        bed_height_mm: 600.0,
        origin: WorkspaceOrigin::TopLeft,
        ..MachineProfile::default()
    }
}

fn make_plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
    ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        revision_hash: "golden-topwisdom".to_string(),
        created_at: Utc::now(),
        bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(900.0, 600.0)),
        total_distance_mm: 0.0,
        estimated_duration_secs: 0.0,
        segments,
        layer_order: Vec::new(),
        warnings: Vec::new(),
        failed_entries: Vec::new(),
    }
}

fn vector_segment(
    polyline: Vec<Point2D>,
    closed: bool,
    power_percent: f64,
    speed_mm_s: f64,
    layer_id: &str,
    cut_entry_id: &str,
) -> PlanSegment {
    PlanSegment::Vector {
        polyline,
        closed,
        power_percent,
        speed_mm_min: speed_mm_s * 60.0,
        layer_id: layer_id.to_string(),
        cut_entry_id: cut_entry_id.to_string(),
        perforation_enabled: false,
        perforation_on_ms: 0.0,
        perforation_off_ms: 0.0,
        source_object_id: None,
        source_subpath_index: None,
        wait: Default::default(),
    }
}

fn rect_segment(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    power_percent: f64,
    speed_mm_s: f64,
    layer_id: &str,
    cut_entry_id: &str,
) -> PlanSegment {
    vector_segment(
        vec![
            Point2D::new(x, y),
            Point2D::new(x + w, y),
            Point2D::new(x + w, y + h),
            Point2D::new(x, y + h),
        ],
        true,
        power_percent,
        speed_mm_s,
        layer_id,
        cut_entry_id,
    )
}

fn raster_segment(
    scanlines: Vec<Scanline>,
    scan_axis: ScanAxis,
    scan_angle_deg: f64,
    bidir: bool,
    power_percent: f64,
    speed_mm_s: f64,
    layer_id: &str,
    cut_entry_id: &str,
) -> PlanSegment {
    PlanSegment::Raster {
        scanlines,
        line_interval_mm: 0.05,
        direction_mode: if bidir {
            DirectionMode::Bidirectional
        } else {
            DirectionMode::Unidirectional
        },
        power_mode: PowerMode::Binary,
        speed_mm_min: speed_mm_s * 60.0,
        layer_id: layer_id.to_string(),
        cut_entry_id: cut_entry_id.to_string(),
        scan_angle_deg,
        scan_origin: Point2D::new(0.0, 0.0),
        overscan_mm: 0.0,
        outlines: Vec::new(),
        scan_axis,
        power_max_percent: power_percent,
        power_min_percent: 0.0,
        dot_width_correction_mm: 0.0,
        ramp_length_mm: 0.0,
        x_pixel_mm: 0.05,
        depth_pass: None,
        wait: Default::default(),
    }
}

#[test]
fn cut_rect_no_air_matches_reference() {
    let profile = profile_900x600();
    let plan = make_plan(vec![rect_segment(
        10.0, 10.0, 33.0, 12.0, 45.5, 62.0, "l1", "e1",
    )]);
    let compiled = compile_offline_machine_file_with_metadata(
        &plan,
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &OfflineExportMetadata::default(),
    )
    .expect("TopWisdom cut_rect_no_air should compile");

    let cmds = assert_topwisdom_golden("cut_rect_no_air", &compiled.bytes);
    let air_cmds: Vec<u8> = cmds
        .iter()
        .filter(|c| c.starts_with(&[0xC0, 0x04]))
        .map(|c| c[2])
        .collect();
    assert_eq!(air_cmds, vec![0]);
}

#[test]
fn cut_full_power_clamp_matches_reference() {
    let profile = profile_900x600();
    let plan = make_plan(vec![rect_segment(
        10.0, 10.0, 33.0, 12.0, 100.0, 62.0, "l1", "e1",
    )]);
    let compiled = compile_offline_machine_file_with_metadata(
        &plan,
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &OfflineExportMetadata::default(),
    )
    .expect("TopWisdom cut_full_power_clamp should compile");

    let cmds = assert_topwisdom_golden("cut_full_power_clamp", &compiled.bytes);
    // 100% power clamps to 16383 -> [0x7F, 0x7F], never overflowing to 16384.
    let max_power = cmds
        .iter()
        .find(|c| c.starts_with(&[0xC0, 0x02]))
        .expect("0xC0 0x02 max power command");
    assert_eq!(&max_power[2..4], &[0x7F, 0x7F]);
}

#[test]
fn scan_rows_x_bidir_matches_reference() {
    let profile = profile_900x600();
    let bars_x = [(10.0, 13.0, 10.2), (39.0, 59.0, 10.0), (63.0, 73.0, 10.0)];
    let mut scanlines = Vec::new();
    for i in 0..=10 {
        let y = 10.0 + i as f64 * 0.05;
        let runs: Vec<ScanRun> = bars_x
            .iter()
            .filter(|b| y > b.2 - 1e-9)
            .map(|b| ScanRun {
                start_x_mm: b.0,
                end_x_mm: b.1,
                power_values: Vec::new(),
            })
            .collect();
        scanlines.push(Scanline {
            y_mm: y,
            runs: runs.into(),
            direction: if i % 2 == 0 {
                ScanDirection::LeftToRight
            } else {
                ScanDirection::RightToLeft
            },
        });
    }
    let plan = make_plan(vec![raster_segment(
        scanlines,
        ScanAxis::Horizontal,
        0.0,
        true,
        40.0,
        250.0,
        "l1",
        "e1",
    )]);
    let mut meta = OfflineExportMetadata::default();
    meta.air_assist_cut_entry_ids.insert("e1".to_string());

    let compiled = compile_offline_machine_file_with_metadata(
        &plan,
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &meta,
    )
    .expect("TopWisdom scan_rows_x_bidir should compile");

    let cmds = assert_topwisdom_golden("scan_rows_x_bidir", &compiled.bytes);
    let modes: Vec<u8> = cmds
        .iter()
        .filter(|c| c.starts_with(&[0xCD, 0x01]))
        .map(|c| c[2])
        .collect();
    assert_eq!(modes, vec![1]);
}

#[test]
fn scan_rows_y_bidir_matches_reference() {
    let profile = profile_900x600();
    let bars_y = [(10.0, 13.0, 10.2), (25.0, 30.0, 10.0)];
    let mut scanlines = Vec::new();
    let mut back = false;
    for (x0, x1, top) in bars_y {
        let steps = ((x1 - x0) / 0.25_f64).round() as i32;
        for i in 0..=steps {
            let x = x0 + i as f64 * 0.25;
            scanlines.push(Scanline {
                // For ScanAxis::Vertical, raster_local_to_world maps (run_x, y_mm) -> (y_mm, run_x).
                y_mm: x,
                runs: vec![ScanRun {
                    start_x_mm: top,
                    end_x_mm: 10.5,
                    power_values: Vec::new(),
                }]
                .into(),
                direction: if back {
                    ScanDirection::RightToLeft
                } else {
                    ScanDirection::LeftToRight
                },
            });
            back = !back;
        }
    }
    let plan = make_plan(vec![raster_segment(
        scanlines,
        ScanAxis::Vertical,
        90.0,
        true,
        40.0,
        250.0,
        "l1",
        "e1",
    )]);
    let mut meta = OfflineExportMetadata::default();
    meta.air_assist_cut_entry_ids.insert("e1".to_string());

    let compiled = compile_offline_machine_file_with_metadata(
        &plan,
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &meta,
    )
    .expect("TopWisdom scan_rows_y_bidir should compile");

    let cmds = assert_topwisdom_golden("scan_rows_y_bidir", &compiled.bytes);
    let modes: Vec<u8> = cmds
        .iter()
        .filter(|c| c.starts_with(&[0xCD, 0x01]))
        .map(|c| c[2])
        .collect();
    assert_eq!(modes, vec![3]);
}

#[test]
fn multi_layer_air_mixed_matches_reference() {
    let profile = profile_900x600();

    // Layer 0: X-fill, air on
    let fill_scanlines: Vec<Scanline> = (0..4)
        .map(|i| Scanline {
            y_mm: 10.0 + i as f64 * 0.1,
            runs: vec![ScanRun {
                start_x_mm: 10.0,
                end_x_mm: 30.0,
                power_values: Vec::new(),
            }]
            .into(),
            direction: if i % 2 == 0 {
                ScanDirection::LeftToRight
            } else {
                ScanDirection::RightToLeft
            },
        })
        .collect();

    // Layer 1: Binary dithered image raster, air on
    let img_scanlines: Vec<Scanline> = (0..4)
        .map(|i| Scanline {
            y_mm: 15.0 + i as f64 * 0.1,
            runs: vec![
                ScanRun {
                    start_x_mm: 12.0,
                    end_x_mm: 18.0,
                    power_values: Vec::new(),
                },
                ScanRun {
                    start_x_mm: 22.0,
                    end_x_mm: 28.0,
                    power_values: Vec::new(),
                },
            ]
            .into(),
            direction: if i % 2 == 0 {
                ScanDirection::LeftToRight
            } else {
                ScanDirection::RightToLeft
            },
        })
        .collect();

    // Layer 2: Cut layer (air off) with 5x5 square + diagonal (relative 14-bit moves)
    // and second 20x10 rectangle (absolute moves + 0xE2 0x02 shape separator).
    let small_with_diag = vector_segment(
        vec![
            Point2D::new(45.0, 20.0),
            Point2D::new(50.0, 20.0),
            Point2D::new(50.0, 25.0),
            Point2D::new(45.0, 25.0),
            Point2D::new(45.0, 20.0),
            Point2D::new(50.0, 25.0),
        ],
        false,
        75.0,
        25.0,
        "l3",
        "e3",
    );
    let large_rect = rect_segment(60.0, 30.0, 20.0, 10.0, 75.0, 25.0, "l3", "e3");

    let plan = make_plan(vec![
        raster_segment(
            fill_scanlines,
            ScanAxis::Horizontal,
            0.0,
            true,
            40.0,
            250.0,
            "l1",
            "e1",
        ),
        raster_segment(
            img_scanlines,
            ScanAxis::Horizontal,
            0.0,
            true,
            35.0,
            200.0,
            "l2",
            "e2",
        ),
        small_with_diag,
        large_rect,
    ]);

    let mut meta = OfflineExportMetadata::default();
    meta.air_assist_cut_entry_ids.insert("e1".to_string());
    meta.air_assist_cut_entry_ids.insert("e2".to_string());

    let compiled = compile_offline_machine_file_with_metadata(
        &plan,
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &meta,
    )
    .expect("TopWisdom multi_layer_air_mixed should compile");

    let cmds = assert_topwisdom_golden("multi_layer_air_mixed", &compiled.bytes);

    let modes: Vec<u8> = cmds
        .iter()
        .filter(|c| c.starts_with(&[0xCD, 0x01]))
        .map(|c| c[2])
        .collect();
    assert_eq!(modes, vec![1, 1, 0]);

    let airs: Vec<u8> = cmds
        .iter()
        .filter(|c| c.starts_with(&[0xC0, 0x04]))
        .map(|c| c[2])
        .collect();
    assert_eq!(airs, vec![1, 1, 0]);

    let bbox_w = read_num35_signed(
        &cmds
            .iter()
            .find(|c| c.starts_with(&[0xE0, 0x07]))
            .expect("0xE0 0x07 width")[2..],
    );
    let bbox_h = read_num35_signed(
        &cmds
            .iter()
            .find(|c| c.starts_with(&[0xE0, 0x09]))
            .expect("0xE0 0x09 height")[2..],
    );
    assert_eq!((bbox_w, bbox_h), (70_000, 30_000));

    // Verify relative 14-bit signed moves (XY 0xA1, X 0xA2, Y 0xA3) and absolute moves (0x80, 0xA0).
    assert!(cmds.iter().any(|c| c[0] == 0xA1));
    assert!(cmds.iter().any(|c| c[0] == 0xA2));
    assert!(cmds.iter().any(|c| c[0] == 0xA3));
    assert!(cmds.iter().any(|c| c[0] == 0xA0));
}

#[test]
fn refusal_matrix_matches_reference() {
    let cases: Vec<String> = golden_lines("refusal_matrix")
        .into_iter()
        .map(|line| {
            let mut parts = line.split_whitespace();
            assert_eq!(parts.next(), Some("CASE"));
            let name = parts.next().expect("case name").to_string();
            assert_eq!(parts.next(), Some("REFUSED"));
            name
        })
        .collect();
    assert_eq!(
        cases,
        vec![
            "grayscale",
            "z_offset",
            "rotary",
            "exceeds_bed",
            "empty_job",
            "too_many_layers"
        ]
    );

    let profile = profile_900x600();
    let sample_rect = rect_segment(10.0, 10.0, 20.0, 10.0, 50.0, 20.0, "l1", "e1");

    // 1. Grayscale refused
    let mut gray_raster = raster_segment(
        vec![Scanline {
            y_mm: 10.0,
            runs: vec![ScanRun {
                start_x_mm: 10.0,
                end_x_mm: 30.0,
                power_values: Vec::new(),
            }]
            .into(),
            direction: ScanDirection::LeftToRight,
        }],
        ScanAxis::Horizontal,
        0.0,
        true,
        50.0,
        100.0,
        "l1",
        "e1",
    );
    if let PlanSegment::Raster { power_mode, .. } = &mut gray_raster {
        *power_mode = PowerMode::Grayscale;
    }
    let err = compile_offline_machine_file_with_metadata(
        &make_plan(vec![gray_raster]),
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &OfflineExportMetadata::default(),
    )
    .unwrap_err();
    assert!(
        err.message.to_lowercase().contains("grayscale"),
        "{}",
        err.message
    );

    // 2. Z offset / Z stepping refused
    let mut z_meta = OfflineExportMetadata::default();
    z_meta.z_offset_cut_entry_ids.insert("e1".to_string(), 1.0);
    let err = compile_offline_machine_file_with_metadata(
        &make_plan(vec![sample_rect.clone()]),
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &z_meta,
    )
    .unwrap_err();
    assert!(err.message.contains("Z offset"), "{}", err.message);

    let mut depth_raster = raster_segment(
        vec![Scanline {
            y_mm: 10.0,
            runs: vec![ScanRun {
                start_x_mm: 10.0,
                end_x_mm: 20.0,
                power_values: Vec::new(),
            }]
            .into(),
            direction: ScanDirection::LeftToRight,
        }],
        ScanAxis::Horizontal,
        0.0,
        true,
        50.0,
        100.0,
        "l1",
        "e1",
    );
    if let PlanSegment::Raster { depth_pass, .. } = &mut depth_raster {
        *depth_pass = Some(DepthPassTag {
            stack: 0,
            pass: 1,
            total: 3,
            cleanup: false,
            round: None,
        });
    }
    let err = compile_offline_machine_file_with_metadata(
        &make_plan(vec![depth_raster]),
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &OfflineExportMetadata::default(),
    )
    .unwrap_err();
    assert!(err.message.contains("Z-stepping"), "{}", err.message);

    // 3. Rotary refused
    let mut rotary_profile = profile.clone();
    rotary_profile.rotary_enabled = true;
    let err = compile_offline_machine_file_with_metadata(
        &make_plan(vec![sample_rect]),
        &rotary_profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &OfflineExportMetadata::default(),
    )
    .unwrap_err();
    assert!(
        err.message.to_lowercase().contains("rotary"),
        "{}",
        err.message
    );

    // 4. Exceeds bed refused
    let err = compile_offline_machine_file_with_metadata(
        &make_plan(vec![rect_segment(
            0.0, 0.0, 901.0, 10.0, 50.0, 20.0, "l1", "e1",
        )]),
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &OfflineExportMetadata::default(),
    )
    .unwrap_err();
    assert!(
        err.message.contains("exceeds the machine bed"),
        "{}",
        err.message
    );

    // 5. Empty job refused
    let err = compile_offline_machine_file_with_metadata(
        &make_plan(vec![]),
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &OfflineExportMetadata::default(),
    )
    .unwrap_err();
    assert!(err.message.contains("Nothing to export"), "{}", err.message);

    // 6. > MAX_PARTS (120) layers refused
    let many: Vec<PlanSegment> = (0..=MAX_PARTS)
        .map(|i| {
            rect_segment(
                10.0,
                10.0,
                10.0,
                10.0,
                50.0,
                20.0 + i as f64,
                &format!("l{i}"),
                &format!("e{i}"),
            )
        })
        .collect();
    let err = compile_offline_machine_file_with_metadata(
        &make_plan(many),
        &profile,
        OfflineMachineFileFormat::TopwisdomOut,
        &OfflineExportMetadata::default(),
    )
    .unwrap_err();
    assert!(err.message.contains("120"), "{}", err.message);
}
