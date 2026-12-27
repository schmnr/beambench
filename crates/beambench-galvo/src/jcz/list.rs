//! Translate the board-neutral command list into JCZ LMC list packets.
//!
//! The command order follows what the MIT-licensed reference sends to real
//! boards, so that a list built here is byte for byte what the reference
//! would build for the same job. Two deliberate differences are noted where
//! they occur.

use crate::compiler::{GalvoCompileConfig, GalvoCompileError, visit_runs};
use beambench_core::galvo::{GalvoProfileSettings, GalvoSourceKind, GalvoTiming};
use beambench_planner::GalvoProgram;
use std::sync::Arc;
use thiserror::Error;

use crate::command::{FieldPoint, GalvoCommand, GalvoCommandList, GalvoListParams};

use super::protocol::{
    COMMAND_SIZE, COMMANDS_PER_PACKET, DEFAULT_POINTER_PORT_BIT, JczUnits, ListCommand,
    PORT_BIT_MARKING, encode_list, fiber_current, fiber_qswitch_period, polygon_delay,
    pwm_first_pulse_killer, pwm_frequency, pwm_power_ratio, signed_delay, travel_distance,
    uv_first_pulse_killer, uv_frequency, uv_power_ratio,
};

/// Pulse widths in nanoseconds the reference offers as presets for MOPA fiber sources.
pub const MOPA_PULSE_WIDTHS_NS: [u32; 16] = beambench_core::galvo::JCZ_MOPA_PRESET_WIDTHS_NS;

/// Longest wait one delay command is asked to carry, in the board's
/// ten-microsecond units. Longer waits are split.
const MAX_DELAY_UNITS: u32 = 60_000;

