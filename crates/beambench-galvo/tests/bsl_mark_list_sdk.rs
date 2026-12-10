#![cfg(all(windows, target_arch = "x86_64"))]
use beambench_core::galvo::{G3SourceSelector, GalvoSourceKind};
use beambench_galvo::bsl::mark_list::{ListCall::*, windows::write_list};
use beambench_galvo::bsl::source::{
    BslSourceOutput, SourceSetup, windows::select_with_output_disabled,
};
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
};
use std::{cell::Cell, path::Path, process::Command};

fn fixture(dir: &Path, missing_mark: bool) -> Library {
    let name = if missing_mark {
        "partial.dll"
    } else {
        "recorder.dll"
    };
    let path = dir.join(name);
    let mut compiler = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    compiler
        .current_dir(dir)
        .args(["--edition=2024", "--crate-type=cdylib"]);
    if missing_mark {
        compiler.args(["--cfg", "missing_mark", "--cfg", "missing_execute"]);
    }
    let result = compiler
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bsl_mark_list_dll.rs"))
        .arg("-o")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    unsafe {
        Library::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .unwrap()
    }
}

fn log(lib: &Library) -> String {
    unsafe {
        let copy = lib
            .get::<unsafe extern "system" fn(*mut u8, usize) -> usize>(b"fixture_copy_log\0")
            .unwrap();
        let mut buf = vec![0; copy(std::ptr::null_mut(), 0)];
        assert_eq!(copy(buf.as_mut_ptr(), buf.len()), buf.len());
        String::from_utf8(buf).unwrap()
    }
}

#[test]
fn recorded_source_changes_hold_output_disabled_and_confirm_only_the_selector_changed() {
    use GalvoSourceKind::{Diode, Fiber};
    let selector = G3SourceSelector {
        output_bit: 4,
        active_high: true,
    };
    let output = |kind| BslSourceOutput::for_marking(selector, kind);
    let fiber = SourceSetup::new(Fiber, Some(3), output(Fiber)).unwrap();
    let diode = SourceSetup::new(Diode, Some(0), output(Diode)).unwrap();
    assert!(SourceSetup::new(Fiber, None, output(Fiber)).is_err());
    assert!(SourceSetup::new(Diode, Some(3), output(Diode)).is_err());
    assert!(SourceSetup::new(Fiber, Some(2), output(Fiber)).is_err());
    assert!(SourceSetup::new(Fiber, Some(3), None).is_err());
    for (bit, mask, value) in [(4, 8, 0), (4, 16, 1), (32, 0, 0)] {
        let port = BslSourceOutput {
            output_bit: bit,
            mask,
            value,
        };
        assert!(SourceSetup::new(Fiber, Some(3), Some(port)).is_err());
    }
    let dir = tempfile::tempdir().unwrap();
    let lib = fixture(dir.path(), false);
    unsafe {
        let reset = lib
            .get::<unsafe extern "system" fn(u32)>(b"fixture_reset\0")
            .unwrap();
        let mut expected = String::new();
        for (setup, before, after) in [
            (fiber, 0x80000009, 0x80000009),
            (diode, 0x80000009, 0x80000019),
            (fiber, 0x80000019, 0x80000009),
        ] {
            let read = select_with_output_disabled(&lib, setup, || false).unwrap();
            assert_eq!((read.output_before, read.output_after), (before, after));
            expected.push_str(&format!("n_set_laser_control 0 false\nn_set_laser_mode 0 {} false\nn_set_laser_control 0 false\nn_write_io_port_mask 0 {} 16\n",setup.mode(),setup.output().value));
        }
        assert_eq!(log(&lib), expected);
        for (fault, error) in [
            (8, "n_set_laser_mode"),
            (16, "cleanup also failed"),
            (32, "selector readback"),
            (64, "selector readback"),
            (128, "n_get_io_status"),
            (256, "idle board"),
        ] {
            reset(fault);
            assert!(
                select_with_output_disabled(&lib, diode, || false)
                    .unwrap_err()
                    .contains(error)
            );
            let trace = log(&lib);
            if fault >= 128 {
                assert!(trace.is_empty());
            } else {
                assert!(trace.ends_with("n_set_laser_control 0 false\n"));
                assert!(!trace.contains("true"));
                assert_eq!(
                    trace.contains("n_write_io_port_mask"),
                    fault == 32 || fault == 64
                );
            }
        }
        reset(0);
        assert!(select_with_output_disabled(&lib, diode, || true).is_err());
        assert!(log(&lib).is_empty());
        let reads = Cell::new(0);
        assert!(
            select_with_output_disabled(&lib, diode, || {
                reads.set(reads.get() + 1);
                reads.get() == 3
            })
            .unwrap_err()
            .contains("interrupted")
        );
        assert_eq!(
            log(&lib),
            "n_set_laser_control 0 false\nn_set_laser_mode 0 0 false\nn_set_laser_control 0 false\nn_set_laser_control 0 false\n"
        );
    }
}

