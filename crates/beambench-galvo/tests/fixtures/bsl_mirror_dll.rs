//! Native x64 test DLL. It has no USB, vendor DLL or optical output.
//! The separate frame_run build adds a simulated list executor.
//! Each function checks an independent specification of the 20 x 10 mm test.
use std::sync::Mutex;

#[cfg(frame_run)]
#[path = "bsl_frame_run_fixture.rs"]
mod bsl_frame_run_fixture;

#[derive(Default)]
struct Board {
    scenario: String,
    disabled: bool,
    opened: bool,
    speed_set: bool,
    jumps: usize,
    seals: u32,
    position: u32,
    grid_step: u8,
    #[cfg(frame_run)]
    run: bsl_frame_run_fixture::Run,
}

static BOARD: Mutex<Option<Board>> = Mutex::new(None);
static EXPECTED_GRID: Mutex<Vec<u8>> = Mutex::new(Vec::new());
#[unsafe(no_mangle)]
pub unsafe extern "system" fn fixture_expect_grid(bytes: *const u8, len: usize) {
    *EXPECTED_GRID.lock().unwrap() = unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec();
}
fn board(f: impl FnOnce(&mut Board) -> u32) -> u32 {
    f(BOARD.lock().unwrap().as_mut().unwrap())
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn fixture_reset(name: *const u8, len: usize) {
    let scenario =
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(name, len) }).into_owned();
    *BOARD.lock().unwrap() = Some(Board {
        scenario,
        ..Default::default()
    });
}
#[unsafe(no_mangle)]
pub extern "system" fn fixture_counts(disabled: &mut bool, seals: &mut u32, jumps: &mut u32) {
    board(|b| {
        *disabled = b.disabled;
        *seals = b.seals;
        *jumps = b.jumps as u32;
        0
    });
}
#[unsafe(no_mangle)]
pub extern "system" fn n_get_status(card: u32, word: &mut u32, pos: &mut u32) -> u32 {
    board(|b| {
        #[cfg(frame_run)]
        if b.run.start.is_some() {
            return bsl_frame_run_fixture::sample_board(b, card, word, pos);
        }
        *word = match b.scenario.as_str() {
            "disconnected" => 1,
            "buffer busy" => 2,
            "disconnect after seal" if b.seals > 0 => 0,
            _ => 0xff000003,
        };
        *pos = 0;
        u32::from(card != 0)
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn n_read_status(card: u32, bits: &mut u32) -> u32 {
    board(|b| {
        #[cfg(frame_run)]
        if b.run.start.is_some() {
            return bsl_frame_run_fixture::sample_list(b, card, bits);
        }
        *bits = match b.scenario.as_str() {
            "other slot busy" => 0x200,
            "busy after seal" if b.seals > 0 => 0x100,
            _ => 0,
        };
        u32::from(card != 0)
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_laser_control(card: u32, enabled: bool) -> u32 {
    board(|b| {
        #[cfg(frame_run)]
        if !b.run.held || (b.seals == 1 && b.scenario == "reassert rejected") {
            return 40;
        }
        if card != 0 || enabled || b.opened || b.scenario == "disable rejected" {
            return 41;
        }
        b.disabled = true;
        0
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_start_list(card: u32, slot: u32) -> u32 {
    board(|b| {
        if b.scenario.starts_with("grid") && b.grid_step != 3 {
            return 56;
        }
        if card != 0 || slot != 1 || !b.disabled || b.opened || b.scenario == "open rejected" {
            return 42;
        }
        b.opened = true;
        if b.scenario == "nonzero start" {
            b.position = 9;
        }
        0
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_scanahead_params(
    card: u32,
    size: f64,
    swap: bool,
    x: bool,
    y: bool,
    angle: f64,
    dx: f64,
    dy: f64,
) -> u32 {
    board(|b| {
        let (expected_size, expected_y) = if b.scenario == "grid blue" || b.scenario == "run blue" {
            (183.4, 0.)
        } else {
            (185., 0.1)
        };
        if card != 0
            || !b.disabled
            || b.opened
            || b.grid_step != 1
            || (size, swap, x, y, angle, dx, dy)
                != (expected_size, false, false, true, 0., 0., expected_y)
            || b.scenario == "grid scan rejected"
        {
            return 50;
        }
        b.grid_step = 2;
        0
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_load_correction_file(
    card: u32,
    path: *const std::ffi::c_char,
    kind: i32,
) -> u32 {
    board(|b| {
        if card != 0 || !b.disabled || b.opened || b.grid_step != 0 || kind != 1 || path.is_null() {
            return 51;
        }
        let Ok(path) = (unsafe { std::ffi::CStr::from_ptr(path) }).to_str() else {
            return 52;
        };
        let Ok(bytes) = std::fs::read(path) else {
            return 53;
        };
        if bytes != *EXPECTED_GRID.lock().unwrap() || b.scenario == "grid load rejected" {
            return 54;
        }
        b.grid_step = 1;
        0
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn n_select_cor_table(card: u32, a: bool, head_b: bool) -> u32 {
    board(|b| {
        if card != 0
            || !b.disabled
            || b.opened
            || b.grid_step != 2
            || !a
            || head_b
            || b.scenario == "grid select rejected"
        {
            return 55;
        }
        b.grid_step = 3;
        0
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn n_get_list_pointer(card: u32, slot: &mut u32, pos: &mut u32) -> u32 {
    board(|b| {
        let sealed = !b.opened && b.seals > 0;
        *slot = if b.scenario == "wrong slot" || (sealed && b.scenario == "sealed wrong slot") {
            2
        } else {
            1
        };
        *pos = b.position;
        if sealed && b.scenario == "sealed wrong end" {
            *pos += 1;
        }
        u32::from(
            card != 0
                || (!b.opened && !sealed)
                || b.scenario == "pointer error"
                || (sealed && b.scenario == "sealed read failed"),
        )
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_jump_speed(card: u32, speed: f64) -> u32 {
    board(|b| {
        if card != 0 || !b.opened || !b.disabled || b.speed_set || speed != 10.0 {
            return 43;
        }
        b.speed_set = true;
        if b.scenario == "counted speed" {
            b.position += 3;
        }
        0
    })
}
#[cfg(not(omit_jump))]
#[unsafe(no_mangle)]
pub extern "system" fn n_jump_abs(card: u32, x: f64, y: f64) -> u32 {
    const EXPECTED: [(f64, f64); 6] = [
        (-10., 5.),
        (10., 5.),
        (10., -5.),
        (-10., -5.),
        (-10., 5.),
        (0., 0.),
    ];
    board(|b| {
        let expected = if b.scenario == "center anchor" {
            [(0., 0.), (0.5, 0.), (0., 0.)].get(b.jumps).copied()
        } else if b.scenario == "repeated center" {
            Some((0., 0.))
        } else {
            EXPECTED.get(b.jumps).copied()
        };
        if card != 0 || !b.opened || !b.disabled || !b.speed_set || expected != Some((x, y)) {
            return 44;
        }
        if matches!(
            b.scenario.as_str(),
            "third jump rejected" | "jump and seal rejected"
        ) && b.jumps == 2
        {
            return 45;
        }
        b.jumps += 1;
        if b.scenario == "center anchor" {
            if b.jumps > 1 {
                b.position += 18;
            }
        } else if !matches!(b.scenario.as_str(), "pointer stalled" | "repeated center") {
            b.position += 7;
        }
        0
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_end_of_list(card: u32) -> u32 {
    board(|b| {
        if card != 0 || !b.opened {
            return 46;
        }
        b.seals += 1;
        b.opened = false;
        u32::from(matches!(
            b.scenario.as_str(),
            "seal rejected" | "jump and seal rejected"
        ))
    })
}
