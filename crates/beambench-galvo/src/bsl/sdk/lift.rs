//! One finite focus-lift movement under exclusive card ownership.
use super::{AxisReadback, ListState, success, windows};
use libloading::os::windows::Library;
use std::time::{Duration, Instant};

pub(super) fn step(
    lib: &Library,
    index: u8,
    pulses: i32,
    cancelled: &dyn Fn() -> bool,
) -> Result<AxisReadback, String> {
    type Card = unsafe extern "system" fn(u32) -> u32;
    type Slot = unsafe extern "system" fn(u32, u32) -> u32;
    type Pointer = unsafe extern "system" fn(u32, *mut u32, *mut u32) -> u32;
    type Gate = unsafe extern "system" fn(u32, bool) -> u32;
    type Move = unsafe extern "system" fn(u32, i32, f64, bool, f64, f64, u16) -> u32;
    let missing = |e| format!("Incompatible G3 lift SDK: {e}");
    // lcsApi.h documents relative pulse count, direction, two speeds in pulses/s,
    // and an acceleration time in milliseconds. Bind recovery before staging.
    unsafe {
        let gate = lib.get::<Gate>(b"n_set_laser_control\0").map_err(missing)?;
        let open = lib.get::<Slot>(b"n_set_start_list\0").map_err(missing)?;
        let pointer = lib
            .get::<Pointer>(b"n_get_list_pointer\0")
            .map_err(missing)?;
        let motion = lib.get::<Move>(b"n_set_axis_move\0").map_err(missing)?;
        let seal = lib.get::<Card>(b"n_set_end_of_list\0").map_err(missing)?;
        let execute = lib.get::<Slot>(b"n_execute_list\0").map_err(missing)?;
        let stop = lib.get::<Card>(b"n_stop_execution\0").map_err(missing)?;
        let before = windows::read_axes(lib, Some(index))?;
        let axis = &before.axes[usize::from(index)];
        // The G3 SDK's opposite-direction bit increases the axis counter.
        // At the physical bottom the positive limit is set. Moving up decreases the counter.
        let opposite_direction = pulses > 0;
        if before.axes.iter().any(|axis| !axis.stopped)
            || (pulses < 0 && axis.negative_limit_signal)
            || (pulses > 0 && axis.positive_limit_signal)
        {
            return Err(
                "An axis is moving or the requested lift direction reports a limit.".into(),
            );
        }
        let target = axis
            .position_word
            .checked_add_signed(pulses)
            .ok_or("G3 lift position would overflow its counter.")?;
        let other = usize::from(1 - index);
        let ready = || -> Result<(), String> {
            if cancelled() {
                Err("G3 lift step interrupted.".into())
            } else {
                Ok(())
            }
        };
        let position = || -> Result<(u32, u32), String> {
            let (mut slot, mut pos) = (0, 0);
            success("n_get_list_pointer", pointer(0, &mut slot, &mut pos))?;
            Ok((slot, pos))
        };
        ready()?;
        success("disable marking", gate(0, false))?;
        success("open lift list", open(0, 1))?;
        let staged = (|| {
            if position()? != (1, 0) {
                return Err("G3 lift list did not open empty.".into());
            }
            ready()?;
            success(
                "stage lift step",
                motion(
                    0,
                    i32::from(index),
                    f64::from(pulses.unsigned_abs()),
                    opposite_direction,
                    3200.0,
                    800.0,
                    100,
                ),
            )?;
            let end = position()?;
            if end.0 != 1 || end.1 == 0 {
                return Err("G3 did not stage the lift step.".into());
            }
            Ok::<_, String>(end)
        })();
        let sealed = success("seal lift list", seal(0));
        sealed?;
        let expected = staged?;
        if position()? != expected {
            return Err("The sealed lift list differs from the staged list.".into());
        }
        let current = windows::read_axes(lib, Some(index))?;
        if current.status_word != before.status_word
            || (0..2).any(|i| current.axes[i].position_word != before.axes[i].position_word)
        {
            return Err("G3 axis state changed while preparing the lift step.".into());
        }
        ready()?;
        let run = (|| {
            success("execute lift step", execute(0, 1))?;
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                ready()?;
                let board = windows::read(lib)?;
                if !board.connected {
                    return Err("G3 disconnected during lift movement.".into());
                }
                if board.cache_ready && board.list_state == Some(ListState::Idle) {
                    let reading = windows::read_axes(lib, Some(index))?;
                    if reading.axes[other].position_word != before.axes[other].position_word {
                        return Err("The other G3 axis changed during the lift step.".into());
                    }
                    let lift = &reading.axes[usize::from(index)];
                    if reading.axes.iter().all(|axis| axis.stopped) && lift.position_word == target
                    {
                        return Ok(reading);
                    }
                    if (pulses < 0 && lift.negative_limit_signal)
                        || (pulses > 0 && lift.positive_limit_signal)
                    {
                        return Err(
                            "The lift reported a limit before reaching the requested step.".into(),
                        );
                    }
                }
                if Instant::now() >= deadline {
                    return Err("G3 lift counter did not confirm the requested step.".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })();
        match run {
            Err(error) => {
                success("stop lift list", stop(0))
                    .and_then(|()| windows::confirm_idle(lib))
                    .and_then(|_| windows::read_axes(lib, Some(index)))
                    .and_then(|r| {
                        if r.axes.iter().all(|a| a.stopped) {
                            Ok(())
                        } else {
                            Err("axis still moving".into())
                        }
                    })
                    .map_err(|stop_error| format!("{error} Lift stop unconfirmed: {stop_error}"))?;
                Err(error)
            }
            result => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_lift_steps_use_the_selected_axis_and_require_counter_confirmation() {
        use libloading::os::windows::{
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };
        use std::path::Path;
        let dir = tempfile::tempdir().unwrap();
        let dll = dir.path().join("lift-fixture.dll");
        let build =
            std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
                .current_dir(dir.path())
                .args(["--edition=2024", "--crate-type=cdylib"])
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bsl_lift_dll.rs"))
                .arg("-o")
                .arg(&dll)
                .output()
                .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        unsafe {
            let lib = Library::load_with_flags(
                dll,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
            .unwrap();
            let reset = lib
                .get::<extern "system" fn(u32, bool)>(b"fixture_reset\0")
                .unwrap();
            let runs = lib
                .get::<extern "system" fn() -> u32>(b"fixture_executions\0")
                .unwrap();
            // This DLL intentionally has no acquire/release entry points.
            // An owned connection must run both steps without reacquiring.
            reset(0x101, false);
            for delta in [-1600, 1600] {
                std::thread::scope(|threads| {
                    threads
                        .spawn(|| {
                            windows::on_session_card(&lib, || {
                                windows::with_acquired_card(&lib, || {
                                    step(&lib, 1, delta, &|| false)
                                })
                            })
                            .unwrap();
                            assert!(windows::with_acquired_card(&lib, || Ok(())).is_err());
                        })
                        .join()
                        .unwrap();
                });
            }
            assert_eq!(runs(), 2);
            let axes = windows::read_axes(&lib, Some(1)).unwrap();
            assert_eq!(axes.axes[1].pulses_from_sdk_default, 0);
            for delta in [-1600, -32, 32, 1600] {
                reset(0x101, false);
                let r = step(&lib, 1, delta, &|| false).unwrap();
                assert_eq!(r.axes[1].pulses_from_sdk_default, i64::from(delta));
                assert_eq!(r.axes[0].pulses_from_sdk_default, 0);
                assert_eq!(runs(), 1);
            }
            for (flags, delta, reject, cancel) in [
                (0x901, 1600, false, false),
                (0x501, -1600, false, false),
                (0x001, 1600, false, false),
                (0x101, 1600, true, false),
                (0x101, 1600, false, true),
            ] {
                reset(flags, reject);
                assert!(step(&lib, 1, delta, &|| cancel).is_err());
                assert_eq!(runs(), 0);
            }
        }
    }
}