#[test]
fn recording_sdk_receives_typed_list_arguments_and_seals_partial_lists() {
    let dir = tempfile::tempdir().unwrap();
    let lib = fixture(dir.path(), false);
    let calls = [
        NSetStartList { slot: 1 },
        NSetLaserPulses {
            period_us: 31.25,
            pulse_length_us: 1.5,
            mopa_width_ns: 300,
        },
        NSetLaserPower { percent: 63 },
        NSetJumpSpeed {
            mm_per_second: 2000.125,
        },
        NSetMarkSpeed {
            mm_per_second: 50.25,
        },
        NSetLaserDelays {
            on_us: -125,
            off_us: 40000,
        },
        NSetScannerDelays {
            mark_us: 32000,
            polygon_us: 65535,
        },
        NJumpAbs {
            x_mm: -8.5,
            y_mm: 4.25,
        },
        NLongDelay {
            microseconds: 123456,
        },
        NMarkAbs {
            x_mm: 3.125,
            y_mm: -7.75,
        },
        NJumpAbs { x_mm: 0., y_mm: 0. },
        NSetEndOfList,
    ];
    let expected = "n_set_start_list 7 1\nn_set_laser_pulses 7 31.25 1.5 300\nn_set_laser_power 7 63\nn_set_jump_speed 7 2000.125\nn_set_mark_speed 7 50.25\nn_set_laser_delays 7 -125 40000\nn_set_scanner_delays 7 32000 65535\nn_jump_abs 7 -8.5 4.25\nn_long_delay 7 123456\nn_mark_abs 7 3.125 -7.75\nn_jump_abs 7 0 0\nn_set_end_of_list 7\n";
    unsafe {
        let reset = lib
            .get::<unsafe extern "system" fn(u32)>(b"fixture_reset\0")
            .unwrap();
        write_list(&lib, 7, &calls, || false).unwrap();
        assert_eq!(log(&lib), expected);
        for (mode, error, tail) in [
            (1, "n_set_start_list", "n_set_start_list 7 1\n"),
            (
                2,
                "n_mark_abs",
                "n_mark_abs 7 3.125 -7.75\nn_set_end_of_list 7\n",
            ),
            (
                4,
                "n_set_end_of_list",
                "n_jump_abs 7 0 0\nn_set_end_of_list 7\n",
            ),
            (
                6,
                "Closing the partial list also failed",
                "n_mark_abs 7 3.125 -7.75\nn_set_end_of_list 7\n",
            ),
        ] {
            reset(mode);
            assert!(
                write_list(&lib, 7, &calls, || false)
                    .unwrap_err()
                    .contains(error)
            );
            assert!(log(&lib).ends_with(tail));
            assert_eq!(
                log(&lib).matches("n_set_end_of_list").count(),
                usize::from(mode != 1)
            );
        }
        reset(0);
        assert!(write_list(&lib, 7, &calls, || true).is_err());
        assert!(write_list(&lib, 7, &[calls[0], calls[0], NSetEndOfList], || false).is_err());
        assert!(write_list(&lib, 7, &calls[1..], || false).is_err());
        assert!(log(&lib).is_empty());
        let checks = Cell::new(0);
        assert!(
            write_list(&lib, 7, &calls, || {
                checks.set(checks.get() + 1);
                checks.get() == 3
            })
            .unwrap_err()
            .contains("interrupted")
        );
        assert_eq!(
            log(&lib),
            "n_set_start_list 7 1\nn_set_laser_pulses 7 31.25 1.5 300\nn_set_end_of_list 7\n"
        );
        let partial = fixture(dir.path(), true);
        assert!(
            write_list(&partial, 7, &calls, || false)
                .unwrap_err()
                .contains("Incompatible")
        );
        assert!(log(&partial).is_empty());
    }
}

