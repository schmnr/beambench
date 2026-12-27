//! A board-neutral command list for galvo marking.
//!
//! The compiler produces this list and each board backend translates it to
//! its own wire format. Coordinates are 16-bit mirror positions, which is
//! what a galvo head is driven with whatever board sits in front of it.

use beambench_core::galvo::GalvoTiming;
use std::fmt::Write as _;

/// Mirror position at the middle of the field, where the mirrors rest.
pub const FIELD_CENTRE: u16 = 0x8000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldPoint {
    pub x: u16,
    pub y: u16,
}

impl FieldPoint {
    pub const CENTRE: Self = Self {
        x: FIELD_CENTRE,
        y: FIELD_CENTRE,
    };

    pub const fn new(x: u16, y: u16) -> Self {
        Self { x, y }
    }
}

/// Everything a board needs to know before the marks that follow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GalvoListParams {
    /// Index into the machine profile's source list.
    pub source_index: usize,
    pub power_percent: f64,
    pub mark_speed_mm_s: f64,
    pub frequency_khz: f64,
    pub pulse_width_ns: Option<u32>,
    pub timing: GalvoTiming,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GalvoCommand {
    /// Select the source and laser parameters for the marks that follow.
    /// Boxed so the far more common jumps and marks stay small.
    SetParameters(Box<GalvoListParams>),
    /// Move the mirrors with the laser off.
    Jump(FieldPoint),
    /// Move the mirrors with the laser on.
    Mark(FieldPoint),
    /// The same, to a point that only bends a line: the board should pass
    /// through it without the pause it makes at a corner.
    SmoothMark(FieldPoint),
    /// Stationary exposure at the last jump target, in 10 µs LMC ticks.
    MarkPoint { ticks: u32 },
    /// Wait with the laser off.
    Delay { micros: u32 },
    /// Switch the visible framing pointer.
    Pointer { on: bool },
    /// End of the list. The laser is off and every source is closed after it.
    End,
}

impl GalvoCommand {
    pub fn set_parameters(params: GalvoListParams) -> Self {
        Self::SetParameters(Box::new(params))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GalvoCommandList {
    pub commands: Vec<GalvoCommand>,
}

impl GalvoCommandList {
    pub fn mark_count(&self) -> usize {
        self.commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    GalvoCommand::Mark(_)
                        | GalvoCommand::SmoothMark(_)
                        | GalvoCommand::MarkPoint { .. }
                )
            })
            .count()
    }

    pub fn jump_count(&self) -> usize {
        self.commands
            .iter()
            .filter(|command| matches!(command, GalvoCommand::Jump(_)))
            .count()
    }

    /// True when the list can never switch a laser source on: it holds no
    /// mark and selects no parameters. Framing lists must satisfy this.
    pub fn is_zero_output(&self) -> bool {
        !self.commands.iter().any(|command| {
            matches!(
                command,
                GalvoCommand::Mark(_)
                    | GalvoCommand::SmoothMark(_)
                    | GalvoCommand::MarkPoint { .. }
                    | GalvoCommand::SetParameters(_)
            )
        })
    }

    /// One line per command, stable across runs. Used to pin expected output
    /// in tests and to describe a list in diagnostics.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for command in &self.commands {
            match command {
                GalvoCommand::SetParameters(params) => {
                    let timing = &params.timing;
                    let _ = write!(
                        text,
                        "PARAMS source={} power={}% speed={}mm/s freq={}kHz pulse=",
                        params.source_index,
                        params.power_percent,
                        params.mark_speed_mm_s,
                        params.frequency_khz,
                    );
                    match params.pulse_width_ns {
                        Some(width) => {
                            let _ = write!(text, "{width}ns");
                        }
                        None => text.push_str("fixed"),
                    }
                    let _ = write!(
                        text,
                        " jump={}mm/s jump_delay={}us,{}us>{}mm on={}us off={}us end={}us poly={}us",
                        timing.jump_speed_mm_min / 60.0,
                        timing.jump_delay_short_us,
                        timing.jump_delay_long_us,
                        timing.jump_delay_long_distance_mm,
                        timing.laser_on_delay_us,
                        timing.laser_off_delay_us,
                        timing.mark_end_delay_us,
                        timing.polygon_delay_us,
                    );
                    // Left out at zero, so earlier text stays as it was.
                    if timing.stroke_end_delay_us > 0 {
                        let _ = write!(text, " stroke_end={}us", timing.stroke_end_delay_us);
                    }
                    text.push('\n');
                }
                GalvoCommand::Jump(point) => {
                    let _ = writeln!(text, "JUMP {:04X} {:04X}", point.x, point.y);
                }
                GalvoCommand::Mark(point) => {
                    let _ = writeln!(text, "MARK {:04X} {:04X}", point.x, point.y);
                }
                GalvoCommand::SmoothMark(point) => {
                    let _ = writeln!(text, "MARK {:04X} {:04X} smooth", point.x, point.y);
                }
                GalvoCommand::MarkPoint { ticks } => {
                    let _ = writeln!(text, "POINT {ticks} ticks");
                }
                GalvoCommand::Delay { micros } => {
                    let _ = writeln!(text, "DELAY {micros}us");
                }
                GalvoCommand::Pointer { on } => {
                    let _ = writeln!(text, "POINTER {}", if *on { "on" } else { "off" });
                }
                GalvoCommand::End => text.push_str("END\n"),
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A many-pass depth job holds millions of commands, so each one has to
    /// stay small.
    #[test]
    fn galvo_commands_stay_small() {
        assert!(std::mem::size_of::<GalvoCommand>() <= 16);
    }

    #[test]
    fn text_form_is_one_stable_line_per_command() {
        let list = GalvoCommandList {
            commands: vec![
                GalvoCommand::set_parameters(GalvoListParams {
                    source_index: 1,
                    power_percent: 12.5,
                    mark_speed_mm_s: 1000.0,
                    frequency_khz: 30.0,
                    pulse_width_ns: Some(200),
                    timing: GalvoTiming::default(),
                }),
                GalvoCommand::Jump(FieldPoint::new(0x0001, 0xFFFF)),
                GalvoCommand::Mark(FieldPoint::CENTRE),
                GalvoCommand::Delay { micros: 250 },
                GalvoCommand::Pointer { on: true },
                GalvoCommand::Pointer { on: false },
                GalvoCommand::End,
            ],
        };
        assert_eq!(
            list.to_text(),
            "PARAMS source=1 power=12.5% speed=1000mm/s freq=30kHz pulse=200ns \
             jump=2000mm/s jump_delay=8us,200us>10mm on=100us off=100us end=300us poly=100us\n\
             JUMP 0001 FFFF\n\
             MARK 8000 8000\n\
             DELAY 250us\n\
             POINTER on\n\
             POINTER off\n\
             END\n"
        );
        assert_eq!(list.mark_count(), 1);
        assert_eq!(list.jump_count(), 1);
        assert!(!list.is_zero_output());
    }

    #[test]
    fn a_list_of_jumps_and_pointer_switches_is_zero_output() {
        let list = GalvoCommandList {
            commands: vec![
                GalvoCommand::Pointer { on: true },
                GalvoCommand::Jump(FieldPoint::CENTRE),
                GalvoCommand::Delay { micros: 10 },
                GalvoCommand::Pointer { on: false },
                GalvoCommand::End,
            ],
        };
        assert!(list.is_zero_output());
    }
}