/// How the board commands laser power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JczSourceMode {
    /// Fiber source: master oscillator gate, current and Q-switch period.
    Fiber,
    /// CO2 source driven by a pulse-width signal.
    Co2,
    /// UV source driven by pulse period, first-pulse-killer timing and Q-pulse ratio.
    Uv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JczJobKind {
    /// The list fires the source.
    Mark,
    /// The list only moves the mirrors with the pointer on.
    Frame,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JczListConfig {
    /// Inactive level of an active-low completion line, never the marking gate.
    pub inactive_port: u16,
    pub units: JczUnits,
    pub source: JczSourceMode,
    /// Output port bit of the framing pointer.
    pub pointer_port_bit: u8,
    /// Wait after the fiber master oscillator opens, before the first mark.
    pub open_mo_delay_us: u32,
    /// Jump speed and delays for framing lists, which carry no parameters.
    pub frame_timing: GalvoTiming,
    /// Where the mirrors are before the list runs.
    pub start: FieldPoint,
}

impl JczListConfig {
    /// Build the configuration from a machine profile. A JCZ LMC board drives
    /// one source, so the profile must describe exactly one.
    pub fn from_profile(
        settings: &GalvoProfileSettings,
        start: FieldPoint,
    ) -> Result<Self, JczListError> {
        settings
            .validate()
            .map_err(|error| JczListError::InvalidProfile(error.to_string()))?;
        let [source] = settings.sources.as_slice() else {
            return Err(JczListError::SourceCount {
                count: settings.sources.len(),
            });
        };
        let mode = match source.kind {
            GalvoSourceKind::Fiber => JczSourceMode::Fiber,
            GalvoSourceKind::Co2 => JczSourceMode::Co2,
            GalvoSourceKind::Uv => JczSourceMode::Uv,
            kind @ GalvoSourceKind::Diode => {
                return Err(JczListError::UnsupportedSourceKind { kind });
            }
        };
        // The board has one scale for both axes. A lens field is square; if
        // a profile is not, the longer side keeps every point inside range.
        let field_mm = settings.field_width_mm.max(settings.field_height_mm);
        let mut inactive_port = 0;
        if let Some(bit) = settings.io.done_output_bit {
            if bit >= 16
                || bit == PORT_BIT_MARKING
                || bit
                    == settings
                        .pointer_port_bit
                        .unwrap_or(DEFAULT_POINTER_PORT_BIT)
            {
                return Err(JczListError::InvalidProfile(
                    "Choose a JCZ completion output distinct from the marking gate and pointer."
                        .into(),
                ));
            }
            if !settings.io.done_active_high {
                inactive_port = 1 << bit;
            }
        }
        Ok(Self {
            inactive_port,
            units: JczUnits {
                units_per_mm: 65_534.0 / field_mm,
            },
            source: mode,
            pointer_port_bit: settings
                .pointer_port_bit
                .unwrap_or(DEFAULT_POINTER_PORT_BIT),
            open_mo_delay_us: settings.open_mo_delay_us.unwrap_or(8_000),
            frame_timing: settings.timing,
            start,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum JczListError {
    #[error("the machine profile is not valid: {0}")]
    InvalidProfile(String),
    #[error("a JCZ board drives one laser source, but the profile lists {count}")]
    SourceCount { count: usize },
    #[error("this backend does not drive a {kind:?} source on a JCZ board yet")]
    UnsupportedSourceKind { kind: GalvoSourceKind },
    #[error("the job selects laser source {index}, but a JCZ board has only source 0")]
    UnknownSource { index: usize },
    #[error("a {requested_ns} ns pulse width is not one a JCZ board accepts")]
    PulseWidthNotAllowed { requested_ns: u32 },
    #[error("pulse width applies to fiber sources only")]
    PulseWidthOnNonFiberSource,
    #[error("the job has a laser parameter that is not valid: {field}")]
    InvalidParameter { field: &'static str },
    #[error("a mark was commanded before any laser parameters")]
    MarkWithoutParameters,
    #[error("a framing list cannot contain marks or laser parameters")]
    OutputInFrameList,
    #[error("a marking list cannot switch the framing pointer")]
    PointerInMarkList,
    #[error("the list has no end command")]
    MissingEnd,
    #[error("the pointer port bit must be 1 to 15")]
    InvalidPointerBit,
}

/// A job ready to send: full 3072-byte packets and what kind of job it is.
#[derive(Debug, Clone, PartialEq)]
pub struct JczJob {
    pub kind: JczJobKind,
    pub source: JczSourceMode,
    /// Small lists and pointer frames are kept inline.
    pub packets: Vec<Vec<u8>>,
    pub(super) stream: Option<Arc<MarkStream>>,
    /// Number of list commands before padding.
    pub command_count: usize,
    pub final_position: FieldPoint,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct MarkStream {
    program: GalvoProgram,
    settings: GalvoProfileSettings,
    config: JczListConfig,
}

impl JczJob {
    pub fn packet_count(&self) -> usize {
        if self.stream.is_some() {
            self.command_count.div_ceil(COMMANDS_PER_PACKET)
        } else {
            self.packets.len()
        }
    }
}

const INLINE_PACKETS: usize = 16;
/// Validate the entire program before a session can start. A large job keeps
/// only immutable inputs, so each run gets a fresh encoder and board state.
pub fn prepare_mark_job(
    program: GalvoProgram,
    settings: &GalvoProfileSettings,
    config: JczListConfig,
) -> Result<(JczJob, Vec<usize>), String> {
    if config.pointer_port_bit == PORT_BIT_MARKING || config.pointer_port_bit > 15 {
        return Err(JczListError::InvalidPointerBit.to_string());
    }
    let stream = MarkStream {
        program,
        settings: settings.clone(),
        config,
    };
    let mut packets = Vec::new();
    let summarize = stream.program.strokes.iter().any(|s| s.motion.is_some());
    let (command_count, final_position, marks) = stream.encode(summarize, &mut |packet| {
        if !summarize && packets.len() < INLINE_PACKETS {
            packets.push(packet);
        }
        true
    })?;
    let source = stream.config.source;
    let stream = if summarize || command_count > INLINE_PACKETS * COMMANDS_PER_PACKET {
        packets.clear();
        Some(Arc::new(stream))
    } else {
        None
    };
    Ok((
        JczJob {
            kind: JczJobKind::Mark,
            source,
            packets,
            stream,
            command_count,
            final_position,
        },
        marks,
    ))
}

impl MarkStream {
    pub(super) fn encode(
        &self,
        summarize: bool,
        send: &mut dyn FnMut(Vec<u8>) -> bool,
    ) -> Result<(usize, FieldPoint, Vec<usize>), String> {
        let mut builder = Builder::new(&self.config);
        builder.send = Some(send);
        builder.push(ListCommand::ReadyMark, &[]);
        let mut marks = Vec::new();
        // The first jump speed precedes any leading waits. Delay those
        // waits until the first non-degenerate stroke selects parameters.
        let mut leading = Some(Vec::new());
        let output = |e: JczListError| GalvoCompileError::Output(e.to_string());
        visit_runs(
            &self.program,
            &self.settings,
            &GalvoCompileConfig {
                max_commands: usize::MAX,
            },
            summarize,
            |command, passes, run| {
                if let Some(waits) = &mut leading {
                    match &command {
                        GalvoCommand::Delay { .. } => {
                            waits.push((command, passes));
                            return Ok(());
                        }
                        GalvoCommand::SetParameters(params) => {
                            builder.open_mark(Some(**params)).map_err(output)?
                        }
                        _ => return Err(output(JczListError::MarkWithoutParameters)),
                    }
                    for (wait, n) in leading.take().unwrap() {
                        builder.mark_command(&wait, n, &mut marks).map_err(output)?;
                    }
                }
                builder
                    .mark_command(&command, passes, &mut marks)
                    .map_err(output)?;
                if let Some(run) = run {
                    // Only during validation. The first mark above accounts
                    // for the delay inherited from the preceding stroke.
                    let polygon = polygon_delay(
                        builder
                            .timing
                            .ok_or_else(|| output(JczListError::MarkWithoutParameters))?
                            .polygon_delay_us,
                    );
                    builder.count += run.count - 1;
                    if polygon != 0 {
                        builder.count += run.changes;
                    }
                    builder.position = run.last.0;
                    builder.polygon_delay = Some(if run.last.1 { 0 } else { polygon });
                }
                if builder.closed {
                    return Err(GalvoCompileError::Output("Packet receiver closed.".into()));
                }
                Ok(())
            },
        )
        .map_err(|e| e.to_string())?;
        if !builder.words.is_empty() {
            builder.flush();
        }
        if builder.closed {
            return Err("Packet receiver closed.".into());
        }
        Ok((
            builder.count,
            builder.position,
            marks.into_iter().map(|i| i / COMMANDS_PER_PACKET).collect(),
        ))
    }
}

pub fn build_jcz_job(
    list: &GalvoCommandList,
    config: &JczListConfig,
) -> Result<JczJob, JczListError> {
    build_jcz_job_with_marks(list, config, &[]).map(|(job, _)| job)
}

/// Build a job and say which packet each marked command lands in. `marks`
/// are indices into `list.commands`, in rising order.
pub fn build_jcz_job_with_marks(
    list: &GalvoCommandList,
    config: &JczListConfig,
    marks: &[usize],
) -> Result<(JczJob, Vec<usize>), JczListError> {
    if config.pointer_port_bit == PORT_BIT_MARKING || config.pointer_port_bit > 15 {
        return Err(JczListError::InvalidPointerBit);
    }
    if list.commands.last() != Some(&GalvoCommand::End) {
        return Err(JczListError::MissingEnd);
    }
    let kind = if list.is_zero_output() {
        JczJobKind::Frame
    } else {
        JczJobKind::Mark
    };
    let mut builder = Builder::new(config);
    builder.push(ListCommand::ReadyMark, &[]);
    let mark_packets = match kind {
        JczJobKind::Mark => builder
            .mark_list(list, marks)?
            .into_iter()
            .map(|word| word / COMMANDS_PER_PACKET)
            .collect(),
        JczJobKind::Frame => {
            builder.frame_list(list)?;
            Vec::new()
        }
    };

    let command_count = builder.words.len();
    let mut packets = Vec::with_capacity(command_count.div_ceil(COMMANDS_PER_PACKET));
    for chunk in builder.words.chunks(COMMANDS_PER_PACKET) {
        let mut packet = Vec::with_capacity(COMMAND_SIZE * COMMANDS_PER_PACKET);
        for words in chunk {
            packet.extend_from_slice(words);
        }
        // Physical JCZ boards stop executing as soon as they hit EndOfList
        // (0x8002). Every full 256-command packet carries real commands with
        // zero EndOfList padding; only the final packet is padded after the
        // list's explicit EndOfList.
        while packet.len() < COMMAND_SIZE * COMMANDS_PER_PACKET {
            packet.extend_from_slice(&encode_list(ListCommand::EndOfList, &[]));
        }
        packets.push(packet);
    }
    Ok((
        JczJob {
            kind,
            source: config.source,
            packets,
            stream: None,
            command_count,
            final_position: builder.position,
        },
        mark_packets,
    ))
}

struct Builder<'a> {
    config: &'a JczListConfig,
    words: Vec<[u8; COMMAND_SIZE]>,
    count: usize,
    send: Option<&'a mut dyn FnMut(Vec<u8>) -> bool>,
    closed: bool,
    stroke_marked: bool,
    position: FieldPoint,
    port_bits: u16,
    timing: Option<GalvoTiming>,
    // What the board was last told, so a value is only sent when it changes.
    jump_speed: Option<u16>,
    mark_speed: Option<u16>,
    frequency_word: Option<u16>,
    power_word: Option<u16>,
    first_pulse_killer: Option<u16>,
    pulse_width: Option<u32>,
    laser_on_delay: Option<i32>,
    laser_off_delay: Option<u32>,
    polygon_delay: Option<u16>,
    jump_delay: Option<u32>,
}

impl<'a> Builder<'a> {
    fn new(config: &'a JczListConfig) -> Self {
        Self {
            config,
            words: Vec::new(),
            count: 0,
            send: None,
            closed: false,
            stroke_marked: false,
            position: config.start,
            port_bits: config.inactive_port & !(1 << PORT_BIT_MARKING),
            timing: None,
            jump_speed: None,
            mark_speed: None,
            frequency_word: None,
            power_word: None,
            first_pulse_killer: None,
            pulse_width: None,
            laser_on_delay: None,
            laser_off_delay: None,
            polygon_delay: None,
            jump_delay: None,
        }
    }

    fn push(&mut self, command: ListCommand, arguments: &[u16]) {
        self.words.push(encode_list(command, arguments));
        self.count += 1;
        if self.send.is_some() && self.words.len() == COMMANDS_PER_PACKET {
            self.flush();
        }
    }

    fn flush(&mut self) {
        self.words.resize(
            COMMANDS_PER_PACKET,
            encode_list(ListCommand::EndOfList, &[]),
        );
        if let Some(send) = &mut self.send {
            self.closed |= !send(self.words.as_flattened().to_vec());
        }
        self.words.clear();
    }

    /// Returns, for each of `marks`, how many list commands come before it.
    fn mark_list(
        &mut self,
        list: &GalvoCommandList,
        marks: &[usize],
    ) -> Result<Vec<usize>, JczListError> {
        let mut mark_words = Vec::with_capacity(marks.len());
        let first = list.commands.iter().find_map(|command| match command {
            GalvoCommand::SetParameters(params) => Some(**params),
            _ => None,
        });
        self.open_mark(first)?;
        for (index, command) in list.commands.iter().enumerate() {
            self.mark_command(
                command,
                marks.partition_point(|&m| m <= index),
                &mut mark_words,
            )?;
            if matches!(command, GalvoCommand::End) {
                mark_words.resize(marks.len(), self.count - 1);
                return Ok(mark_words);
            }
        }
        Err(JczListError::MissingEnd)
    }
    fn open_mark(&mut self, first: Option<GalvoListParams>) -> Result<(), JczListError> {
        if self.config.source == JczSourceMode::Fiber {
            self.delay(self.config.open_mo_delay_us);
        }
        self.port_bits |= 1 << PORT_BIT_MARKING;
        self.push(ListCommand::WritePort, &[self.port_bits]);
        // The jump speed of the first parameter set opens the list, as the
        // reference's default rapid speed does.
        if let Some(first) = first {
            self.set_jump_speed(&first.timing)?;
        }

        Ok(())
    }
    fn mark_command(
        &mut self,
        command: &GalvoCommand,
        passes: usize,
        mark_words: &mut Vec<usize>,
    ) -> Result<(), JczListError> {
        // A stroke ends at the first command after its marks. Its end
        // delay goes out here, with the stroke's own timing and ahead of
        // the next pass, so a pass still starts where its index says.
        if self.stroke_marked
            && !matches!(command, GalvoCommand::Mark(_) | GalvoCommand::SmoothMark(_))
        {
            self.stroke_marked = false;
            if let Some(timing) = self.timing {
                self.delay(timing.stroke_end_delay_us);
            }
        }
        mark_words.resize(passes, self.count);
        match command {
            GalvoCommand::SetParameters(params) => self.set_parameters(params)?,
            GalvoCommand::Jump(to) => {
                let timing = self.timing.ok_or(JczListError::MarkWithoutParameters)?;
                self.jump(*to, &timing);
            }
            GalvoCommand::Mark(to) => {
                let timing = self.timing.ok_or(JczListError::MarkWithoutParameters)?;
                self.stroke_marked |= self.mark(*to, polygon_delay(timing.polygon_delay_us));
            }
            // No pause at a point that only bends a line.
            GalvoCommand::SmoothMark(to) => {
                if self.timing.is_none() {
                    return Err(JczListError::MarkWithoutParameters);
                }
                self.stroke_marked |= self.mark(*to, 0);
            }
            GalvoCommand::MarkPoint { ticks } => {
                if self.timing.is_none() {
                    return Err(JczListError::MarkWithoutParameters);
                }
                if !(10..=500_000).contains(ticks) {
                    return Err(JczListError::InvalidParameter { field: "dot time" });
                }
                // Native timed exposure. Long requests use consecutive
                // words, never a host timer or an open-ended laser switch.
                let mut left = *ticks;
                while left != 0 {
                    let part = left.min(MAX_DELAY_UNITS);
                    self.push(ListCommand::LaserOnPoint, &[part as u16]);
                    left -= part;
                }
                self.stroke_marked = true;
            }
            GalvoCommand::Delay { micros } => self.delay(*micros),
            GalvoCommand::Pointer { .. } => return Err(JczListError::PointerInMarkList),
            GalvoCommand::End => {
                // One wait at the very end lets the last mark finish
                // before the list closes.
                if let Some(timing) = self.timing {
                    self.delay(timing.mark_end_delay_us);
                }
                self.push(ListCommand::EndOfList, &[]);
            }
        }
        Ok(())
    }

    fn frame_list(&mut self, list: &GalvoCommandList) -> Result<(), JczListError> {
        let timing = self.config.frame_timing;
        for command in &list.commands {
            match command {
                GalvoCommand::Pointer { on } => {
                    let bit = 1 << self.config.pointer_port_bit;
                    if *on {
                        self.port_bits |= bit;
                    } else {
                        self.port_bits &= !bit;
                    }
                    self.push(ListCommand::WritePort, &[self.port_bits]);
                }
                GalvoCommand::Jump(to) => {
                    self.set_jump_speed(&timing)?;
                    self.jump(*to, &timing);
                }
                GalvoCommand::Delay { micros } => self.delay(*micros),
                GalvoCommand::SetParameters(_)
                | GalvoCommand::Mark(_)
                | GalvoCommand::SmoothMark(_)
                | GalvoCommand::MarkPoint { .. } => {
                    return Err(JczListError::OutputInFrameList);
                }
                GalvoCommand::End => {
                    self.push(ListCommand::EndOfList, &[]);
                    return Ok(());
                }
            }
        }
        Err(JczListError::MissingEnd)
    }

    fn set_parameters(&mut self, params: &GalvoListParams) -> Result<(), JczListError> {
        if params.source_index != 0 {
            return Err(JczListError::UnknownSource {
                index: params.source_index,
            });
        }
        let positive = |value: f64| value.is_finite() && value > 0.0;
        if !positive(params.frequency_khz) {
            return Err(JczListError::InvalidParameter { field: "frequency" });
        }
        if !positive(params.mark_speed_mm_s) {
            return Err(JczListError::InvalidParameter {
                field: "mark speed",
            });
        }
        if !(params.power_percent.is_finite()
            && params.power_percent >= 0.0
            && params.power_percent <= 100.0)
        {
            return Err(JczListError::InvalidParameter { field: "power" });
        }

        match (self.config.source, params.pulse_width_ns) {
            (JczSourceMode::Fiber, Some(width)) => {
                if !beambench_core::galvo::jcz_mopa_width_fits(width, params.frequency_khz) {
                    return Err(JczListError::PulseWidthNotAllowed {
                        requested_ns: width,
                    });
                }
                if self.pulse_width != Some(width) {
                    self.pulse_width = Some(width);
                    self.push(ListCommand::FiberPulseWidth, &[width as u16]);
                }
            }
            (JczSourceMode::Co2 | JczSourceMode::Uv, Some(_)) => {
                return Err(JczListError::PulseWidthOnNonFiberSource);
            }
            (_, None) => {}
        }
        self.set_jump_speed(&params.timing)?;

        match self.config.source {
            JczSourceMode::Fiber => {
                let period = fiber_qswitch_period(params.frequency_khz);
                if self.frequency_word != Some(period) {
                    self.frequency_word = Some(period);
                    self.push(ListCommand::QSwitchPeriod, &[period]);
                }
                let current = fiber_current(params.power_percent);
                if self.power_word != Some(current) {
                    self.power_word = Some(current);
                    self.push(ListCommand::MarkCurrent, &[current]);
                }
            }
            JczSourceMode::Co2 => {
                let frequency = pwm_frequency(params.frequency_khz);
                if self.frequency_word != Some(frequency) {
                    self.frequency_word = Some(frequency);
                    self.push(ListCommand::MarkFrequency, &[frequency]);
                }
                // Difference from the reference: it derives these two words
                // from the frequency once and keeps them when the frequency
                // later changes, which leaves the duty cycle stale. Here they
                // follow every change of frequency or power.
                let killer = pwm_first_pulse_killer(params.frequency_khz);
                if self.first_pulse_killer != Some(killer) {
                    self.first_pulse_killer = Some(killer);
                    self.push(ListCommand::SetCo2Fpk, &[killer, killer]);
                }
                let ratio = pwm_power_ratio(params.power_percent, params.frequency_khz);
                if self.power_word != Some(ratio) {
                    self.power_word = Some(ratio);
                    self.push(ListCommand::MarkPowerRatio, &[ratio]);
                }
            }
            JczSourceMode::Uv => {
                let frequency = uv_frequency(params.frequency_khz);
                if self.frequency_word != Some(frequency) {
                    self.frequency_word = Some(frequency);
                    self.push(ListCommand::MarkFrequency, &[frequency]);
                }
                let killer = uv_first_pulse_killer(frequency);
                if self.first_pulse_killer != Some(killer) {
                    self.first_pulse_killer = Some(killer);
                    self.push(ListCommand::SetCo2Fpk, &[killer, killer]);
                }
                let ratio = uv_power_ratio(params.power_percent, params.frequency_khz);
                if self.power_word != Some(ratio) {
                    self.power_word = Some(ratio);
                    self.push(ListCommand::MarkPowerRatio, &[ratio]);
                }
            }
        }

        let mark_speed = self.config.units.speed(params.mark_speed_mm_s);
        if self.mark_speed != Some(mark_speed) {
            self.mark_speed = Some(mark_speed);
            self.push(ListCommand::MarkSpeed, &[mark_speed]);
        }
        let timing = &params.timing;
        if self.laser_on_delay != Some(timing.laser_on_delay_us) {
            self.laser_on_delay = Some(timing.laser_on_delay_us);
            self.push(
                ListCommand::LaserOnDelay,
                &signed_delay(timing.laser_on_delay_us),
            );
        }
        if self.laser_off_delay != Some(timing.laser_off_delay_us) {
            self.laser_off_delay = Some(timing.laser_off_delay_us);
            let micros = timing.laser_off_delay_us.min(u32::from(u16::MAX)) as u16;
            self.push(ListCommand::LaserOffDelay, &[micros, 0]);
        }
        let polygon = polygon_delay(timing.polygon_delay_us);
        if self.polygon_delay != Some(polygon) {
            self.polygon_delay = Some(polygon);
            self.push(ListCommand::PolygonDelay, &[polygon]);
        }
        self.timing = Some(*timing);
        Ok(())
    }

    fn set_jump_speed(&mut self, timing: &GalvoTiming) -> Result<(), JczListError> {
        let mm_per_s = timing.jump_speed_mm_min / 60.0;
        if !(mm_per_s.is_finite() && mm_per_s > 0.0) {
            return Err(JczListError::InvalidParameter {
                field: "jump speed",
            });
        }
        let speed = self.config.units.speed(mm_per_s);
        if self.jump_speed != Some(speed) {
            self.jump_speed = Some(speed);
            self.push(ListCommand::JumpSpeed, &[speed]);
        }
        Ok(())
    }

    fn jump(&mut self, to: FieldPoint, timing: &GalvoTiming) {
        if to == self.position {
            return;
        }
        let from = (self.position.x, self.position.y);
        let distance = travel_distance(from, (to.x, to.y));
        // Difference from the reference: its marking path leaves the jump
        // delay at whatever the board last held. Here the delay is always
        // stated, using the reference's own short and long jump rule.
        let exact = (f64::from(to.x) - f64::from(from.0))
            .hypot(f64::from(to.y) - f64::from(from.1))
            .trunc();
        let long_units = self
            .config
            .units
            .distance_units(timing.jump_delay_long_distance_mm);
        let delay = if exact > long_units {
            timing.jump_delay_long_us
        } else {
            timing.jump_delay_short_us
        };
        // A delay of zero is stated like any other value. Left unsaid, the
        // board would keep the delay of the layer before.
        if self.jump_delay != Some(delay) {
            self.jump_delay = Some(delay);
            let micros = delay.min(u32::from(u16::MAX)) as u16;
            self.push(ListCommand::JumpDelay, &[micros, 0]);
        }
        self.push(ListCommand::JumpTo, &[to.x, to.y, 0, distance]);
        self.position = to;
    }

    /// Mark to `to`, then pause for `polygon` (in the board's units) before
    /// the mark that follows. The board holds the pause until told another,
    /// so it is only stated when it changes.
    /// Returns whether a mark was sent. A mark to where the mirrors already
    /// are sends nothing.
    fn mark(&mut self, to: FieldPoint, polygon: u16) -> bool {
        if to == self.position {
            return false;
        }
        if self.polygon_delay != Some(polygon) {
            self.polygon_delay = Some(polygon);
            self.push(ListCommand::PolygonDelay, &[polygon]);
        }
        let distance = travel_distance((self.position.x, self.position.y), (to.x, to.y));
        self.push(ListCommand::MarkTo, &[to.x, to.y, 0, distance]);
        self.position = to;
        true
    }

    fn delay(&mut self, micros: u32) {
        let mut units = micros / 10;
        while units > 0 {
            let part = units.min(MAX_DELAY_UNITS);
            self.push(ListCommand::DelayTime, &[part as u16]);
            units -= part;
        }
    }
}

/// Decode a packet back into opcodes and arguments. Used by the virtual
/// board and by tests.
pub fn decode_packet(packet: &[u8]) -> Vec<(u16, [u16; 5])> {
    packet
        .as_chunks::<COMMAND_SIZE>()
        .0
        .iter()
        .map(super::protocol::decode_words)
        .collect()
}

/// How long the delay commands of one packet hold the board.
pub fn packet_delay(packet: &[u8]) -> std::time::Duration {
    let units: u64 = decode_packet(packet)
        .iter()
        .filter(|(opcode, _)| {
            *opcode == ListCommand::DelayTime as u16 || *opcode == ListCommand::LaserOnPoint as u16
        })
        .map(|(_, arguments)| u64::from(arguments[0]))
        .sum();
    std::time::Duration::from_micros(units * 10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::galvo::GalvoSource;

    fn config(source: JczSourceMode) -> JczListConfig {
        JczListConfig {
            inactive_port: 0,
            units: JczUnits {
                units_per_mm: 65_534.0 / 100.0,
            },
            source,
            pointer_port_bit: 8,
            open_mo_delay_us: 8_000,
            frame_timing: GalvoTiming::default(),
            start: FieldPoint::CENTRE,
        }
    }

    fn params() -> GalvoListParams {
        GalvoListParams {
            source_index: 0,
            power_percent: 40.0,
            mark_speed_mm_s: 1000.0,
            frequency_khz: 30.0,
            pulse_width_ns: None,
            timing: GalvoTiming::default(),
        }
    }

    fn point(x: u16, y: u16) -> FieldPoint {
        FieldPoint::new(x, y)
    }

    fn marking(commands: Vec<GalvoCommand>) -> GalvoCommandList {
        GalvoCommandList { commands }
    }

    #[test]
    fn finite_point_exposure_has_its_own_opcode_and_counts_toward_packet_time() {
        let list = |ticks| {
            marking(vec![
                GalvoCommand::set_parameters(params()),
                GalvoCommand::Jump(point(10_000, 20_000)),
                GalvoCommand::MarkPoint { ticks },
                GalvoCommand::End,
            ])
        };
        let config = config(JczSourceMode::Fiber);
        assert!(!list(2000).is_zero_output());
        assert_eq!(list(2000).mark_count(), 1);
        for ticks in [10, 2000, 60_001, 500_000] {
            let job = build_jcz_job(&list(ticks), &config).unwrap();
            let words = decode_packet(&job.packets[0]);
            let mut fired = 0u32;
            for (code, args) in words {
                assert_ne!(code, ListCommand::MarkTo.opcode());
                if code == 0x8003 {
                    assert!((1..=60_000).contains(&args[0]));
                    assert_eq!(&args[1..], &[0; 4]);
                    fired += u32::from(args[0]);
                }
            }
            assert_eq!(fired, ticks);
            assert!(packet_delay(&job.packets[0]).as_micros() >= u128::from(ticks) * 10);
        }
        for ticks in [0, 9, 500_001, u32::MAX] {
            assert!(build_jcz_job(&list(ticks), &config).is_err());
        }
        assert!(
            build_jcz_job(
                &marking(vec![
                    GalvoCommand::MarkPoint { ticks: 2000 },
                    GalvoCommand::End
                ]),
                &config
            )
            .is_err()
        );
    }

    fn line() -> GalvoCommandList {
        marking(vec![
            GalvoCommand::set_parameters(params()),
            GalvoCommand::Jump(point(0x4000, 0x4000)),
            GalvoCommand::Mark(point(0xC000, 0x4000)),
            GalvoCommand::End,
        ])
    }

    fn opcodes(job: &JczJob) -> Vec<u16> {
        job.packets
            .iter()
            .flat_map(|packet| decode_packet(packet))
            .take(job.command_count)
            .map(|(opcode, _)| opcode)
            .collect()
    }

    #[test]
    fn packets_are_full_size_and_padded_with_end_of_list() {
        let job = build_jcz_job(&line(), &config(JczSourceMode::Fiber)).unwrap();
        assert_eq!(job.kind, JczJobKind::Mark);
        assert_eq!(job.packets.len(), 1);
        assert_eq!(job.packets[0].len(), 3072);
        let decoded = decode_packet(&job.packets[0]);
        assert_eq!(decoded.len(), 256);
        assert!(
            decoded[job.command_count..]
                .iter()
                .all(|(opcode, arguments)| *opcode == 0x8002 && *arguments == [0; 5])
        );
        assert_eq!(decoded[job.command_count - 1].0, 0x8002);
        assert_eq!(job.final_position, point(0xC000, 0x4000));
    }

    #[test]
    fn a_long_list_spills_into_more_packets_in_order() {
        let mut commands = vec![GalvoCommand::set_parameters(params())];
        for row in 0..400_u16 {
            commands.push(GalvoCommand::Jump(point(0x4000, 0x4000 + row * 16)));
            commands.push(GalvoCommand::Mark(point(0xC000, 0x4000 + row * 16)));
        }
        commands.push(GalvoCommand::End);
        let job = build_jcz_job(&marking(commands), &config(JczSourceMode::Fiber)).unwrap();
        assert_eq!(job.packets.len(), job.command_count.div_ceil(256));
        assert!(job.packets.len() >= 4);
        assert!(job.packets.iter().all(|packet| packet.len() == 3072));
        let marks = opcodes(&job)
            .iter()
            .filter(|opcode| **opcode == 0x8005)
            .count();
        assert_eq!(marks, 400);
        // Exactly one end of list before the padding.
        assert_eq!(
            opcodes(&job)
                .iter()
                .filter(|opcode| **opcode == 0x8002)
                .count(),
            1
        );
    }

    #[test]
    fn values_are_sent_only_when_they_change() {
        let mut second = params();
        second.power_percent = 80.0;
        let job = build_jcz_job(
            &marking(vec![
                GalvoCommand::set_parameters(params()),
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::Mark(point(0xC000, 0x4000)),
                GalvoCommand::set_parameters(second),
                GalvoCommand::Jump(point(0x4000, 0x5000)),
                GalvoCommand::Mark(point(0xC000, 0x5000)),
                GalvoCommand::End,
            ]),
            &config(JczSourceMode::Fiber),
        )
        .unwrap();
        let count = |opcode: u16| opcodes(&job).iter().filter(|seen| **seen == opcode).count();
        assert_eq!(count(ListCommand::MarkCurrent.opcode()), 2);
        assert_eq!(count(ListCommand::QSwitchPeriod.opcode()), 1);
        assert_eq!(count(ListCommand::MarkSpeed.opcode()), 1);
        assert_eq!(count(ListCommand::JumpSpeed.opcode()), 1);
        assert_eq!(count(ListCommand::LaserOnDelay.opcode()), 1);
        // Both jumps are long, so the jump delay is stated once.
        assert_eq!(count(ListCommand::JumpDelay.opcode()), 1);
    }

    #[test]
    fn frame_lists_carry_no_output_command() {
        let frame = GalvoCommandList {
            commands: vec![
                GalvoCommand::Pointer { on: true },
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::Jump(point(0xC000, 0x4000)),
                GalvoCommand::Pointer { on: false },
                GalvoCommand::End,
            ],
        };
        let job = build_jcz_job(&frame, &config(JczSourceMode::Fiber)).unwrap();
        assert_eq!(job.kind, JczJobKind::Frame);
        let allowed = [
            ListCommand::ReadyMark,
            ListCommand::WritePort,
            ListCommand::JumpSpeed,
            ListCommand::JumpDelay,
            ListCommand::JumpTo,
            ListCommand::EndOfList,
        ]
        .map(ListCommand::opcode);
        assert!(opcodes(&job).iter().all(|opcode| allowed.contains(opcode)));
        // The pointer bit goes on and comes off again; the marking bit is
        // never raised.
        let ports = job
            .packets
            .iter()
            .flat_map(|packet| decode_packet(packet))
            .filter(|(opcode, _)| *opcode == ListCommand::WritePort.opcode())
            .map(|(_, arguments)| arguments[0])
            .collect::<Vec<_>>();
        assert_eq!(ports, vec![0x0100, 0x0000]);
    }

    #[test]
    fn layer_timing_reaches_the_board_words() {
        let mut custom = params();
        custom.timing = GalvoTiming {
            jump_speed_mm_min: 240_000.0,
            jump_delay_short_us: 30,
            jump_delay_long_us: 450,
            jump_delay_long_distance_mm: 10.0,
            laser_on_delay_us: 70,
            laser_off_delay_us: 180,
            mark_end_delay_us: 300,
            stroke_end_delay_us: 0,
            polygon_delay_us: 250,
        };
        let job = build_jcz_job(
            &marking(vec![
                GalvoCommand::set_parameters(custom),
                // Half the field away: a long jump.
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::Mark(point(0x4100, 0x4000)),
                // A short hop to the next stroke.
                GalvoCommand::Jump(point(0x4100, 0x4010)),
                GalvoCommand::Mark(point(0x4000, 0x4010)),
                GalvoCommand::End,
            ]),
            &config(JczSourceMode::Fiber),
        )
        .unwrap();
        let sent = |command: ListCommand| {
            decode_packet(&job.packets[0])
                .into_iter()
                .take(job.command_count)
                .filter(|(opcode, _)| *opcode == command.opcode())
                .map(|(_, arguments)| arguments[0])
                .collect::<Vec<_>>()
        };
        let units = config(JczSourceMode::Fiber).units;
        assert_eq!(sent(ListCommand::JumpSpeed), vec![units.speed(4000.0)]);
        assert_eq!(sent(ListCommand::JumpDelay), vec![450, 30]);
        assert_eq!(sent(ListCommand::LaserOnDelay), vec![70]);
        assert_eq!(sent(ListCommand::LaserOffDelay), vec![180]);
        assert_eq!(sent(ListCommand::PolygonDelay), vec![25]);
    }

    #[test]
    fn a_jump_delay_of_zero_is_stated_and_replaces_the_one_before() {
        let mut none = params();
        none.timing.jump_delay_short_us = 0;
        none.timing.jump_delay_long_us = 0;
        let job = build_jcz_job(
            &marking(vec![
                GalvoCommand::set_parameters(params()),
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::Mark(point(0xC000, 0x4000)),
                GalvoCommand::set_parameters(none),
                GalvoCommand::Jump(point(0x4000, 0x5000)),
                GalvoCommand::Mark(point(0xC000, 0x5000)),
                GalvoCommand::End,
            ]),
            &config(JczSourceMode::Fiber),
        )
        .unwrap();
        let delays = decode_packet(&job.packets[0])
            .into_iter()
            .take(job.command_count)
            .filter(|(opcode, _)| *opcode == ListCommand::JumpDelay.opcode())
            .map(|(_, arguments)| arguments[0])
            .collect::<Vec<_>>();
        assert_eq!(delays, vec![200, 0]);
    }

    #[test]
    fn a_negative_laser_on_delay_sets_the_sign_word() {
        let mut early = params();
        early.timing.laser_on_delay_us = -50;
        let job = build_jcz_job(
            &marking(vec![
                GalvoCommand::set_parameters(early),
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::Mark(point(0xC000, 0x4000)),
                GalvoCommand::End,
            ]),
            &config(JczSourceMode::Fiber),
        )
        .unwrap();
        let delay = decode_packet(&job.packets[0])
            .into_iter()
            .find(|(opcode, _)| *opcode == ListCommand::LaserOnDelay.opcode())
            .unwrap();
        assert_eq!(delay.1, [50, 0x8000, 0, 0, 0]);
    }

    #[test]
    fn long_waits_are_split_and_zero_waits_are_dropped() {
        let job = build_jcz_job(
            &marking(vec![
                GalvoCommand::set_parameters(params()),
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::Delay { micros: 1_000_000 },
                GalvoCommand::Delay { micros: 5 },
                GalvoCommand::Mark(point(0xC000, 0x4000)),
                GalvoCommand::End,
            ]),
            &config(JczSourceMode::Co2),
        )
        .unwrap();
        let waits = decode_packet(&job.packets[0])
            .into_iter()
            .take(job.command_count)
            .filter(|(opcode, _)| *opcode == ListCommand::DelayTime.opcode())
            .map(|(_, arguments)| arguments[0])
            .collect::<Vec<_>>();
        // One second is 100000 units: 60000 and 40000. Then the end delay.
        assert_eq!(waits, vec![60_000, 40_000, 30]);
    }

    /// The delay commands of a job, as (place in the list, units of 10 us).
    fn delays(job: &JczJob) -> Vec<(usize, u16)> {
        decode_packet(&job.packets[0])
            .into_iter()
            .take(job.command_count)
            .enumerate()
            .filter(|(_, (opcode, _))| *opcode == ListCommand::DelayTime.opcode())
            .map(|(place, (_, arguments))| (place, arguments[0]))
            .collect()
    }

    fn two_layers(first_end_us: u32, second_end_us: u32) -> GalvoCommandList {
        let mut first = params();
        first.timing.stroke_end_delay_us = first_end_us;
        let mut second = params();
        second.power_percent = 80.0;
        second.timing.stroke_end_delay_us = second_end_us;
        marking(vec![
            GalvoCommand::set_parameters(first),
            GalvoCommand::Jump(point(0x4000, 0x4000)),
            GalvoCommand::Mark(point(0xC000, 0x4000)),
            GalvoCommand::Mark(point(0xC000, 0x4800)),
            GalvoCommand::Jump(point(0x4000, 0x5000)),
            GalvoCommand::Mark(point(0xC000, 0x5000)),
            GalvoCommand::set_parameters(second),
            GalvoCommand::Jump(point(0x4000, 0x6000)),
            GalvoCommand::Mark(point(0xC000, 0x6000)),
            GalvoCommand::End,
        ])
    }

    #[test]
    fn a_stroke_end_delay_of_zero_leaves_the_list_as_it_was() {
        let co2 = config(JczSourceMode::Co2);
        let job = build_jcz_job(&two_layers(0, 0), &co2).unwrap();
        // Only the wait that closes the list.
        assert_eq!(
            delays(&job).iter().map(|d| d.1).collect::<Vec<_>>(),
            vec![30]
        );
        // Taking the stroke waits out of a list that has them gives the
        // same commands, so the wait adds words and changes none.
        let with = build_jcz_job(&two_layers(500, 500), &co2).unwrap();
        let without_waits = decode_packet(&with.packets[0])
            .into_iter()
            .take(with.command_count)
            .filter(|(opcode, arguments)| {
                *opcode != ListCommand::DelayTime.opcode() || arguments[0] != 50
            })
            .collect::<Vec<_>>();
        let plain = decode_packet(&job.packets[0])
            .into_iter()
            .take(job.command_count)
            .collect::<Vec<_>>();
        assert_eq!(with.command_count, job.command_count + 3);
        assert_eq!(without_waits, plain);
    }

    #[test]
    fn each_stroke_ends_with_its_own_layers_delay() {
        let job = build_jcz_job(&two_layers(500, 1200), &config(JczSourceMode::Co2)).unwrap();
        let commands = decode_packet(&job.packets[0]);
        let seen = delays(&job);
        // Two strokes of the first layer, one of the second, then the wait
        // that closes the list.
        assert_eq!(
            seen.iter().map(|d| d.1).collect::<Vec<_>>(),
            vec![50, 50, 120, 30]
        );
        // Each follows a mark directly: the wait sits at the stroke's end,
        // ahead of the next layer's settings and the next jump.
        for (place, _) in &seen[..3] {
            assert_eq!(commands[place - 1].0, ListCommand::MarkTo.opcode());
        }
        assert_eq!(commands[seen[3].0 - 1].0, ListCommand::DelayTime.opcode());
        assert_eq!(commands[seen[3].0 + 1].0, ListCommand::EndOfList.opcode());
    }

    #[test]
    fn a_stroke_that_sends_no_mark_gets_no_end_delay() {
        let mut custom = params();
        custom.timing.stroke_end_delay_us = 500;
        let job = build_jcz_job(
            &marking(vec![
                GalvoCommand::set_parameters(custom),
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                // A mark to where the mirrors already are.
                GalvoCommand::Mark(point(0x4000, 0x4000)),
                GalvoCommand::Jump(point(0x5000, 0x4000)),
                GalvoCommand::End,
            ]),
            &config(JczSourceMode::Co2),
        )
        .unwrap();
        assert_eq!(
            delays(&job).iter().map(|d| d.1).collect::<Vec<_>>(),
            vec![30]
        );
    }

    #[test]
    fn a_bent_stroke_gets_one_end_delay_after_its_last_mark() {
        let mut custom = params();
        custom.timing.stroke_end_delay_us = 500;
        let job = build_jcz_job(
            &marking(vec![
                GalvoCommand::set_parameters(custom),
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::SmoothMark(point(0x4800, 0x4010)),
                GalvoCommand::Mark(point(0x5000, 0x4000)),
                GalvoCommand::SmoothMark(point(0x5010, 0x4800)),
                GalvoCommand::SmoothMark(point(0x5000, 0x5000)),
                // A stroke made only of points that bend it.
                GalvoCommand::Jump(point(0x6000, 0x4000)),
                GalvoCommand::SmoothMark(point(0x6800, 0x4000)),
                GalvoCommand::End,
            ]),
            &config(JczSourceMode::Co2),
        )
        .unwrap();
        let commands = decode_packet(&job.packets[0]);
        let seen = delays(&job);
        // One wait per stroke, then the wait that closes the list: none
        // between the marks of a stroke.
        assert_eq!(
            seen.iter().map(|d| d.1).collect::<Vec<_>>(),
            vec![50, 50, 30]
        );
        for (place, _) in &seen[..2] {
            assert_eq!(commands[place - 1].0, ListCommand::MarkTo.opcode());
        }
        let marks = commands
            .iter()
            .take(seen[0].0)
            .filter(|(opcode, _)| *opcode == ListCommand::MarkTo.opcode())
            .count();
        assert_eq!(marks, 4);
    }

    #[test]
    fn a_pass_starts_after_the_end_delay_of_the_stroke_before_it() {
        let co2 = config(JczSourceMode::Co2);
        let mut first = params();
        first.timing.stroke_end_delay_us = 500;
        let mut second = first;
        second.power_percent = 80.0;
        // Find the list whose first pass ends, with its end delay, on the
        // last command of a packet. The second pass then opens the next one.
        let mut checked = false;
        for strokes in 1..600_u16 {
            let mut commands = vec![GalvoCommand::set_parameters(first)];
            for row in 0..strokes {
                commands.push(GalvoCommand::Jump(point(0x4000, 0x4000 + row * 16)));
                commands.push(GalvoCommand::Mark(point(0xC000, 0x4000 + row * 16)));
            }
            let pass = commands.len();
            commands.push(GalvoCommand::set_parameters(second));
            commands.push(GalvoCommand::Jump(point(0x4000, 0x2000)));
            commands.push(GalvoCommand::Mark(point(0xC000, 0x2000)));
            commands.push(GalvoCommand::End);
            let (job, packets) =
                build_jcz_job_with_marks(&marking(commands), &co2, &[0, pass]).unwrap();
            let all = job
                .packets
                .iter()
                .flat_map(|packet| decode_packet(packet))
                .collect::<Vec<_>>();
            let power = all
                .iter()
                .rposition(|(opcode, _)| *opcode == ListCommand::MarkPowerRatio.opcode())
                .unwrap();
            assert_eq!(all[power - 1].0, ListCommand::DelayTime.opcode());
            if power % 256 == 0 {
                assert_eq!(packets[1], power / 256);
                checked = true;
                break;
            }
        }
        assert!(checked);
    }

    #[test]
    fn invalid_lists_are_refused() {
        let fiber = config(JczSourceMode::Fiber);
        let build = |commands: Vec<GalvoCommand>| build_jcz_job(&marking(commands), &fiber);

        assert_eq!(
            build(vec![GalvoCommand::set_parameters(params())]),
            Err(JczListError::MissingEnd)
        );
        assert_eq!(
            build(vec![
                GalvoCommand::Jump(point(1, 1)),
                GalvoCommand::Mark(point(2, 2)),
                GalvoCommand::End
            ]),
            Err(JczListError::MarkWithoutParameters)
        );
        let mut other_source = params();
        other_source.source_index = 1;
        assert_eq!(
            build(vec![
                GalvoCommand::set_parameters(other_source),
                GalvoCommand::End
            ]),
            Err(JczListError::UnknownSource { index: 1 })
        );
        // Arbitrary valid integer MOPA widths (e.g. 101 ns at 30 kHz) are accepted.
        let mut custom_width = params();
        custom_width.pulse_width_ns = Some(101);
        let custom_job = build(vec![
            GalvoCommand::set_parameters(custom_width),
            GalvoCommand::End,
        ])
        .unwrap();
        assert!(
            decode_packet(&custom_job.packets[0])
                .iter()
                .any(|(op, args)| *op == ListCommand::FiberPulseWidth.opcode() && args[0] == 101)
        );
        // Zero, > u16::MAX, and widths that meet or exceed the repetition period are refused.
        for bad_width in [0, 33_334, 65_536] {
            let mut bad = params();
            bad.pulse_width_ns = Some(bad_width);
            assert_eq!(
                build(vec![GalvoCommand::set_parameters(bad), GalvoCommand::End]),
                Err(JczListError::PulseWidthNotAllowed {
                    requested_ns: bad_width
                })
            );
        }
        let mut hot = params();
        hot.power_percent = 100.5;
        assert_eq!(
            build(vec![GalvoCommand::set_parameters(hot), GalvoCommand::End]),
            Err(JczListError::InvalidParameter { field: "power" })
        );
        let mut still = params();
        still.mark_speed_mm_s = 0.0;
        assert_eq!(
            build(vec![GalvoCommand::set_parameters(still), GalvoCommand::End]),
            Err(JczListError::InvalidParameter {
                field: "mark speed"
            })
        );
        let mut silent = params();
        silent.frequency_khz = f64::NAN;
        assert_eq!(
            build(vec![
                GalvoCommand::set_parameters(silent),
                GalvoCommand::End
            ]),
            Err(JczListError::InvalidParameter { field: "frequency" })
        );
        assert_eq!(
            build(vec![
                GalvoCommand::set_parameters(params()),
                GalvoCommand::Pointer { on: true },
                GalvoCommand::End
            ]),
            Err(JczListError::PointerInMarkList)
        );
        let mut width_on_co2 = params();
        width_on_co2.pulse_width_ns = Some(100);
        assert_eq!(
            build_jcz_job(
                &marking(vec![
                    GalvoCommand::set_parameters(width_on_co2),
                    GalvoCommand::End
                ]),
                &config(JczSourceMode::Co2)
            ),
            Err(JczListError::PulseWidthOnNonFiberSource)
        );
        let mut bad_bit = config(JczSourceMode::Fiber);
        bad_bit.pointer_port_bit = 0;
        assert_eq!(
            build_jcz_job(&line(), &bad_bit),
            Err(JczListError::InvalidPointerBit)
        );
    }

    #[test]
    fn profile_must_describe_one_supported_source() {
        let one = |kind: GalvoSourceKind| GalvoProfileSettings {
            field_width_mm: 110.0,
            field_height_mm: 110.0,
            sources: vec![GalvoSource {
                kind,
                ..GalvoSource::default()
            }],
            ..GalvoProfileSettings::default()
        };
        let fiber =
            JczListConfig::from_profile(&one(GalvoSourceKind::Fiber), FieldPoint::CENTRE).unwrap();
        assert_eq!(fiber.source, JczSourceMode::Fiber);
        assert_eq!(fiber.pointer_port_bit, 8);
        assert!((fiber.units.units_per_mm - 65_534.0 / 110.0).abs() < 1e-12);
        assert_eq!(
            JczListConfig::from_profile(&one(GalvoSourceKind::Co2), FieldPoint::CENTRE)
                .unwrap()
                .source,
            JczSourceMode::Co2
        );
        assert_eq!(
            JczListConfig::from_profile(&one(GalvoSourceKind::Uv), FieldPoint::CENTRE)
                .unwrap()
                .source,
            JczSourceMode::Uv
        );
        assert_eq!(
            JczListConfig::from_profile(&one(GalvoSourceKind::Diode), FieldPoint::CENTRE),
            Err(JczListError::UnsupportedSourceKind {
                kind: GalvoSourceKind::Diode,
            })
        );
        let mut two = one(GalvoSourceKind::Fiber);
        two.sources.push(GalvoSource {
            id: "second".to_owned(),
            ..GalvoSource::default()
        });
        assert_eq!(
            JczListConfig::from_profile(&two, FieldPoint::CENTRE),
            Err(JczListError::SourceCount { count: 2 })
        );
        assert_eq!(
            JczListConfig::from_profile(&GalvoProfileSettings::default(), FieldPoint::CENTRE),
            Err(JczListError::SourceCount { count: 0 })
        );
        let mut bad = one(GalvoSourceKind::Fiber);
        bad.field_width_mm = 0.0;
        assert!(matches!(
            JczListConfig::from_profile(&bad, FieldPoint::CENTRE),
            Err(JczListError::InvalidProfile(_))
        ));
    }

    #[test]
    fn a_smooth_mark_drops_the_corner_pause_and_the_next_corner_brings_it_back() {
        let build = |commands: Vec<GalvoCommand>| {
            let job = build_jcz_job(&marking(commands), &config(JczSourceMode::Fiber)).unwrap();
            decode_packet(&job.packets[0])
                .into_iter()
                .take(job.command_count)
                .filter(|(opcode, _)| {
                    *opcode == ListCommand::PolygonDelay.opcode()
                        || *opcode == ListCommand::MarkTo.opcode()
                })
                .map(|(opcode, arguments)| {
                    if opcode == ListCommand::MarkTo.opcode() {
                        None
                    } else {
                        Some(arguments[0])
                    }
                })
                .collect::<Vec<_>>()
        };
        let corner = polygon_delay(params().timing.polygon_delay_us);
        assert_ne!(corner, 0);
        let straight = build(vec![
            GalvoCommand::set_parameters(params()),
            GalvoCommand::Jump(point(0x4000, 0x4000)),
            GalvoCommand::Mark(point(0x5000, 0x4000)),
            GalvoCommand::Mark(point(0x5000, 0x5000)),
            GalvoCommand::End,
        ]);
        // Without smooth marks the pause is stated once, as before.
        assert_eq!(straight, [Some(corner), None, None]);
        let bent = build(vec![
            GalvoCommand::set_parameters(params()),
            GalvoCommand::Jump(point(0x4000, 0x4000)),
            GalvoCommand::SmoothMark(point(0x4800, 0x4010)),
            GalvoCommand::SmoothMark(point(0x5000, 0x4000)),
            GalvoCommand::Mark(point(0x5000, 0x5000)),
            GalvoCommand::SmoothMark(point(0x5010, 0x5800)),
            GalvoCommand::Mark(point(0x5000, 0x6000)),
            GalvoCommand::End,
        ]);
        assert_eq!(
            bent,
            [
                Some(corner),
                Some(0),
                None,
                None,
                Some(corner),
                None,
                Some(0),
                None,
                Some(corner),
                None,
            ]
        );
    }

    #[test]
    fn uv_list_sends_period_fpk_and_q_word_without_fiber_opcodes() {
        let mut at_40khz = params();
        at_40khz.frequency_khz = 40.0;
        at_40khz.power_percent = 80.0;
        let job = build_jcz_job(
            &marking(vec![
                GalvoCommand::set_parameters(params()),
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::Mark(point(0xC000, 0x4000)),
                GalvoCommand::set_parameters(at_40khz),
                GalvoCommand::Jump(point(0x4000, 0x5000)),
                GalvoCommand::Mark(point(0xC000, 0x5000)),
                GalvoCommand::End,
            ]),
            &config(JczSourceMode::Uv),
        )
        .unwrap();
        let commands = decode_packet(&job.packets[0])[..job.command_count].to_vec();
        let words = |command: ListCommand| {
            commands
                .iter()
                .filter(|(opcode, _)| *opcode == command.opcode())
                .map(|(_, args)| *args)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            words(ListCommand::MarkFrequency),
            vec![[333, 0, 0, 0, 0], [250, 0, 0, 0, 0]]
        );
        assert_eq!(
            words(ListCommand::SetCo2Fpk),
            vec![[67, 67, 0, 0, 0], [50, 50, 0, 0, 0]]
        );
        assert_eq!(
            words(ListCommand::MarkPowerRatio),
            vec![
                [uv_power_ratio(40.0, 30.0), 0, 0, 0, 0],
                [uv_power_ratio(80.0, 40.0), 0, 0, 0, 0],
            ]
        );
        assert!(words(ListCommand::MarkCurrent).is_empty());
        assert!(words(ListCommand::QSwitchPeriod).is_empty());
        assert!(words(ListCommand::FiberPulseWidth).is_empty());
        // No 8 ms fiber master-oscillator open delay at the start of the list.
        assert_eq!(words(ListCommand::DelayTime), vec![[30, 0, 0, 0, 0]]);
    }

    #[test]
    fn uv_list_reemits_power_ratio_when_power_changes_at_same_frequency() {
        let mut commands = Vec::new();
        for (index, power) in [0.0, 25.0, 50.0, 100.0].into_iter().enumerate() {
            let mut p = params();
            p.frequency_khz = 30.0;
            p.power_percent = power;
            let y = 0x4000 + (index as u16) * 0x0800;
            commands.push(GalvoCommand::set_parameters(p));
            commands.push(GalvoCommand::Jump(point(0x4000, y)));
            commands.push(GalvoCommand::Mark(point(0xC000, y)));
        }
        commands.push(GalvoCommand::End);

        let job = build_jcz_job(&marking(commands), &config(JczSourceMode::Uv)).unwrap();
        let decoded = decode_packet(&job.packets[0])[..job.command_count].to_vec();
        let words = |command: ListCommand| {
            decoded
                .iter()
                .filter(|(opcode, _)| *opcode == command.opcode())
                .map(|(_, args)| args[0])
                .collect::<Vec<_>>()
        };

        // Same frequency throughout: frequency and FPK are emitted once.
        assert_eq!(words(ListCommand::MarkFrequency), vec![333]);
        assert_eq!(words(ListCommand::SetCo2Fpk), vec![67]);
        // Power changes at the same frequency must re-emit MarkPowerRatio every time,
        // with 0% emitting 0 and higher powers strictly increasing.
        let ratios = words(ListCommand::MarkPowerRatio);
        assert_eq!(
            ratios,
            vec![
                0,
                uv_power_ratio(25.0, 30.0),
                uv_power_ratio(50.0, 30.0),
                uv_power_ratio(100.0, 30.0),
            ]
        );
        assert!(ratios.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn uv_refuses_mopa_pulse_width() {
        let mut with_width = params();
        with_width.pulse_width_ns = Some(100);
        assert_eq!(
            build_jcz_job(
                &marking(vec![
                    GalvoCommand::set_parameters(with_width),
                    GalvoCommand::End,
                ]),
                &config(JczSourceMode::Uv),
            ),
            Err(JczListError::PulseWidthOnNonFiberSource)
        );
    }

    #[test]
    fn multi_packet_frame_list_never_pads_intermediate_packets_with_end_of_list() {
        let mut commands = vec![GalvoCommand::Pointer { on: true }];
        for step in 0..320_u16 {
            let x = 0x4000 + (step % 16) * 0x0400;
            let y = 0x4000 + (step / 16) * 0x0400;
            commands.push(GalvoCommand::Jump(point(x, y)));
        }
        commands.push(GalvoCommand::Pointer { on: false });
        commands.push(GalvoCommand::End);

        let job = build_jcz_job(&marking(commands), &config(JczSourceMode::Uv)).unwrap();
        assert_eq!(job.kind, JczJobKind::Frame);
        assert!(job.packets.len() >= 2);
        // Every non-final packet must contain 256 real commands and zero EndOfList
        // words, because physical JCZ boards stop execution on the first 0x8002.
        for packet in &job.packets[..job.packets.len() - 1] {
            let decoded = decode_packet(packet);
            assert_eq!(decoded.len(), COMMANDS_PER_PACKET);
            assert!(
                decoded
                    .iter()
                    .all(|(opcode, _)| *opcode != ListCommand::EndOfList.opcode()),
                "intermediate frame packet must not contain EndOfList"
            );
        }
        let last = decode_packet(job.packets.last().unwrap());
        let first_end = last
            .iter()
            .position(|(opcode, _)| *opcode == ListCommand::EndOfList.opcode())
            .expect("final packet must end with EndOfList");
        assert!(
            last[first_end..]
                .iter()
                .all(|(opcode, args)| *opcode == ListCommand::EndOfList.opcode() && *args == [0; 5])
        );
    }

    #[test]
    fn from_profile_wires_custom_pointer_port_bit_and_open_mo_delay() {
        let mut settings = GalvoProfileSettings {
            sources: vec![GalvoSource::default()],
            ..GalvoProfileSettings::default()
        };
        let default_cfg = JczListConfig::from_profile(&settings, FieldPoint::CENTRE).unwrap();
        assert_eq!(default_cfg.pointer_port_bit, DEFAULT_POINTER_PORT_BIT);
        assert_eq!(default_cfg.open_mo_delay_us, 8_000);

        settings.pointer_port_bit = Some(10);
        settings.open_mo_delay_us = Some(12_000);
        let custom_cfg = JczListConfig::from_profile(&settings, FieldPoint::CENTRE).unwrap();
        assert_eq!(custom_cfg.pointer_port_bit, 10);
        assert_eq!(custom_cfg.open_mo_delay_us, 12_000);

        let frame = build_jcz_job(
            &marking(vec![
                GalvoCommand::Pointer { on: true },
                GalvoCommand::Jump(point(0x4000, 0x4000)),
                GalvoCommand::Pointer { on: false },
                GalvoCommand::End,
            ]),
            &custom_cfg,
        )
        .unwrap();
        assert!(
            decode_packet(&frame.packets[0])
                .iter()
                .any(|(op, args)| *op == ListCommand::WritePort.opcode() && args[0] == (1 << 10))
        );
    }
}
