//! Offline lift controller for the Windows ABI test. No device APIs or USB transport.
use std::sync::Mutex;
struct Card {
    position: i32,
    delta: i32,
    flags: u32,
    pointer: u32,
    gated: bool,
    sealed: bool,
    executed: u32,
    reject_move: bool,
}
static CARD: Mutex<Card> = Mutex::new(Card {
    position: 0,
    delta: 0,
    flags: 0x101,
    pointer: 0,
    gated: false,
    sealed: false,
    executed: 0,
    reject_move: false,
});
#[unsafe(no_mangle)]
pub extern "system" fn fixture_reset(flags: u32, reject_move: bool) {
    let mut c = CARD.lock().unwrap();
    *c = Card {
        position: 0,
        delta: 0,
        flags,
        pointer: 0,
        gated: false,
        sealed: false,
        executed: 0,
        reject_move,
    };
}
#[unsafe(no_mangle)]
pub extern "system" fn fixture_executions() -> u32 {
    CARD.lock().unwrap().executed
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_get_status(_: u32, board: *mut u32, pos: *mut u32) -> u32 {
    unsafe {
        *board = 0xff000003;
        *pos = 0;
    }
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_read_status(_: u32, bits: *mut u32) -> u32 {
    unsafe {
        *bits = 0;
    }
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_get_axis_status(
    _: u32,
    bits: *mut u32,
    x: *mut u32,
    y: *mut u32,
) -> u32 {
    let c = CARD.lock().unwrap();
    unsafe {
        *bits = c.flags;
        *x = 0x40000000;
        *y = (0x40000000_i32 + c.position) as u32;
    }
    0
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_laser_control(card: u32, enable: bool) -> u32 {
    if card != 0 || enable {
        return 1;
    }
    CARD.lock().unwrap().gated = true;
    0
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_start_list(_: u32, slot: u32) -> u32 {
    let mut c = CARD.lock().unwrap();
    if !c.gated || slot != 1 {
        return 1;
    }
    c.pointer = 0;
    c.sealed = false;
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn n_get_list_pointer(_: u32, slot: *mut u32, pos: *mut u32) -> u32 {
    unsafe {
        *slot = 1;
        *pos = CARD.lock().unwrap().pointer;
    }
    0
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_axis_move(
    _: u32,
    axis: i32,
    p: f64,
    reverse: bool,
    run: f64,
    start: f64,
    acc: u16,
) -> u32 {
    let mut c = CARD.lock().unwrap();
    if !c.gated
        || c.sealed
        || c.reject_move
        || axis != 1
        || ![32.0, 1600.0].contains(&p)
        || !(0.0 < start && start <= run)
        || acc == 0
    {
        return 33;
    }
    c.pointer = 28;
    c.delta = if reverse { p as i32 } else { -(p as i32) };
    0
}
#[unsafe(no_mangle)]
pub extern "system" fn n_set_end_of_list(_: u32) -> u32 {
    CARD.lock().unwrap().sealed = true;
    0
}
#[unsafe(no_mangle)]
pub extern "system" fn n_execute_list(card: u32, slot: u32) -> u32 {
    let mut c = CARD.lock().unwrap();
    if card != 0 || slot != 1 || !c.sealed || !c.gated || c.pointer == 0 {
        return 1;
    }
    c.position += c.delta;
    c.executed += 1;
    0
}
#[unsafe(no_mangle)]
pub extern "system" fn n_stop_execution(_: u32) -> u32 {
    0
}