#[test]
fn calibrated_marking_group_stages_in_order_and_rejects_inconsistent_readback() {
    use beambench_galvo::bsl::{
        calibration::AreaProfile,
        staging::{BslDelayMode, CalibratedList, windows::stage_on_idle_card},
    };
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let lib = fixture(dir.path(), false);
    let mut table = [0u8; 256];
    table[..7].copy_from_slice(b"BSLCLDT");
    table[10..18].copy_from_slice(&185f64.to_le_bytes());
    table[18..26].copy_from_slice(&170f64.to_le_bytes());
    std::fs::write(dir.path().join("grid.cor"), table).unwrap();
    let mut area = AreaProfile {
        work_area_mm: 170.,
        galvo_size_mm: 183.4,
        swap_xy: false,
        reverse_x: false,
        reverse_y: true,
        rotation_deg: 0.,
        offset_x_mm: 0.,
        offset_y_mm: 0.,
        grid_file: "grid.cor".into(),
        grid_sha256: format!("{:x}", Sha256::digest(table)),
        lens_map_file: None,
    };
    let grid = area.load(dir.path()).unwrap();
    let source = SourceSetup::new(
        GalvoSourceKind::Diode,
        Some(0),
        Some(BslSourceOutput {
            output_bit: 4,
            value: 16,
            mask: 16,
        }),
    )
    .unwrap();
    let delay = BslDelayMode {
        variable_polygon_delay: true,
        min_jump_delay_us: 123,
        max_jump_delay_us: 423,
        jump_length_limit_mm: 4.25,
    };
    let calls = [
        NSetStartList { slot: 1 },
        NJumpAbs {
            x_mm: -5.,
            y_mm: -2.5,
        },
        NMarkAbs {
            x_mm: 5.,
            y_mm: 2.5,
        },
        NSetEndOfList,
    ];
    let setup = grid.setup();
    let list = CalibratedList::new(source, &setup, &grid, delay, &calls).unwrap();
    area.galvo_size_mm = 185.;
    let other = area.load(dir.path()).unwrap();
    assert!(CalibratedList::new(source, &setup, &other, delay, &calls).is_err());
    for invalid in [f64::NAN, f64::INFINITY, 86.] {
        let mut wrong = calls;
        wrong[2] = NMarkAbs {
            x_mm: 0.,
            y_mm: invalid,
        };
        assert!(CalibratedList::new(source, &setup, &grid, delay, &wrong).is_err());
    }
    let mut wrong = calls;
    wrong[2] = NJumpAbs { x_mm: 0., y_mm: 0. };
    assert!(CalibratedList::new(source, &setup, &grid, delay, &wrong).is_err());
    let expected = concat!(
        "n_set_laser_control 0 false\nn_set_laser_mode 0 0 false\nn_set_laser_control 0 false\nn_write_io_port_mask 0 16 16\n",
        "n_load_correction_file 0 1 256\nn_set_scanahead_params 0 183.4 false false true 0 0 0\nn_select_cor_table 0 true false\n",
        "n_set_delay_mode 0 true 123 423 4.25\nn_set_laser_control 0 false\n",
        "n_set_start_list 0 1\nn_jump_abs 0 -5 -2.5\nn_mark_abs 0 5 2.5\nn_set_end_of_list 0\n"
    );
    unsafe {
        let reset = lib
            .get::<unsafe extern "system" fn(u32)>(b"fixture_reset\0")
            .unwrap();
        let rx = stage_on_idle_card(&lib, &list, &|| false).unwrap();
        assert_eq!(
            (
                rx.slot,
                rx.last_write_position,
                rx.instructions,
                rx.selector.output_after
            ),
            (1, 2, 4, 0x80000019)
        );
        assert_eq!(log(&lib), expected);
        for (fault, error, opened) in [
            (512, "n_set_delay_mode", false),
            (1024, "did not advance", true),
            (2048, "final write", true),
            (4096, "unexpected list", true),
            (8192, "position zero", true),
            (16384, "outputs changed", false),
            (2, "n_mark_abs", true),
            (4, "n_set_end_of_list", true),
        ] {
            reset(fault);
            let error_text = stage_on_idle_card(&lib, &list, &|| false).unwrap_err();
            assert!(error_text.contains(error), "{error_text}");
            let trace = log(&lib);
            assert_eq!(trace.contains("n_set_start_list"), opened);
            assert_eq!(
                trace.matches("n_set_end_of_list").count(),
                usize::from(opened)
            );
            assert!(trace.ends_with("n_set_laser_control 0 false\n"));
        }
        reset(0);
        assert!(stage_on_idle_card(&lib, &list, &|| true).is_err());
        assert!(log(&lib).is_empty());
        let error =
            stage_on_idle_card(&lib, &list, &|| log(&lib).contains("n_jump_abs")).unwrap_err();
        assert!(error.contains("interrupted"), "{error}");
        assert!(
            log(&lib).ends_with(
                "n_jump_abs 0 -5 -2.5\nn_set_end_of_list 0\nn_set_laser_control 0 false\n"
            )
        );
        let partial = fixture(dir.path(), true);
        assert!(stage_on_idle_card(&partial, &list, &|| false).is_err());
        assert!(log(&partial).is_empty());
        let fiber = SourceSetup::new(
            GalvoSourceKind::Fiber,
            Some(3),
            Some(BslSourceOutput {
                output_bit: 4,
                value: 0,
                mask: 16,
            }),
        )
        .unwrap();
        let second = CalibratedList::new(fiber, &setup, &grid, delay, &calls).unwrap();
        let mut diode_calls = calls.to_vec();
        diode_calls.splice(
            1..1,
            [
                NSetLaserPulses {
                    period_us: 20.,
                    pulse_length_us: 0.2,
                    mopa_width_ns: 10,
                },
                NSetMarkSpeed { mm_per_second: 50. },
            ],
        );
        let diode = CalibratedList::new(source, &setup, &grid, delay, &diode_calls).unwrap();
        check_diode_start_stop(&lib, &diode, &list, &second);
        let mut fiber_calls = diode_calls.clone();
        fiber_calls.insert(2, NSetLaserPower { percent: 1 });
        let marking = CalibratedList::new(fiber, &setup, &grid, delay, &fiber_calls).unwrap();
        check_fiber_start_stop(&lib, &marking, &second);
        check_sequence(&lib, &partial, &[list, second]);
    }
}

