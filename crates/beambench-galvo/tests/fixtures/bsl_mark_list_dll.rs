//! Recording-only Windows ABI fixture. No hardware dependencies.
#[path = "bsl_mark_run_fixture.rs"]
mod run;
use std::fmt::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

static END_MARKER: AtomicU32 = AtomicU32::new(0);
static MARK_COUNT: AtomicU32 = AtomicU32::new(0);
static COUNTER_CASE: AtomicU32 = AtomicU32::new(0);

#[unsafe(no_mangle)]
pub extern "system" fn fixture_counter_case(mode: u32) {
    COUNTER_CASE.store(mode, SeqCst);
}

#[unsafe(no_mangle)]
pub extern "system" fn n_inc_mark_count(_card: u32) -> u32 {
    END_MARKER.store(1, SeqCst);
    LOG.lock().unwrap().push_str("append end marker\n");
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn n_get_mark_count(_card: u32) -> u32 {
    LAST_IO_ERROR.store(0, SeqCst);
    MARK_COUNT.load(SeqCst)
}

static GRID: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static LOG: Mutex<String> = Mutex::new(String::new());
static POSITION: AtomicU32 = AtomicU32::new(0);
static FAIL: Mutex<u32> = Mutex::new(0);
static INPUTS: AtomicU32 = AtomicU32::new(u32::MAX);
static LAST_IO_ERROR: AtomicU32 = AtomicU32::new(0);
static OUTPUTS: AtomicU32 = AtomicU32::new(0x80000009);

#[unsafe(no_mangle)]
pub extern "system" fn fixture_reset(fail: u32) {
    LOG.lock().unwrap().clear();
    GRID.lock().unwrap().clear();
    *FAIL.lock().unwrap() = fail;
    INPUTS.store(u32::MAX, SeqCst);
    LAST_IO_ERROR.store(0, SeqCst);
    OUTPUTS.store(0x80000009, SeqCst);
    POSITION.store(0, SeqCst);
    END_MARKER.store(0, SeqCst);
    COUNTER_CASE.store(0, SeqCst);
    MARK_COUNT.store(0, SeqCst);
    run::reset();
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn fixture_copy_log(dst: *mut u8, capacity: usize) -> usize {
    let log = LOG.lock().unwrap();
    if capacity >= log.len() && !dst.is_null() {
        unsafe { dst.copy_from_nonoverlapping(log.as_ptr(), log.len()) };
    }
    log.len()
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn fixture_copy_grid(dst: *mut u8, capacity: usize) -> usize {
    let grid = GRID.lock().unwrap();
    if capacity >= grid.len() && !dst.is_null() {
        unsafe { dst.copy_from_nonoverlapping(grid.as_ptr(), grid.len()) };
    }
    grid.len()
}

macro_rules! record {
    ($name:ident, $failure:expr $(, $arg:ident: $ty:ty)*) => {
        #[unsafe(no_mangle)]
        pub extern "system" fn $name(card: u32 $(, $arg: $ty)*) -> u32 {
            let mut log = LOG.lock().unwrap();
            write!(log, "{} {}", stringify!($name), card).unwrap();
            $(write!(log, " {}", $arg).unwrap();)*
            log.push('\n');
            let fail = *FAIL.lock().unwrap();
            if fail & $failure != 0 { return 1; }
            match stringify!($name) {
                "n_set_start_list" => { END_MARKER.store(0, SeqCst); POSITION.store(u32::from(fail & 8192 != 0), SeqCst); },
                "n_jump_abs" | "n_mark_abs" if fail & 1024 == 0 => { POSITION.fetch_add(1, SeqCst); }
                "n_set_end_of_list" if fail & 2048 != 0 => { POSITION.fetch_add(1, SeqCst); }
                "n_set_delay_mode" if fail & 16384 != 0 => { OUTPUTS.fetch_xor(1, SeqCst); }
                _ => {}
            }
            0
        }
    };
}

#[unsafe(no_mangle)]
pub extern "system" fn n_enable_laser(card: u32, time: u32) -> u32 {
    writeln!(LOG.lock().unwrap(), "oscillator on {card} {time}").unwrap();
    POSITION.fetch_add(1, SeqCst);
    0
}
#[unsafe(no_mangle)]
pub extern "system" fn n_disable_laser(card: u32, time: u32) -> u32 {
    writeln!(LOG.lock().unwrap(), "oscillator off {card} {time}").unwrap();
    if COUNTER_CASE.load(SeqCst) == 3 { return 1; }
    POSITION.fetch_add(1, SeqCst);
    0
}

record!(n_set_start_list, 1, slot: u32);
record!(n_set_laser_pulses, 0, period: f64, pulse: f64, mopa: u16);
record!(n_set_laser_power, 0, percent: u8);
record!(n_set_jump_speed, 0, speed: f64);
record!(n_set_mark_speed, 0, speed: f64);
record!(n_set_laser_delays, 0, on: i32, off: i32);
record!(n_set_scanner_delays, 0, mark: i32, polygon: i32);
record!(n_jump_abs, 0, x: f64, y: f64);
record!(n_long_delay, 0, duration: u32);
#[cfg(not(missing_mark))]
record!(n_mark_abs, 2, x: f64, y: f64);
record!(n_set_end_of_list, 4);

record!(n_set_laser_mode, 8, mode: u32, red_light: bool);
#[unsafe(no_mangle)]
pub extern "system" fn n_set_laser_control(card: u32, enabled: bool) -> u32 {
    let mut log = LOG.lock().unwrap();
    writeln!(log, "n_set_laser_control {card} {enabled}").unwrap();
    let fail = *FAIL.lock().unwrap();
    u32::from(
        fail & 16 != 0
            || (enabled && fail & (1 << 29) != 0)
            || (!enabled && fail & (1 << 30) != 0 && log.contains("n_set_laser_control 0 true")),
    )
}

#[unsafe(no_mangle)]
pub extern "system" fn n_write_io_port_mask(card: u32, value: u32, mask: u32) -> u32 {
    writeln!(
        LOG.lock().unwrap(),
        "n_write_io_port_mask {card} {value} {mask}"
    )
    .unwrap();
    let fail = *FAIL.lock().unwrap();
    if fail & 32 == 0 {
        let previous = OUTPUTS.load(SeqCst);
        let noise = u32::from(fail & 64 != 0);
        OUTPUTS.store(((previous & !mask) | (value & mask)) ^ noise, SeqCst);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn n_get_io_status(_card: u32) -> u32 {
    run::trace_read("output");
    let fault = run::busy_faults();
    let permanent = *FAIL.lock().unwrap() & 128 != 0;
    LAST_IO_ERROR.store(
        u32::from(permanent || fault & run::BUSY_READ_ERROR != 0),
        SeqCst,
    );
    let transient = match fault {
        run::BUSY_SELECTOR => 1 << 4,
        run::BUSY_OTHER_OUTPUT => 1,
        _ => 0,
    };
    OUTPUTS.load(SeqCst) ^ transient
}

#[unsafe(no_mangle)]
pub extern "system" fn n_get_last_error(_card: u32) -> u32 {
    LAST_IO_ERROR.load(SeqCst)
}

#[unsafe(no_mangle)]
pub extern "system" fn fixture_set_inputs(word: u32) {
    INPUTS.store(word, SeqCst);
}

#[unsafe(no_mangle)]
pub extern "system" fn n_read_io_port(_card: u32) -> u32 {
    run::trace_read("input");
    let flags = run::busy_faults();
    LAST_IO_ERROR.store(u32::from(flags & run::BUSY_INPUT_ERROR != 0), SeqCst);
    let mut word = INPUTS.load(SeqCst);
    if flags & run::BUSY_COVER != 0 {
        word ^= 1 << 7;
    }
    if flags & run::BUSY_OTHER_INPUT != 0 {
        word ^= 1;
    }
    word
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_get_serial_number(card: u32, dst: *mut u8, size: i32) -> u32 {
    run::trace_read("identity");
    let serial = if run::identity_changed() {
        c"OTHER-RECORDER"
    } else {
        c"TEST-G3-RECORDER"
    };
    let bytes = serial.to_bytes_with_nul();
    if card != 0 || dst.is_null() || size < bytes.len() as i32 {
        return 1;
    }
    unsafe { dst.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_get_status(
    _card: u32,
    status: *mut u32,
    position: *mut u32,
) -> u32 {
    run::trace_read("board");
    unsafe {
        (*status, *position) = run::board_sample();
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_read_status(_card: u32, status: *mut u32) -> u32 {
    run::trace_read("list");
    unsafe {
        let default = if *FAIL.lock().unwrap() & 256 != 0 {
            1 << 8
        } else {
            0
        };
        *status = run::list_bits(default);
    }
    0
}

record!(n_set_scanahead_params, 0, size: f64, swap: bool, reverse_x: bool, reverse_y: bool, rotation: f64, x: f64, y: f64);
record!(n_select_cor_table, 0, head_a: bool, head_b: bool);
record!(n_set_delay_mode, 512, variable: bool, min: i32, max: i32, length: f64);

#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_load_correction_file(
    card: u32,
    name: *const std::ffi::c_char,
    format: i32,
) -> u32 {
    let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_str().unwrap();
    let bytes = std::fs::read(name).unwrap();
    writeln!(
        LOG.lock().unwrap(),
        "n_load_correction_file {card} {format} {}",
        bytes.len()
    )
    .unwrap();
    let error = u32::from(format != 1 || !bytes.starts_with(b"BSLCLDT"));
    *GRID.lock().unwrap() = bytes;
    error
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_get_list_pointer(
    _card: u32,
    slot: *mut u32,
    position: *mut u32,
) -> u32 {
    unsafe {
        *slot = if *FAIL.lock().unwrap() & 4096 == 0 {
            1
        } else {
            2
        };
        *position = POSITION.load(SeqCst);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn init_dll() -> u32 {
    LOG.lock().unwrap().push_str("init\n");
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn free_dll() -> u32 {
    LOG.lock().unwrap().push_str("free\n");
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn search_cards() -> u32 {
    1
}

#[unsafe(no_mangle)]
pub extern "system" fn count_cards() -> u32 {
    1
}
