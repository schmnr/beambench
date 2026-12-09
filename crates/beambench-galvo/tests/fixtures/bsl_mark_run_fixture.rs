//! List activity for the recording-only G3 job fixture.
use super::{FAIL, LOG, OUTPUTS, POSITION, SeqCst};
use std::{fmt::Write, sync::Mutex};

#[derive(Default)]
struct Run {
    held: bool,
    active: bool,
    poll: u32,
    previous_end: u32,
}
static RUN: Mutex<Run> = Mutex::new(Run {
    held: false,
    active: false,
    poll: 0,
    previous_end: u32::MAX,
});

pub(super) fn reset() {
    *RUN.lock().unwrap() = Run {
        previous_end: u32::MAX,
        ..Run::default()
    };
}

#[unsafe(no_mangle)]
pub extern "system" fn acquire_card(card: u32) -> u32 {
    let mut run = RUN.lock().unwrap();
    writeln!(LOG.lock().unwrap(), "acquire {card}").unwrap();
    if card != 0 || run.held {
        return 1;
    }
    run.held = true;
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn release_card(card: u32) -> u32 {
    let mut run = RUN.lock().unwrap();
    writeln!(LOG.lock().unwrap(), "release {card}").unwrap();
    if card != 0 || !run.held {
        return 1;
    }
    run.held = false;
    0
}

#[cfg(not(missing_execute))]
#[unsafe(no_mangle)]
pub extern "system" fn n_execute_list(card: u32, slot: u32) -> u32 {
    let mut run = RUN.lock().unwrap();
    writeln!(LOG.lock().unwrap(), "execute {card} {slot}").unwrap();
    if card != 0 || slot != 1 || !run.held || run.active || POSITION.load(SeqCst) == 0 {
        return 1;
    }
    run.active = true;
    run.poll = 0;
    let fail = *FAIL.lock().unwrap();
    u32::from(fail & 32768 != 0 || (fail & 524288 != 0 && run.previous_end != u32::MAX))
}

#[unsafe(no_mangle)]
pub extern "system" fn n_stop_execution(card: u32) -> u32 {
    let mut run = RUN.lock().unwrap();
    writeln!(LOG.lock().unwrap(), "stop {card}").unwrap();
    if card != 0 || !run.held || *FAIL.lock().unwrap() & 65536 != 0 {
        return 1;
    }
    run.active = false;
    0
}

// Inject a one-poll readback fault only while a list is executing.
pub(super) const BUSY_SELECTOR: u32 = 1 << 20;
pub(super) const BUSY_OTHER_OUTPUT: u32 = 1 << 21;
pub(super) const BUSY_READ_ERROR: u32 = 1 << 22;
pub(super) const SECOND_BUSY_SELECTOR: u32 = 1 << 23;

pub(super) const BUSY_COVER: u32 = 1 << 24;
pub(super) const BUSY_OTHER_INPUT: u32 = 1 << 25;
pub(super) const BUSY_INPUT_ERROR: u32 = 1 << 26;
const CHANGE_CONTROLLER: u32 = 1 << 27;

// Optional call-boundary trace for interrupting a specific poll without sleeps.
pub(super) fn trace_read(name: &str) {
    if *FAIL.lock().unwrap() & (1 << 28) != 0 {
        writeln!(LOG.lock().unwrap(), "read {name}").unwrap();
    }
}

pub(super) fn identity_changed() -> bool {
    let run = RUN.lock().unwrap();
    run.previous_end != u32::MAX && *FAIL.lock().unwrap() & CHANGE_CONTROLLER != 0
}

pub(super) fn busy_faults() -> u32 {
    let run = RUN.lock().unwrap();
    if !run.active || run.poll != 2 {
        return 0;
    }
    let flags = *FAIL.lock().unwrap();
    if flags & SECOND_BUSY_SELECTOR != 0 && run.previous_end != u32::MAX {
        return BUSY_SELECTOR;
    }
    flags
        & (BUSY_SELECTOR
            | BUSY_OTHER_OUTPUT
            | BUSY_READ_ERROR
            | BUSY_COVER
            | BUSY_OTHER_INPUT
            | BUSY_INPUT_ERROR)
}

pub(super) fn list_bits(default: u32) -> u32 {
    let mut run = RUN.lock().unwrap();
    if !run.active {
        return default;
    }
    run.poll += 1;
    if *FAIL.lock().unwrap() & 131072 != 0 || run.poll < 4 {
        0x100
    } else {
        0
    }
}

pub(super) fn board_sample() -> (u32, u32) {
    let mut run = RUN.lock().unwrap();
    // Lose the connection on the final poll. Retain the ready bit and end
    // position through recovery to model a stale, apparently complete list.
    if run.poll >= 4 && *FAIL.lock().unwrap() & (1 << 31) != 0 {
        return (0xff000001, POSITION.load(SeqCst));
    }
    if !run.active {
        return (0xff000003, run.previous_end);
    }
    let mut end = POSITION.load(SeqCst);
    if super::COUNTER_CASE.load(SeqCst) == 1 { end = end.saturating_sub(1); }
    let fail = *FAIL.lock().unwrap();
    if run.poll == 1 {
        writeln!(LOG.lock().unwrap(), "cached {}", run.previous_end).unwrap();
        (0xff000003, run.previous_end)
    } else if run.poll < 4 || fail & 131072 != 0 {
        if run.poll == 2 {
            writeln!(LOG.lock().unwrap(), "busy {end}").unwrap();
        }
        (0xff000002, end)
    } else {
        if super::END_MARKER.swap(0, SeqCst) != 0 && super::COUNTER_CASE.load(SeqCst) != 2 {
            super::MARK_COUNT.fetch_add(1, SeqCst);
        }
        run.previous_end = end;
        run.active = false;
        if fail & 262144 != 0 {
            OUTPUTS.fetch_xor(1, SeqCst);
        }
        writeln!(LOG.lock().unwrap(), "idle {end}").unwrap();
        (0xff000003, end)
    }
}