fn check_sequence(
    lib: &Library,
    partial: &Library,
    lists: &[beambench_galvo::bsl::staging::CalibratedList<'_>],
) {
    use beambench_galvo::bsl::cover::{DoorInput, ObservedCover};
    use beambench_galvo::bsl::staging::windows::run_groups_with_output_disabled;
    use sha2::{Digest, Sha256};
    use std::time::Duration;
    let fingerprint = format!("{:x}", Sha256::digest(b"TEST-G3-RECORDER"));
    let cover = DoorInput::from_alarm(&fingerprint, 7, false).unwrap();
    let timeout = Duration::from_secs(2);
    unsafe {
        let reset = lib
            .get::<unsafe extern "system" fn(u32)>(b"fixture_reset\0")
            .unwrap();
        reset(0);
        let reports =
            run_groups_with_output_disabled(lib, lists, &cover, timeout, &|| false).unwrap();
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[0].staged.selector.output_after, 0x80000019);
        assert_eq!(reports[1].staged.selector.output_after, 0x80000009);
        assert!(
            reports
                .iter()
                .all(|r| r.executed_through == 2 && r.staged.last_write_position == 2)
        );
        let trace = log(lib);
        assert!(trace.starts_with("acquire 0\n") && trace.ends_with("idle 2\nrelease 0\n"));
        assert!(trace.contains("execute 0 1\ncached 4294967295\nbusy 2\nidle 2\nn_set_laser_control 0 false\nn_set_laser_mode 0 3 false"));
        assert!(trace.contains("execute 0 1\ncached 2\nbusy 2\nidle 2"));
        assert!(!trace.contains("n_set_laser_control 0 true") && !trace.contains("stop "));

        for (fault, text, stops) in [
            (32768, "n_execute_list", 1),
            (32768 | 65536, "Stop unconfirmed", 1),
            (131072, "completion was unconfirmed", 1),
            (262144, "Outputs changed", 0),
            (1 << 20, "source selector OUT5 expected high, read low", 1),
            (1 << 22, "n_get_io_status", 1),
            (1 << 24, "cover input IN8", 1),
            ((1 << 24) | 65536, "Stop unconfirmed", 1),
            (1 << 26, "n_read_io_port", 1),
            (1 << 27, "controller differs", 0),
            (2, "n_mark_abs", 0),
        ] {
            reset(fault);
            let limit = if fault == 131072 {
                Duration::from_millis(50)
            } else {
                timeout
            };
            let error =
                run_groups_with_output_disabled(lib, lists, &cover, limit, &|| false).unwrap_err();
            assert!(
                error.contains("G3 group 1") && error.contains(text),
                "{error}"
            );
            let trace = log(lib);
            assert_eq!(trace.matches("stop 0\n").count(), stops);
            assert!(!trace.contains("n_set_laser_mode 0 3 false"));
            assert_eq!(trace.matches("release 0").count(), 1);
        }
        reset(0);
        let error = run_groups_with_output_disabled(lib, lists, &cover, timeout, &|| {
            log(lib).contains("busy 2")
        })
        .unwrap_err();
        assert!(error.contains("stopped") && log(lib).ends_with("stop 0\nrelease 0\n"));
        // Change the simulated pin after the sealed-list check, before dispatch.
        reset(0);
        let write = lib
            .get::<unsafe extern "system" fn(u32, u32, u32) -> u32>(b"n_write_io_port_mask\0")
            .unwrap();
        let sealed_checks = Cell::new(0);
        let change_before_dispatch = || {
            if log(lib).contains("n_set_end_of_list") {
                sealed_checks.set(sealed_checks.get() + 1);
                if sealed_checks.get() == 2 {
                    assert_eq!(write(0, 0, 16), 0);
                }
            }
            false
        };
        let error =
            run_groups_with_output_disabled(lib, lists, &cover, timeout, &change_before_dispatch)
                .unwrap_err();
        assert!(
            error.contains("source selector OUT5 expected high, read low"),
            "{error}"
        );
        let trace = log(lib);
        assert!(!trace.contains("execute 0") && !trace.contains("stop 0"));
        assert!(trace.ends_with("release 0\n"));

        reset(1 << 21);
        let reports =
            run_groups_with_output_disabled(lib, lists, &cover, timeout, &|| false).unwrap();
        assert_eq!(reports.len(), 2);
        assert!(!log(lib).contains("stop 0"));

        let set_inputs = lib
            .get::<unsafe extern "system" fn(u32)>(b"fixture_set_inputs\0")
            .unwrap();
        reset(0);
        set_inputs(0);
        let error =
            run_groups_with_output_disabled(lib, lists, &cover, timeout, &|| false).unwrap_err();
        assert!(error.contains("cover input IN8"), "{error}");
        assert_eq!(log(lib), "acquire 0\nrelease 0\n");
        let low = ObservedCover::from_comparison(&fingerprint, 7, &[0, 128, 0]).unwrap();
        reset(1 << 25);
        set_inputs(0);
        assert_eq!(
            run_groups_with_output_disabled(lib, lists, &low, timeout, &|| false)
                .unwrap()
                .len(),
            2
        );
        reset(1 << 24);
        set_inputs(0);
        let error =
            run_groups_with_output_disabled(lib, lists, &low, timeout, &|| false).unwrap_err();
        assert!(
            error.contains("cover input IN8") && log(lib).ends_with("busy 2\nstop 0\nrelease 0\n"),
            "{error}"
        );

        reset(0);
        let wrong = ObservedCover::from_comparison(&"b".repeat(64), 7, &[0, 128, 0]).unwrap();
        let error =
            run_groups_with_output_disabled(lib, lists, &wrong, timeout, &|| false).unwrap_err();
        assert!(error.contains("controller differs"), "{error}");
        assert_eq!(log(lib), "acquire 0\nrelease 0\n");

        reset(0);
        let open_when_sealed = || {
            if log(lib).contains("n_set_end_of_list") {
                set_inputs(0);
            }
            false
        };
        let error = run_groups_with_output_disabled(lib, lists, &cover, timeout, &open_when_sealed)
            .unwrap_err();
        assert!(error.contains("cover input IN8"), "{error}");
        assert!(!log(lib).contains("execute 0") && !log(lib).contains("stop 0"));

        let post_completion_checks = || {
            log(lib)
                .split_once("idle 2\n")
                .is_some_and(|(_, tail)| tail.ends_with("read identity\nread input\nread output\n"))
        };
        reset(1 << 28);
        let open_between_groups = || {
            if post_completion_checks() {
                set_inputs(0);
            }
            false
        };
        let error =
            run_groups_with_output_disabled(lib, lists, &cover, timeout, &open_between_groups)
                .unwrap_err();
        assert!(
            error.contains("G3 group 2") && error.contains("confirmed for 1 of 2"),
            "{error}"
        );
        assert!(!log(lib).contains("n_set_laser_mode 0 3 false"));

        reset(1 << 23);
        let error =
            run_groups_with_output_disabled(lib, lists, &cover, timeout, &|| false).unwrap_err();
        assert!(
            error.contains("source selector OUT5 expected low, read high"),
            "{error}"
        );
        assert!(error.contains("confirmed for 1 of 2"), "{error}");
        assert!(log(lib).ends_with("busy 2\nstop 0\nrelease 0\n"));

        reset(524288);
        let error =
            run_groups_with_output_disabled(lib, lists, &cover, timeout, &|| false).unwrap_err();
        assert!(
            error.contains("G3 group 2") && error.contains("confirmed for 1 of 2"),
            "{error}"
        );
        assert_eq!(log(lib).matches("execute 0 1").count(), 2);
        assert!(log(lib).ends_with("execute 0 1\nstop 0\nrelease 0\n"));
        reset(1 << 28);
        let stop_between = post_completion_checks;
        let error = run_groups_with_output_disabled(lib, lists, &cover, timeout, &stop_between)
            .unwrap_err();
        assert!(error.contains("cancelled after list completion"), "{error}");
        assert!(log(lib).ends_with("read identity\nread input\nread output\nrelease 0\n"));
        for boundary in [
            "read list",
            "cached 4294967295",
            "read input",
            "read output",
        ] {
            reset(1 << 28);
            let notified = Cell::new(false);
            let stop_once = || {
                let trace = log(lib);
                let Some((_, poll)) = trace.split_once("execute 0 1\n") else {
                    return false;
                };
                poll.lines().any(|line| line == boundary) && !notified.replace(true)
            };
            let error = run_groups_with_output_disabled(lib, lists, &cover, timeout, &stop_once)
                .unwrap_err();
            assert!(error.contains("Execution stopped"), "{error}");
            let trace = log(lib);
            assert!(trace.contains(&format!("{boundary}\nstop 0\n")), "{trace}");
            assert!(trace.ends_with("stop 0\nread board\nread list\nrelease 0\n"));
            assert_eq!(trace.matches("execute 0 1").count(), 1);
            assert!(!trace.contains("n_set_laser_mode 0 3 false"));
        }
        reset(0);
        assert!(run_groups_with_output_disabled(lib, lists, &cover, timeout, &|| true).is_err());
        assert!(log(lib).is_empty());
        let error = run_groups_with_output_disabled(partial, lists, &cover, timeout, &|| false)
            .unwrap_err();
        assert!(error.contains("Incompatible"), "{error}");
        assert!(log(partial).is_empty());
    }
}

