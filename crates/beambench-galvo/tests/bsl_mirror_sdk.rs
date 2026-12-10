#![cfg(all(windows, target_arch = "x86_64"))]
use beambench_common::geometry::Point2D;
use beambench_galvo::bsl::calibration::{AreaProfile, GridCorrection};
use beambench_galvo::bsl::mirror::{
    MirrorList,
    lcs2::{
        run_calibrated_once, stage_calibrated_on_idle_card, stage_interruptible_on_idle_card,
        stage_on_idle_card,
    },
};
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
};
use sha2::{Digest, Sha256};
use std::sync::atomic::AtomicBool;
use std::{path::Path, process::Command};

fn fixture(dir: &Path, name: &str, cfg: Option<&str>) -> Library {
    let path = dir.join(name);
    let mut compile = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    compile
        .current_dir(dir)
        .args(["--edition=2024", "--crate-type=cdylib"]);
    if let Some(cfg) = cfg {
        compile.args(["--cfg", cfg]);
    }
    let output = compile
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bsl_mirror_dll.rs"))
        .arg("-o")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    // The path is generated in an empty temporary directory exclusively for this test.
    unsafe {
        Library::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .unwrap()
    }
}

fn reset(library: &Library, mode: &str) {
    unsafe {
        library
            .get::<unsafe extern "system" fn(*const u8, usize)>(b"fixture_reset\0")
            .unwrap()(mode.as_ptr(), mode.len());
    }
}

// Successful output disable, seal attempts, and accepted jumps.
fn counts(library: &Library) -> (bool, u32, u32) {
    let (mut disabled, mut seals, mut jumps) = (false, 0, 0);
    unsafe {
        library
            .get::<unsafe extern "system" fn(*mut bool, *mut u32, *mut u32)>(b"fixture_counts\0")
            .unwrap()(&mut disabled, &mut seals, &mut jumps);
    }
    (disabled, seals, jumps)
}

fn check_run_fixture(dir: &Path, list: &MirrorList, grid: &GridCorrection, bytes: &[u8]) {
    let lib = fixture(dir, "mirror-run-test.dll", Some("frame_run"));
    unsafe {
        lib.get::<unsafe extern "system" fn(*const u8, usize)>(b"fixture_expect_grid\0")
            .unwrap()(bytes.as_ptr(), bytes.len());
        let run_counts = || {
            let (mut runs, mut stops, mut releases) = (0, 0, 0);
            lib.get::<unsafe extern "system" fn(*mut u32, *mut u32, *mut u32)>(
                b"fixture_run_counts\0",
            )
            .unwrap()(&mut runs, &mut stops, &mut releases);
            (runs, stops, releases)
        };
        reset(&lib, "run red");
        let cancelled = AtomicBool::new(false);
        let report = run_calibrated_once(&lib, list, grid, &cancelled).unwrap();
        assert_eq!((report.slot, report.executed_through), (1, 42));
        assert!(report.elapsed_ms >= 8236);
        assert_eq!(report.minimum_travel_ms, 7118);
        assert_eq!(counts(&lib), (true, 1, 6));
        assert_eq!(run_counts(), (1, 0, 1));
        for (mode, expected, counts) in [
            ("acquire rejected", "acquire_card", (0, 0, 0)),
            ("other slot busy", "idle lists", (0, 0, 1)),
            ("third jump rejected", "n_jump_abs", (0, 0, 1)),
            ("sealed wrong end", "last confirmed write", (0, 0, 1)),
            ("sealed wrong slot", "unexpected list", (0, 0, 1)),
            ("sealed read failed", "n_get_list_pointer", (0, 0, 1)),
            ("reassert rejected", "n_set_laser_control", (0, 0, 1)),
            ("execute acknowledgement lost", "n_execute_list", (1, 1, 1)),
            ("run disconnected", "disconnected", (1, 1, 1)),
            ("run read failed", "n_get_status", (1, 1, 1)),
            ("run loop", "Unexpected G3 list activity", (1, 1, 1)),
            ("run other slot", "Unexpected G3 list activity", (1, 1, 1)),
            ("run paused", "Unexpected G3 list activity", (1, 1, 1)),
            ("wrong end", "position 41/42", (1, 1, 1)),
            ("backwards", "position 0/42", (1, 1, 1)),
            ("replayed tail", "position 28/42", (1, 1, 1)),
            ("restarted list", "became busy again", (1, 1, 1)),
            ("no intermediate", "intermediate position None", (1, 1, 1)),
            ("buffer always ready", "buffer busy seen=false", (1, 1, 1)),
            ("too fast", "earlier than the commanded travel", (1, 1, 1)),
            ("stop rejected", "stop unconfirmed", (1, 1, 1)),
            (
                "stop ineffective",
                "did not report idle after stop",
                (1, 1, 1),
            ),
        ] {
            reset(&lib, mode);
            let error = run_calibrated_once(&lib, list, grid, &cancelled).unwrap_err();
            assert!(error.contains(expected), "{mode}: {error}");
            if mode == "too fast" {
                assert!(error.contains("Staged through 42"), "{error}");
                assert!(error.contains("minimum 7118 ms"), "{error}");
                let (before, after) = error
                    .split_once("Readings after the stop request:")
                    .unwrap();
                assert!(before.contains("list 0x100, ready false"), "{error}");
                assert!(
                    after.contains("list 0x0, ready true, position 0"),
                    "{error}"
                );
            }
            if mode == "stop rejected" {
                assert!(
                    error.contains("No status sample returned after the stop request."),
                    "{error}"
                );
            }
            assert_eq!(run_counts(), counts, "{mode}");
        }
        reset(&lib, "run red");
        let error = run_calibrated_once(&lib, list, grid, &AtomicBool::new(true)).unwrap_err();
        assert!(error.contains("Cancelled before staging"));
        assert_eq!(counts(&lib), (false, 0, 0));
        assert_eq!(run_counts(), (0, 0, 1));
    }
}

