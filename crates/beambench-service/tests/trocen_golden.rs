//! Byte-for-byte golden parity tests for Beam Bench's offline Trocen `.ud5`
//! encoder against MIT-licensed PiLight (`1aed62f`, `pilight_core::trocen_job::ud5`).
//!
//! Asserts 100% byte-for-byte equality on the full XOR-`0x7D` scrambled `.ud5`
//! output (every command packet, both `208 × 208` and `136 × 136` panel preview
//! bitmaps with `0x7F` empty pixel sentinel, and overall SHA-256) with zero
//! normalization.
//!
//! Offline file export only — never run on physical hardware by the project.

use std::collections::BTreeMap;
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

const TROCEN_KEY: u8 = 0x7D;
const TROCEN_EMPTY_PIXEL: u8 = 0x7F;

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
        .join("tests/trocen_golden")
        .join(format!("{name}.txt"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("missing {}: {err}", path.display()))
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn assert_trocen_golden(name: &str, raw: &[u8]) -> Vec<Vec<u8>> {
    let plain: Vec<u8> = raw.iter().map(|&b| b ^ TROCEN_KEY).collect();
    let cmds: Vec<Vec<u8>> = split_commands(&plain)
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();

    let mut actual_lines = Vec::new();
    for cmd in &cmds {
        if (cmd[0] == 0xD2 && cmd.len() == 1 + 208 * 208)
            || (cmd[0] == 0xD3 && cmd.len() == 1 + 136 * 136)
        {
            let side = if cmd[0] == 0xD2 { 208 } else { 136 };
            let pixels = &cmd[1..];
            let mut counts: BTreeMap<u8, usize> = BTreeMap::new();
            let mut non_empty = 0usize;
            for &px in pixels {
                if px != TROCEN_EMPTY_PIXEL {
                    non_empty += 1;
                    *counts.entry(px).or_default() += 1;
                }
            }
            let counts_str = counts
                .into_iter()
                .map(|(k, v)| format!("{k}:{v}"))
                .collect::<Vec<_>>()
                .join(",");
            actual_lines.push(format!(
                "PREVIEW {side} LEN {} NON_EMPTY {non_empty} COUNTS {counts_str} SHA256 {}",
                pixels.len(),
                sha256_hex(pixels)
            ));
        } else {
            actual_lines.push(format!("CMD {}", hex(cmd)));
        }
    }
    actual_lines.push(format!("BYTES {}", raw.len()));
    actual_lines.push(format!("SHA256 {}", sha256_hex(raw)));

    let expected_lines = golden_lines(name);
    for (idx, (actual, expected)) in actual_lines.iter().zip(&expected_lines).enumerate() {
        assert_eq!(
            actual, expected,
            "Trocen golden `{name}` differs at line {idx}"
        );
    }
    assert_eq!(
        actual_lines.len(),
        expected_lines.len(),
        "Trocen golden `{name}` line count differs"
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

fn profile_1200x900(origin: WorkspaceOrigin) -> MachineProfile {
    MachineProfile {
        bed_width_mm: 1200.0,
        bed_height_mm: 900.0,
        origin,
        ..MachineProfile::default()
    }
}

fn make_plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
    ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        revision_hash: "golden-trocen".to_string(),
        created_at: Utc::now(),
        bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(1200.0, 900.0)),
        total_distance_mm: 0.0,
        estimated_duration_secs: 0.0,
        segments,
        layer_order: Vec::new(),
        warnings: Vec::new(),
        failed_entries: Vec::new(),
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
    PlanSegment::Vector {
        polyline: vec![
            Point2D::new(x, y),
            Point2D::new(x + w, y),
            Point2D::new(x + w, y + h),
            Point2D::new(x, y + h),
        ],
        closed: true,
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
        line_interval_mm: 0.1,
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
        x_pixel_mm: 0.1,
        depth_pass: None,
        wait: Default::default(),
    }
}

#[test]
fn cut_rect_matches_reference() {
    let profile = profile_1200x900(WorkspaceOrigin::TopLeft);
    let plan = make_plan(vec![rect_segment(
        590.0, 445.0, 20.0, 10.0, 45.5, 62.0, "l1", "e1",
    )]);
    let compiled = compile_offline_machine_file_with_metadata(
        &plan,
        &profile,
        OfflineMachineFileFormat::TrocenUd5,
        &OfflineExportMetadata::default(),
    )
    .expect("Trocen cut_rect should compile");

    let cmds = assert_trocen_golden("cut_rect", &compiled.bytes);
    let placement = cmds
        .iter()
        .find(|c| c.starts_with(&[0xE8, 0x09]))
        .expect("0xE8 0x09 placement");
    assert_eq!(read_num35_signed(&placement[2..7]), 590_000);
    assert_eq!(read_num35_signed(&placement[7..12]), 445_000);
}

#[test]
fn fast_cut_speed_matches_reference() {
    let profile = profile_1200x900(WorkspaceOrigin::TopLeft);
    let plan = make_plan(vec![rect_segment(
        590.0, 445.0, 20.0, 10.0, 100.0, 1700.0, "l1", "e1",
    )]);
    let mut meta = OfflineExportMetadata::default();
    meta.air_assist_cut_entry_ids.insert("e1".to_string());

    let compiled = compile_offline_machine_file_with_metadata(
        &plan,
        &profile,
        OfflineMachineFileFormat::TrocenUd5,
        &meta,
    )
    .expect("Trocen fast_cut_speed should compile");

    let cmds = assert_trocen_golden("fast_cut_speed", &compiled.bytes);
    // Idle travel stays fixed at 100_000 um/s regardless of cut speed.
    let idle = cmds
        .iter()
        .find(|c| c.starts_with(&[0xE8, 0x61]))
        .expect("0xE8 0x61 idle speed");
    assert_eq!(read_num35_signed(&idle[2..7]), 100_000);
    // High speed (1700 mm/s = 17000 tenths) sets upper bits in 0xDD 0x18.
    let speed_hi = cmds
        .iter()
        .find(|c| c.starts_with(&[0xDD, 0x18]))
        .expect("0xDD 0x18 display speed overflow");
    assert_eq!(speed_hi[2], 1);
}

#[test]
fn multi_layer_preview_thumb_matches_reference() {
    let profile = profile_1200x900(WorkspaceOrigin::BottomLeft);

    let rows: Vec<Scanline> = (0..60)
        .map(|i| Scanline {
            y_mm: 437.0 + i as f64 * 0.1,
            runs: vec![ScanRun {
                start_x_mm: 569.0,
                end_x_mm: 581.0,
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

    let plan = make_plan(vec![
        raster_segment(
            rows,
            ScanAxis::Horizontal,
            0.0,
            true,
            40.0,
            250.0,
            "l1",
            "e1",
        ),
        rect_segment(596.0, 458.0, 5.0, 5.0, 70.0, 35.0, "l2", "e2"),
        rect_segment(611.0, 453.0, 20.0, 10.0, 30.0, 20.0, "l3", "e3"),
    ]);

    let mut meta = OfflineExportMetadata::default();
    meta.air_assist_cut_entry_ids.insert("e1".to_string());
    meta.air_assist_cut_entry_ids.insert("e2".to_string());
    meta.layer_colors_rgb
        .insert("l1".to_string(), [0xFF, 0x00, 0x00]);
    meta.layer_colors_rgb
        .insert("l2".to_string(), [0x00, 0x00, 0xFF]);
    meta.layer_colors_rgb
        .insert("l3".to_string(), [0x00, 0x00, 0x00]);

    let compiled = compile_offline_machine_file_with_metadata(
        &plan,
        &profile,
        OfflineMachineFileFormat::TrocenUd5,
        &meta,
    )
    .expect("Trocen multi_layer_preview_thumb should compile");

    let cmds = assert_trocen_golden("multi_layer_preview_thumb", &compiled.bytes);

    let thumb_208 = cmds
        .iter()
        .find(|c| c[0] == 0xD2)
        .expect("208x208 preview bitmap");
    assert_eq!(thumb_208.len(), 1 + 208 * 208);
    assert!(thumb_208[1..].contains(&TROCEN_EMPTY_PIXEL));
    assert!(thumb_208[1..].contains(&0u8));
    assert!(thumb_208[1..].contains(&1u8));
    assert!(thumb_208[1..].contains(&2u8));

    let thumb_136 = cmds
        .iter()
        .find(|c| c[0] == 0xD3)
        .expect("136x136 preview bitmap");
    assert_eq!(thumb_136.len(), 1 + 136 * 136);
    assert!(thumb_136[1..].contains(&TROCEN_EMPTY_PIXEL));
    assert!(thumb_136[1..].contains(&0u8));
    assert!(thumb_136[1..].contains(&1u8));
    assert!(thumb_136[1..].contains(&2u8));
}

#[test]
fn scan_rows_x_matches_reference() {
    let profile = profile_1200x900(WorkspaceOrigin::TopLeft);
    let bars_x = [
        (568.5, 571.5, 450.2),
        (597.5, 617.5, 450.0),
        (621.5, 631.5, 450.0),
    ];
    let mut scanlines = Vec::new();
    for i in 0..5 {
        let y = 450.0 + i as f64 * 0.1;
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
        OfflineMachineFileFormat::TrocenUd5,
        &meta,
    )
    .expect("Trocen scan_rows_x should compile");

    let cmds = assert_trocen_golden("scan_rows_x", &compiled.bytes);
    let modes: Vec<u8> = cmds
        .iter()
        .filter(|c| c.starts_with(&[0xCB, 0x01]) && c[2] < 0x10)
        .map(|c| c[2])
        .collect();
    assert_eq!(modes, vec![1]);
}

#[test]
fn scan_rows_y_matches_reference() {
    let profile = profile_1200x900(WorkspaceOrigin::TopLeft);
    let bars_y = [(580.0, 583.0, 450.2), (595.0, 600.0, 450.0)];
    let mut scanlines = Vec::new();
    let mut back = false;
    for (x0, x1, top) in bars_y {
        let steps = ((x1 - x0) / 0.25_f64).round() as i32;
        for i in 0..=steps {
            let x = x0 + i as f64 * 0.25;
            scanlines.push(Scanline {
                y_mm: x,
                runs: vec![ScanRun {
                    start_x_mm: top,
                    end_x_mm: 450.5,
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
        OfflineMachineFileFormat::TrocenUd5,
        &meta,
    )
    .expect("Trocen scan_rows_y should compile");

    let cmds = assert_trocen_golden("scan_rows_y", &compiled.bytes);
    let modes: Vec<u8> = cmds
        .iter()
        .filter(|c| c.starts_with(&[0xCB, 0x01]) && c[2] < 0x10)
        .map(|c| c[2])
        .collect();
    assert_eq!(modes, vec![3]);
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

    let profile = profile_1200x900(WorkspaceOrigin::TopLeft);
    let sample_rect = rect_segment(590.0, 445.0, 20.0, 10.0, 50.0, 20.0, "l1", "e1");

    // 1. Grayscale refused
    let mut gray_raster = raster_segment(
        vec![Scanline {
            y_mm: 450.0,
            runs: vec![ScanRun {
                start_x_mm: 590.0,
                end_x_mm: 610.0,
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
        OfflineMachineFileFormat::TrocenUd5,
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
        OfflineMachineFileFormat::TrocenUd5,
        &z_meta,
    )
    .unwrap_err();
    assert!(err.message.contains("Z offset"), "{}", err.message);

    let mut depth_raster = raster_segment(
        vec![Scanline {
            y_mm: 450.0,
            runs: vec![ScanRun {
                start_x_mm: 590.0,
                end_x_mm: 610.0,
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
        OfflineMachineFileFormat::TrocenUd5,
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
        OfflineMachineFileFormat::TrocenUd5,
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
            0.0, 0.0, 1201.0, 10.0, 50.0, 20.0, "l1", "e1",
        )]),
        &profile,
        OfflineMachineFileFormat::TrocenUd5,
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
        OfflineMachineFileFormat::TrocenUd5,
        &OfflineExportMetadata::default(),
    )
    .unwrap_err();
    assert!(err.message.contains("Nothing to export"), "{}", err.message);

    // 6. > MAX_PARTS (120) layers refused
    let many: Vec<PlanSegment> = (0..=MAX_PARTS)
        .map(|i| {
            rect_segment(
                590.0,
                445.0,
                20.0,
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
        OfflineMachineFileFormat::TrocenUd5,
        &OfflineExportMetadata::default(),
    )
    .unwrap_err();
    assert!(err.message.contains("120"), "{}", err.message);
}
