//! A board-neutral virtual galvo board.
//!
//! It executes a [`GalvoCommandList`] one command at a time and records what
//! a real head would have done: where it marked, with which source and
//! parameters, and whether the laser gate, a source or the pointer was left
//! on. Tests use it to prove the properties every backend must keep, most of
//! all that the laser is off when a list ends or is stopped.

use thiserror::Error;

use crate::command::{FieldPoint, GalvoCommand, GalvoCommandList, GalvoListParams};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualBoardState {
    pub position: FieldPoint,
    /// The laser is firing. True only between consecutive marks.
    pub gate_on: bool,
    /// The source that is enabled and ready to fire, if any.
    pub open_source: Option<usize>,
    pub pointer_on: bool,
    pub finished: bool,
    pub stopped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualMark {
    pub source_index: usize,
    pub from: FieldPoint,
    pub to: FieldPoint,
    pub power_percent: f64,
    pub frequency_khz: f64,
    pub pulse_width_ns: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum VirtualStep {
    Executed(GalvoCommand),
    /// The list reached its end earlier. Nothing was executed.
    Finished,
    /// The board was stopped. Nothing was executed.
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum VirtualBoardError {
    #[error("a mark was commanded before any laser parameters were set")]
    MarkWithoutParameters,
    #[error("the list selects source {index}, but the board has {count}")]
    UnknownSource { index: usize, count: usize },
    #[error("a mark was commanded while the framing pointer was on")]
    MarkWhilePointerOn,
    #[error("the list ran out without an end command")]
    ListDidNotEnd,
}

#[derive(Debug, Clone)]
pub struct VirtualGalvoBoard {
    source_count: usize,
    commands: Vec<GalvoCommand>,
    next: usize,
    state: VirtualBoardState,
    params: Option<GalvoListParams>,
    marks: Vec<VirtualMark>,
    jumps: usize,
    delay_micros: u64,
}

impl VirtualGalvoBoard {
    pub fn new(source_count: usize) -> Self {
        Self {
            source_count,
            commands: Vec::new(),
            next: 0,
            state: VirtualBoardState {
                position: FieldPoint::CENTRE,
                gate_on: false,
                open_source: None,
                pointer_on: false,
                finished: false,
                stopped: false,
            },
            params: None,
            marks: Vec::new(),
            jumps: 0,
            delay_micros: 0,
        }
    }

    /// Load a list for execution. The mirrors stay where they are; everything
    /// recorded from an earlier list is cleared.
    pub fn load(&mut self, list: GalvoCommandList) {
        let position = self.state.position;
        *self = Self::new(self.source_count);
        self.state.position = position;
        self.commands = list.commands;
    }

    pub fn state(&self) -> VirtualBoardState {
        self.state
    }

    pub fn marks(&self) -> &[VirtualMark] {
        &self.marks
    }

    pub fn jumps(&self) -> usize {
        self.jumps
    }

    pub fn delay_micros(&self) -> u64 {
        self.delay_micros
    }

    /// Commands executed so far.
    pub fn executed(&self) -> usize {
        self.next
    }

    /// True when nothing can be emitting: gate off, no source open, pointer
    /// off.
    pub fn is_dark(&self) -> bool {
        !self.state.gate_on && self.state.open_source.is_none() && !self.state.pointer_on
    }

    /// Execute the next command.
    pub fn step(&mut self) -> Result<VirtualStep, VirtualBoardError> {
        if self.state.stopped {
            return Ok(VirtualStep::Stopped);
        }
        if self.state.finished {
            return Ok(VirtualStep::Finished);
        }
        let Some(command) = self.commands.get(self.next).cloned() else {
            self.shut_off();
            self.state.finished = true;
            return Err(VirtualBoardError::ListDidNotEnd);
        };
        match command {
            GalvoCommand::SetParameters(ref params) => {
                self.state.gate_on = false;
                if params.source_index >= self.source_count {
                    self.shut_off();
                    return Err(VirtualBoardError::UnknownSource {
                        index: params.source_index,
                        count: self.source_count,
                    });
                }
                self.params = Some(**params);
                self.state.open_source = Some(params.source_index);
            }
            GalvoCommand::Jump(to) => {
                self.state.gate_on = false;
                self.state.position = to;
                self.jumps += 1;
            }
            GalvoCommand::Mark(_)
            | GalvoCommand::SmoothMark(_)
            | GalvoCommand::MarkPoint { .. } => {
                let (to, timed) = match command {
                    GalvoCommand::Mark(to) | GalvoCommand::SmoothMark(to) => (to, false),
                    GalvoCommand::MarkPoint { ticks } => {
                        self.delay_micros += u64::from(ticks) * 10;
                        (self.state.position, true)
                    }
                    _ => unreachable!(),
                };
                let Some(params) = self.params else {
                    self.shut_off();
                    return Err(VirtualBoardError::MarkWithoutParameters);
                };
                if self.state.pointer_on {
                    self.shut_off();
                    return Err(VirtualBoardError::MarkWhilePointerOn);
                }
                self.marks.push(VirtualMark {
                    source_index: params.source_index,
                    from: self.state.position,
                    to,
                    power_percent: params.power_percent,
                    frequency_khz: params.frequency_khz,
                    pulse_width_ns: params.pulse_width_ns,
                });
                self.state.gate_on = !timed;
                self.state.position = to;
            }
            GalvoCommand::Delay { micros } => {
                self.state.gate_on = false;
                self.delay_micros += u64::from(micros);
            }
            GalvoCommand::Pointer { on } => {
                self.state.gate_on = false;
                self.state.pointer_on = on;
            }
            GalvoCommand::End => {
                self.shut_off();
                self.state.finished = true;
            }
        }
        self.next += 1;
        Ok(VirtualStep::Executed(command))
    }

    /// Run until the list ends, an error occurs or the board is stopped.
    pub fn run_to_end(&mut self) -> Result<(), VirtualBoardError> {
        while let VirtualStep::Executed(_) = self.step()? {}
        Ok(())
    }

    /// Stop now. Whatever was on is switched off and the rest of the list is
    /// never executed.
    pub fn stop(&mut self) {
        self.shut_off();
        self.state.stopped = true;
    }

    fn shut_off(&mut self) {
        self.state.gate_on = false;
        self.state.open_source = None;
        self.state.pointer_on = false;
        self.params = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::galvo::GalvoTiming;

    fn params(source_index: usize) -> GalvoListParams {
        GalvoListParams {
            source_index,
            power_percent: 25.0,
            mark_speed_mm_s: 500.0,
            frequency_khz: 40.0,
            pulse_width_ns: Some(100),
            timing: GalvoTiming::default(),
        }
    }

    fn point(x: u16, y: u16) -> FieldPoint {
        FieldPoint::new(x, y)
    }

    fn marking_list() -> GalvoCommandList {
        GalvoCommandList {
            commands: vec![
                GalvoCommand::set_parameters(params(1)),
                GalvoCommand::Jump(point(100, 100)),
                GalvoCommand::Mark(point(200, 100)),
                GalvoCommand::Mark(point(200, 200)),
                GalvoCommand::Jump(point(300, 300)),
                GalvoCommand::Mark(point(400, 300)),
                GalvoCommand::End,
            ],
        }
    }

    #[test]
    fn end_closes_gate_source_and_pointer() {
        let mut board = VirtualGalvoBoard::new(2);
        assert!(board.is_dark());
        board.load(marking_list());
        board.run_to_end().unwrap();
        assert!(board.state().finished);
        assert!(board.is_dark());
        assert_eq!(board.executed(), 7);
        assert_eq!(board.step(), Ok(VirtualStep::Finished));
        assert_eq!(board.executed(), 7);
    }

    #[test]
    fn the_gate_is_on_only_between_consecutive_marks() {
        let mut board = VirtualGalvoBoard::new(2);
        board.load(marking_list());
        let mut gate = Vec::new();
        while let VirtualStep::Executed(_) = board.step().unwrap() {
            gate.push(board.state().gate_on);
        }
        assert_eq!(gate, vec![false, false, true, true, false, true, false]);
    }

    #[test]
    fn marks_record_source_and_parameters() {
        let mut board = VirtualGalvoBoard::new(2);
        board.load(marking_list());
        board.run_to_end().unwrap();
        assert_eq!(board.jumps(), 2);
        assert_eq!(
            board.marks(),
            &[
                VirtualMark {
                    source_index: 1,
                    from: point(100, 100),
                    to: point(200, 100),
                    power_percent: 25.0,
                    frequency_khz: 40.0,
                    pulse_width_ns: Some(100),
                },
                VirtualMark {
                    source_index: 1,
                    from: point(200, 100),
                    to: point(200, 200),
                    power_percent: 25.0,
                    frequency_khz: 40.0,
                    pulse_width_ns: Some(100),
                },
                VirtualMark {
                    source_index: 1,
                    from: point(300, 300),
                    to: point(400, 300),
                    power_percent: 25.0,
                    frequency_khz: 40.0,
                    pulse_width_ns: Some(100),
                },
            ]
        );
    }

    #[test]
    fn stop_mid_list_closes_everything_and_executes_nothing_more() {
        let mut board = VirtualGalvoBoard::new(2);
        board.load(marking_list());
        for _ in 0..3 {
            board.step().unwrap();
        }
        // Mid-mark: the gate is on and a source is open.
        assert!(board.state().gate_on);
        assert_eq!(board.state().open_source, Some(1));
        board.stop();
        assert!(board.is_dark());
        assert!(board.state().stopped);
        assert!(!board.state().finished);
        let position = board.state().position;
        for _ in 0..10 {
            assert_eq!(board.step(), Ok(VirtualStep::Stopped));
        }
        assert_eq!(board.run_to_end(), Ok(()));
        assert_eq!(board.marks().len(), 1);
        assert_eq!(board.executed(), 3);
        assert_eq!(board.state().position, position);
        assert!(board.is_dark());
    }

    #[test]
    fn stop_during_framing_switches_the_pointer_off() {
        let mut board = VirtualGalvoBoard::new(1);
        board.load(GalvoCommandList {
            commands: vec![
                GalvoCommand::Pointer { on: true },
                GalvoCommand::Jump(point(100, 100)),
                GalvoCommand::Jump(point(200, 100)),
                GalvoCommand::Pointer { on: false },
                GalvoCommand::End,
            ],
        });
        board.step().unwrap();
        board.step().unwrap();
        assert!(board.state().pointer_on);
        board.stop();
        assert!(board.is_dark());
    }

    #[test]
    fn frame_list_never_opens_a_source() {
        let mut board = VirtualGalvoBoard::new(1);
        board.load(GalvoCommandList {
            commands: vec![
                GalvoCommand::Pointer { on: true },
                GalvoCommand::Jump(point(100, 100)),
                GalvoCommand::Delay { micros: 500 },
                GalvoCommand::Jump(point(200, 100)),
                GalvoCommand::Pointer { on: false },
                GalvoCommand::End,
            ],
        });
        while let VirtualStep::Executed(_) = board.step().unwrap() {
            assert_eq!(board.state().open_source, None);
            assert!(!board.state().gate_on);
        }
        assert!(board.marks().is_empty());
        assert_eq!(board.jumps(), 2);
        assert_eq!(board.delay_micros(), 500);
        assert!(board.is_dark());
    }

    #[test]
    fn mark_before_parameters_is_an_error_and_leaves_the_board_dark() {
        let mut board = VirtualGalvoBoard::new(1);
        board.load(GalvoCommandList {
            commands: vec![
                GalvoCommand::Jump(point(100, 100)),
                GalvoCommand::Mark(point(200, 100)),
                GalvoCommand::End,
            ],
        });
        assert_eq!(
            board.run_to_end(),
            Err(VirtualBoardError::MarkWithoutParameters)
        );
        assert!(board.marks().is_empty());
        assert!(board.is_dark());
    }

    #[test]
    fn unknown_source_is_an_error() {
        let mut board = VirtualGalvoBoard::new(1);
        board.load(marking_list());
        assert_eq!(
            board.run_to_end(),
            Err(VirtualBoardError::UnknownSource { index: 1, count: 1 })
        );
        assert!(board.is_dark());
    }

    #[test]
    fn marking_with_the_pointer_on_is_an_error() {
        let mut board = VirtualGalvoBoard::new(1);
        board.load(GalvoCommandList {
            commands: vec![
                GalvoCommand::set_parameters(params(0)),
                GalvoCommand::Pointer { on: true },
                GalvoCommand::Jump(point(100, 100)),
                GalvoCommand::Mark(point(200, 100)),
                GalvoCommand::End,
            ],
        });
        assert_eq!(
            board.run_to_end(),
            Err(VirtualBoardError::MarkWhilePointerOn)
        );
        assert!(board.is_dark());
    }

    #[test]
    fn a_list_without_an_end_is_an_error_and_leaves_the_board_dark() {
        let mut board = VirtualGalvoBoard::new(1);
        board.load(GalvoCommandList {
            commands: vec![
                GalvoCommand::set_parameters(params(0)),
                GalvoCommand::Jump(point(100, 100)),
                GalvoCommand::Mark(point(200, 100)),
            ],
        });
        assert_eq!(board.run_to_end(), Err(VirtualBoardError::ListDidNotEnd));
        assert!(board.is_dark());
        assert_eq!(board.step(), Ok(VirtualStep::Finished));
    }

    #[test]
    fn loading_a_new_list_keeps_the_position_and_clears_the_record() {
        let mut board = VirtualGalvoBoard::new(2);
        board.load(marking_list());
        board.run_to_end().unwrap();
        board.load(marking_list());
        assert_eq!(board.state().position, point(400, 300));
        assert!(board.marks().is_empty());
        assert!(!board.state().finished);
        board.run_to_end().unwrap();
        assert_eq!(board.marks().len(), 3);
    }
}