#[test]
fn stages_the_centered_rectangle_through_the_windows_abi_without_hardware() {
    let tmp = tempfile::tempdir().unwrap();
    let library = fixture(tmp.path(), "mirror-test.dll", None);
    let moves = [
        (-10., 5.),
        (10., 5.),
        (10., -5.),
        (-10., -5.),
        (-10., 5.),
        (0., 0.),
    ];
    let list = MirrorList::new(
        170.,
        170.,
        600.,
        moves.map(|(x, y)| Point2D::new(x, y)).to_vec(),
    )
    .unwrap();
    unsafe {
        reset(&library, "normal");
        assert_eq!(stage_on_idle_card(&library, &list).unwrap(), 42);
        assert_eq!(counts(&library), (true, 1, 6));
        // Cancel off the fixture's accepted jump count, independently of the writer.
        for (mode, stop_after) in [
            ("normal", 0),
            ("normal", 2),
            ("normal", 6),
            ("seal rejected", 2),
        ] {
            reset(&library, mode);
            let error = stage_interruptible_on_idle_card(&library, &list, None, &|| {
                counts(&library).2 >= stop_after
            })
            .unwrap_err();
            assert!(error.contains("interrupted"), "{error}");
            if stop_after > 0 {
                assert!(
                    error.contains(&format!(
                        "Confirmed {stop_after} mirror moves through write position {}.",
                        stop_after * 7
                    )),
                    "{error}"
                );
            }
            assert_eq!(
                error.contains("Closing the incomplete list also failed"),
                mode == "seal rejected"
            );
            assert_eq!(
                counts(&library),
                (stop_after > 0, u32::from(stop_after > 0), stop_after)
            );
        }
        reset(&library, "center anchor");
        let center = Point2D::zero();
        let right = Point2D::new(0.5, 0.);
        let anchored = MirrorList::new(170., 170., 600., vec![center, right, right, center])
            .unwrap()
            .with_timed_frame_segments()
            .unwrap();
        assert_eq!(stage_on_idle_card(&library, &anchored).unwrap(), 36);
        assert_eq!(counts(&library), (true, 1, 3));
        reset(&library, "repeated center");
        let empty = MirrorList::new(170., 170., 600., vec![center; 2]).unwrap();
        assert!(
            stage_on_idle_card(&library, &empty)
                .unwrap_err()
                .contains("did not advance")
        );
        assert_eq!(counts(&library), (true, 1, 2));
        reset(&library, "counted speed");
        assert_eq!(stage_on_idle_card(&library, &list).unwrap(), 45);
        assert_eq!(counts(&library), (true, 1, 6));
        for (fault, message, expected_counts) in [
            ("disconnected", "connected", (false, 0, 0)),
            ("buffer busy", "ready buffer", (false, 0, 0)),
            ("other slot busy", "idle lists", (false, 0, 0)),
            ("disable rejected", "n_set_laser_control", (false, 0, 0)),
            ("nonzero start", "position zero", (true, 1, 0)),
            ("wrong slot", "unexpected list", (true, 1, 0)),
            ("pointer stalled", "did not advance", (true, 1, 1)),
            ("third jump rejected", "n_jump_abs", (true, 1, 2)),
            ("seal rejected", "n_set_end_of_list", (true, 1, 6)),
            ("busy after seal", "idle lists", (true, 1, 6)),
            (
                "jump and seal rejected",
                "Closing the incomplete list also failed",
                (true, 1, 2),
            ),
            ("disconnect after seal", "connected", (true, 1, 6)),
            ("open rejected", "n_set_start_list", (true, 0, 0)),
            ("pointer error", "n_get_list_pointer", (true, 1, 0)),
        ] {
            reset(&library, fault);
            let error = stage_on_idle_card(&library, &list).unwrap_err();
            assert!(error.contains(message), "scenario {fault}: {error}");
            assert_eq!(counts(&library), expected_counts, "scenario {fault}");
        }
        let incomplete = fixture(tmp.path(), "incomplete-test.dll", Some("omit_jump"));
        reset(&incomplete, "normal");
        assert!(
            stage_on_idle_card(&incomplete, &list)
                .unwrap_err()
                .contains("Incompatible")
        );
        assert_eq!(counts(&incomplete), (false, 0, 0));
        let filename = "test grid Ω.cor";
        let mut bytes = vec![0x5a; 512];
        bytes[..7].copy_from_slice(b"BSLCLDT");
        bytes[10..18].copy_from_slice(&185.0f64.to_le_bytes());
        bytes[18..26].copy_from_slice(&170.0f64.to_le_bytes());
        // An optional G3 readback exercises the same file handoff with real
        // grid bytes; the only library this test can load is its local fixture.
        if let Some(path) = std::env::var_os("BEAMBENCH_TEST_BSL_GRID") {
            bytes = std::fs::read(path).unwrap();
        }
        library
            .get::<unsafe extern "system" fn(*const u8, usize)>(b"fixture_expect_grid\0")
            .unwrap()(bytes.as_ptr(), bytes.len());
        let mut profile = AreaProfile {
            work_area_mm: 170.,
            galvo_size_mm: 185.,
            swap_xy: false,
            reverse_x: false,
            reverse_y: true,
            rotation_deg: 0.,
            offset_x_mm: 0.,
            offset_y_mm: 0.1,
            grid_file: filename.into(),
            grid_sha256: format!("{:x}", Sha256::digest(&bytes)),
            lens_map_file: None,
        };
        let path = tmp.path().join(filename);
        std::fs::write(&path, &bytes).unwrap();
        let red = profile.load(tmp.path()).unwrap();
        profile.galvo_size_mm = 183.4;
        profile.offset_y_mm = 0.;
        let blue = profile.load(tmp.path()).unwrap();
        check_run_fixture(tmp.path(), &list, &red, &bytes);
        reset(&library, "normal");
        assert!(
            run_calibrated_once(&library, &list, &red, &AtomicBool::new(false))
                .unwrap_err()
                .contains("Incompatible")
        );
        assert_eq!(counts(&library), (false, 0, 0));
        assert_eq!(blue.for_list(&list).unwrap().table_galvo_size_mm, 185.);
        profile.work_area_mm = 171.;
        assert!(profile.load(tmp.path()).is_err());
        profile.work_area_mm = 12.;
        let small = profile.load(tmp.path()).unwrap();
        // No re-opening of the user-supplied path during staging.
        bytes[100] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(profile.load(tmp.path()).is_err());
        for (mode, grid) in [("grid red", &red), ("grid blue", &blue)] {
            reset(&library, mode);
            assert_eq!(
                stage_calibrated_on_idle_card(&library, &list, grid).unwrap(),
                42
            );
            assert_eq!(counts(&library), (true, 1, 6));
        }
        for (fault, expected) in [
            ("grid scan rejected", "n_set_scanahead_params"),
            ("grid load rejected", "n_load_correction_file"),
            ("grid select rejected", "n_select_cor_table"),
        ] {
            reset(&library, fault);
            assert!(
                stage_calibrated_on_idle_card(&library, &list, &red)
                    .unwrap_err()
                    .contains(expected)
            );
            assert_eq!(counts(&library), (true, 0, 0));
        }
        reset(&library, "grid red");
        assert!(
            stage_calibrated_on_idle_card(&library, &list, &small)
                .unwrap_err()
                .contains("work area")
        );
        assert_eq!(counts(&library), (false, 0, 0));
    }
}