fn check_diode_start_stop(
    lib: &Library,
    diode: &beambench_galvo::bsl::staging::CalibratedList<'_>,
    missing_settings: &beambench_galvo::bsl::staging::CalibratedList<'_>,
    fiber: &beambench_galvo::bsl::staging::CalibratedList<'_>,
) {
    use beambench_galvo::bsl::{cover::DoorInput, staging::windows::run_diode_marking_groups};
    use sha2::{Digest, Sha256};
    use std::{slice, time::Duration};
    let fingerprint = format!("{:x}", Sha256::digest(b"TEST-G3-RECORDER"));
    let cover = DoorInput::from_alarm(&fingerprint, 7, false).unwrap();
    let run = |list, cancelled: &dyn Fn() -> bool| unsafe {
        run_diode_marking_groups(
            lib,
            slice::from_ref(list),
            &cover,
            Duration::from_secs(2),
            cancelled,
        )
    };
    let reset = unsafe {
        lib.get::<unsafe extern "system" fn(u32)>(b"fixture_reset\0")
            .unwrap()
    };
    let enabled = "n_set_laser_control 0 true";
    let disabled = "n_set_laser_control 0 false";
    for invalid in [missing_settings, fiber] {
        unsafe { reset(0) };
        assert!(run(invalid, &|| false).is_err());
        assert!(log(lib).is_empty());
    }
    unsafe { reset(0) };
    assert_eq!(run(diode, &|| false).unwrap().len(), 1);
    let trace = log(lib);
    let (staging, marking) = trace.split_once(enabled).unwrap();
    assert!(staging.contains("n_set_end_of_list"));
    assert!(
        marking.contains("execute 0 1")
            && marking.ends_with(&format!("idle 2\n{disabled}\nrelease 0\n"))
    );
    let counter_case = unsafe {
        lib.get::<unsafe extern "system" fn(u32)>(b"fixture_counter_case\0")
            .unwrap()
    };
    unsafe {
        reset(0);
        counter_case(1);
    }
    let completed = run(diode, &|| false).unwrap();
    assert!(completed[0].executed_through < completed[0].staged.last_write_position);
    unsafe {
        reset(0);
        counter_case(2);
    }
    let error = run(diode, &|| false).unwrap_err();
    assert!(
        error.contains("end-of-list acknowledgement missing"),
        "{error}"
    );
    assert!(log(lib).contains("stop 0"));
    unsafe { reset(1 << 31) };
    let error = run(diode, &|| false).unwrap_err();
    for detail in ["disconnected", "Stop unconfirmed", "confirmed for 0 of 1"] {
        assert!(error.contains(detail), "{error}");
    }
    let trace = log(lib);
    assert!(
        trace.contains(&format!(
            "busy 2\n{disabled}\nstop 0\n{disabled}\nrelease 0\n"
        )),
        "{trace}"
    );
    assert_eq!(trace.matches("execute 0 1").count(), 1);
    for (fault, message, executed) in [
        (1 << 29, "n_set_laser_control", false),
        (1 << 30, "Output shutdown unconfirmed", true),
        (32768, "n_execute_list", true),
        (1 << 24, "cover input", true),
        (1 << 20, "source selector", true),
    ] {
        unsafe { reset(fault) };
        let error = run(diode, &|| false).unwrap_err();
        assert!(error.contains(message), "{error}");
        let trace = log(lib);
        let (_, marking) = trace.split_once(enabled).unwrap();
        assert_eq!(marking.contains("execute 0 1"), executed, "{trace}");
        assert!(
            marking.find(disabled).unwrap() < marking.find("stop 0").unwrap(),
            "{trace}"
        );
        assert!(marking.ends_with("release 0\n"));
    }
    unsafe { reset(0) };
    let error = run(diode, &|| {
        assert!(!log(lib).contains("busy 2"), "simulated monitor failure");
        false
    })
    .unwrap_err();
    assert!(error.contains("monitor panicked"));
    let trace = log(lib);
    assert!(trace.contains(&format!("{disabled}\nstop 0\n")));
    for after in [enabled, "busy 2"] {
        unsafe { reset(0) };
        assert!(run(diode, &|| log(lib).contains(after)).is_err());
        let trace = log(lib);
        let (_, marking) = trace.split_once(enabled).unwrap();
        assert_eq!(marking.contains("execute 0 1"), after == "busy 2");
        assert!(marking.find(disabled).unwrap() < marking.find("stop 0").unwrap());
    }
}

