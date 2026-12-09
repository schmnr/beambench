use super::{Board, board};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Run {
    pub held: bool,
    pub start: Option<Instant>,
    executions: u32,
    stops: u32,
    releases: u32,
    polls: u32,
}

#[unsafe(no_mangle)]
pub extern "system" fn acquire_card(card: u32) -> u32 {
    board(|b| {
        if card != 0 || b.run.held || b.scenario == "acquire rejected" {
            return 31;
        }
        b.run.held = true;
        0
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn release_card(card: u32) -> u32 {
    board(|b| {
        b.run.releases += 1;
        if card != 0 || !b.run.held || b.scenario == "release rejected" {
            return 32;
        }
        b.run.held = false;
        0
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn n_execute_list(card: u32, slot: u32) -> u32 {
    board(|b| {
        b.run.executions += 1;
        if (card, slot) != (0, 1)
            || !b.run.held
            || !b.disabled
            || b.opened
            || b.grid_step != 3
            || b.seals != 1
            || b.jumps != 6
            || b.run.executions != 1
        {
            return 33;
        }
        b.run.start = Some(Instant::now());
        eprintln!("simulator received execute");
        u32::from(b.scenario == "execute acknowledgement lost")
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn n_stop_execution(card: u32) -> u32 {
    board(|b| {
        b.run.stops += 1;
        if card != 0 || !b.run.held || b.scenario == "stop rejected" {
            return 34;
        }
        if b.scenario != "stop ineffective" {
            b.run.start = None;
        }
        0
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn fixture_run_counts(
    executions: &mut u32,
    stops: &mut u32,
    releases: &mut u32,
) {
    board(|b| {
        (*executions, *stops, *releases) = (b.run.executions, b.run.stops, b.run.releases);
        0
    });
}

fn completed_jumps(b: &Board) -> u32 {
    if matches!(b.scenario.as_str(), "run red" | "run blue") {
        // Center to (-10,5), four sides, then center, at 10 mm/s.
        let elapsed = b.run.start.unwrap().elapsed().as_secs_f64();
        let diagonal = 10f64.hypot(5.) / 10.;
        [
            diagonal,
            diagonal + 2.,
            diagonal + 3.,
            diagonal + 5.,
            diagonal + 6.,
            2. * diagonal + 6.,
        ]
        .iter()
        .take_while(|t| **t <= elapsed)
        .count() as u32
    } else {
        b.run.polls.min(6)
    }
}

pub(super) fn sample_board(b: &Board, card: u32, word: &mut u32, pos: &mut u32) -> u32 {
    let jumps = completed_jumps(b);
    *word = match b.scenario.as_str() {
        "run disconnected" => 0,
        "never busy" | "buffer always ready" => 3,
        _ if jumps < 6 => 2,
        _ => 3,
    };
    *pos = match b.scenario.as_str() {
        "wrong end" if jumps == 6 => b.position - 1,
        "no intermediate" if jumps < 6 => 0,
        "backwards" if b.run.polls == 3 => 0,
        "replayed tail" if b.run.polls == 3 => b.position,
        _ => jumps * 7,
    };
    u32::from(card != 0 || b.scenario == "run read failed")
}

pub(super) fn sample_list(b: &mut Board, card: u32, bits: &mut u32) -> u32 {
    b.run.polls += 1;
    *bits = match b.scenario.as_str() {
        "never busy" => 0,
        "restarted list" if b.run.polls == 3 => 0,
        "run paused" | "stop rejected" | "stop ineffective" => 0x110,
        "run other slot" => 0x200,
        "run loop" => 0x108,
        "stuck busy" => 0x100,
        _ if completed_jumps(b) < 6 => 0x100,
        _ => 0,
    };
    u32::from(card != 0)
}