fn check_fiber_start_stop(
    lib: &Library,
    fiber: &beambench_galvo::bsl::staging::CalibratedList<'_>,
    missing: &beambench_galvo::bsl::staging::CalibratedList<'_>,
) {
    use beambench_galvo::bsl::{
        cover::DoorInput,
        staging::windows::{SequenceOutcome, run_marking_with_progress},
    };
    use sha2::{Digest, Sha256};
    let fingerprint = format!("{:x}", Sha256::digest(b"TEST-G3-RECORDER"));
    let cover = DoorInput::from_alarm(&fingerprint, 7, false).unwrap();
    let run = |list, cancel: &dyn Fn() -> bool| unsafe {
        run_marking_with_progress(
            lib,
            std::slice::from_ref(list),
            Some(8000),
            &cover,
            std::time::Duration::from_secs(2),
            cancel,
            &|| {},
            &|_| {},
        )
    };
    let reset = unsafe {
        lib.get::<extern "system" fn(u32)>(b"fixture_reset")
            .unwrap()
    };
    let fault = unsafe {
        lib.get::<extern "system" fn(u32)>(b"fixture_counter_case")
            .unwrap()
    };
    reset(0);
    assert!(run(missing, &|| false).is_err());
    assert!(log(lib).is_empty());
    for abort in [false, true] {
        reset(0);
        let outcome = run(fiber, &|| abort && log(lib).contains("busy ")).unwrap();
        assert!(matches!(outcome, SequenceOutcome::Stopped(_)) == abort);
        let trace = log(lib);
        let (start, shutdown) = trace.split_once("oscillator off 0 0").unwrap();
        assert!(start.find("oscillator on 0 8000").unwrap() < start.find("n_mark_abs").unwrap());
        assert_eq!(start.matches("execute 0 1").count(), 1);
        assert!(start.contains("stop 0") == abort);
        assert!(
            start.rfind("n_set_laser_control 0 false").unwrap()
                > start.rfind("n_set_laser_control 0 true").unwrap()
        );
        assert_eq!(shutdown.matches("execute 0 1").count(), 1);
        assert!(
            !shutdown.contains("n_set_laser_control 0 true") && !shutdown.contains("n_mark_abs")
        );
        assert!(shutdown.ends_with("release 0\n"));
    }
    for (flags, mode) in [(0, 3), (32768, 0), (1 << 31, 0)] {
        reset(flags);
        fault(mode);
        let err = run(fiber, &|| false)
            .err()
            .expect("unacknowledged shutdown");
        assert!(
            err.contains("Fiber oscillator shutdown unconfirmed"),
            "{err}"
        );
        assert_eq!(log(lib).matches("n_set_laser_control 0 true").count(), 1);
    }
}
