//! Service session for a JCZ LMC galvo board.
//!
//! The backend has only been run against the virtual board. It has never
//! been run on a physical machine. Because of that, the user is shown one
//! notice before the first connection to a board: nothing but two identity
//! questions is sent until it has been accepted. Whether it was accepted is
//! kept per board in the settings file.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use beambench_common::geometry::Point2D;
use beambench_common::{
    ControllerDriverId, ControllerEvidenceState, ControllerFamily, ControllerModel,
    ControllerProductTier, DepthPassProgress, DeviceCapabilities, JobProgress, JobState,
    MachineRunState, MachineStatus, PositiveControllerIdentity, SessionState,
};
use beambench_core::Project;
use beambench_core::galvo::{GalvoProfileSettings, GalvoZAxisConfig};
use beambench_galvo::jcz::{
    JczCorrectionTable, JczIdentity, JczJob, JczJobKind, JczListConfig, JczPhase, JczSession,
    JczSessionConfig, JczSourceMode, JczStopOutcome, JczUsbDeviceInfo, JczUsbIo, build_jcz_job,
};
use beambench_galvo::{
    FieldPoint, GalvoCompileConfig, GalvoRotaryConfig, compile_galvo_program, estimated_turn_secs,
    split_galvo_program,
};
use beambench_planner::{
    CylinderWarp, ExecutionPlan, GalvoPassMarker, GalvoProgram, GalvoWait,
    estimate_galvo_duration_secs, lower_plan_to_galvo, lower_plan_to_galvo_with_grayscale_buckets,
};

/// Number of quantized power buckets used when lowering grayscale rasters for JCZ boards.
pub const JCZ_GRAYSCALE_BUCKETS: u8 = 64;

/// Maximum grayscale strokes allowed for one JCZ job (bounded so each stroke fits
/// within the default 10,000,000-command compile budget).
pub const JCZ_GRAYSCALE_STROKE_LIMIT: usize = 10_000_000 / 3;
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Error codes the desktop turns into translated messages.
pub const FIRST_USE_ACKNOWLEDGEMENT_REQUIRED: &str = "[galvo_first_use_acknowledgement_required]";
pub const OUTPUT_MAY_BE_ACTIVE: &str = "[galvo_output_may_be_active]";

type RuntimeIo = Box<dyn JczUsbIo + Send>;

/// What the per-board notice record is keyed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JczBoardKeySource {
    /// The serial number the board itself reports.
    BoardSerial,
    /// The board reported no serial number, so the USB port it is plugged
    /// into stands in. Moving it to another port asks again.
    UsbPort,
}

/// An opaque key for one board. The serial number is hashed, so the settings
/// file does not hold it in readable form.
pub fn jcz_board_key(
    identity: &JczIdentity,
    device: &JczUsbDeviceInfo,
) -> (String, JczBoardKeySource) {
    // The last reply word is the status word, which changes from moment to
    // moment. The first three carry the serial number.
    let serial = &identity.serial[..3];
    let (source, material) = if serial.iter().any(|word| *word != 0) {
        (
            JczBoardKeySource::BoardSerial,
            format!("serial:{:04x}{:04x}{:04x}", serial[0], serial[1], serial[2]),
        )
    } else {
        (
            JczBoardKeySource::UsbPort,
            format!("usb-port:{}:{:?}", device.bus_id, device.port_numbers),
        )
    };
    let digest = Sha256::digest(format!("beambench.galvo.first-use.v1|jcz-lmc|{material}"));
    (format!("jcz-{digest:x}"), source)
}

fn jcz_capabilities(source: JczSourceMode) -> DeviceCapabilities {
    DeviceCapabilities {
        can_pause_resume: true,
        can_frame: source != JczSourceMode::Uv,
        can_run_job: true,
        supports_rotary: true,
        ..DeviceCapabilities::disabled()
    }
}

/// A board that has answered the two identity questions and nothing else.
pub struct JczIdentifiedBoard {
    session: JczSession<RuntimeIo>,
    device: JczUsbDeviceInfo,
    settings: GalvoProfileSettings,
    board_key: String,
    board_key_source: JczBoardKeySource,
}

impl JczIdentifiedBoard {
    /// Ask the board who it is. This sends the serial number and version
    /// questions and nothing that can move a mirror or enable a source.
    pub fn identify(
        io: impl JczUsbIo + Send + 'static,
        device: JczUsbDeviceInfo,
        settings: GalvoProfileSettings,
    ) -> Result<Self, String> {
        let config =
            JczSessionConfig::from_profile(&settings).map_err(|error| error.to_string())?;
        let session = JczSession::connect(Box::new(io) as RuntimeIo, config)
            .map_err(|error| error.to_string())?;
        let (board_key, board_key_source) = jcz_board_key(&session.identity(), &device);
        Ok(Self {
            session,
            device,
            settings,
            board_key,
            board_key_source,
        })
    }

    pub fn board_key(&self) -> &str {
        &self.board_key
    }

    pub const fn board_key_source(&self) -> JczBoardKeySource {
        self.board_key_source
    }

    /// Initialize the board and make the session usable. Refused unless the
    /// notice has been accepted for this board.
    pub fn into_session(
        mut self,
        notice_accepted: bool,
        correction: Option<&JczCorrectionTable>,
    ) -> Result<JczRuntimeSession, String> {
        if !notice_accepted {
            return Err(format!(
                "{FIRST_USE_ACKNOWLEDGEMENT_REQUIRED} The notice for this galvo board has not been accepted. Nothing was sent to the board beyond reading its identity."
            ));
        }
        self.session
            .initialize(correction)
            .map_err(|error| format!("{OUTPUT_MAY_BE_ACTIVE} Setting up the board failed: {error}. If the laser is active, use the machine's own stop."))?;
        let output_port_mask = self.session.inactive_port();
        Ok(JczRuntimeSession {
            session: self.session,
            device: self.device,
            settings: self.settings,
            board_key: self.board_key,
            board_key_source: self.board_key_source,
            active: None,
            output_port_mask,
            correction_loaded: correction.is_some(),
            connected: true,
            z_offset_mm: 0.0,
            pending_z_mm: None,
        })
    }
}

/// What a job build needs from the session, read under the session lock so
/// the job can be built without it.
#[derive(Debug, Clone)]
pub struct JczJobInputs {
    pub settings: GalvoProfileSettings,
    pub start: FieldPoint,
}

/// One rotary strip compiled for JCZ execution.
#[derive(Debug, Clone)]
pub struct JczBuiltRotaryStrip {
    pub job: JczJob,
    /// Relative motor steps to turn before burning this strip.
    pub turn: i64,
}

/// Multi-strip rotary execution plan for a JCZ session.
#[derive(Debug, Clone)]
pub struct JczBuiltRotaryPlan {
    /// Remaining strips to execute AFTER the first strip (which is in
    /// `JczBuiltJob::job`).
    pub remaining: Vec<JczBuiltRotaryStrip>,
    pub steps_per_rotation: f64,
}

/// One focus-depth stretch compiled for JCZ automatic Z-axis stepping.
#[derive(Debug, Clone)]
pub struct JczBuiltZStretch {
    pub job: JczJob,
    /// Relative signed Z motor steps to execute before marking this stretch.
    pub z_delta_steps: i64,
    pub pass_starts: Vec<(usize, DepthPassProgress)>,
}

/// Multi-stretch automatic Z-stepping plan for a JCZ session.
#[derive(Debug, Clone)]
pub struct JczBuiltZPlan {
    /// Initial Z delta steps before the first stretch (`JczBuiltJob::job`).
    pub first_z_delta_steps: i64,
    /// Remaining stretches to execute AFTER the first stretch.
    pub remaining: Vec<JczBuiltZStretch>,
    pub z_axis: GalvoZAxisConfig,
}

/// A job ready to hand to the session.
#[derive(Debug, Clone)]
pub struct JczBuiltJob {
    pub job: JczJob,
    pub estimated_secs: f64,
    /// The packet in which each pass of a sliced depth engraving starts, in
    /// order. Empty for every other job.
    pub pass_starts: Vec<(usize, DepthPassProgress)>,
    /// Present for split-by-width galvo rotary marking jobs.
    pub rotary: Option<JczBuiltRotaryPlan>,
    /// Present for multi-depth JCZ jobs with motorized Z-axis enabled.
    pub z_plan: Option<JczBuiltZPlan>,
}

/// Partition a lowered galvo program into contiguous stretches of equal
/// `focus_drop_mm` when motorized Z-axis is enabled. Returns `Ok(None)` when
/// Z-stepping is disabled or no stroke asks for a non-zero focus drop.
fn split_program_by_focus_drop(
    program: &GalvoProgram,
    z_axis: &GalvoZAxisConfig,
) -> Result<Option<Vec<(GalvoProgram, f64)>>, String> {
    if !z_axis.enabled {
        return Ok(None);
    }
    // An invalid step is reported without applying any drop. Check
    // the problem before treating the resulting all-zero plan as flat.
    if let Some(problem) = &program.focus_step_problem {
        return Err(problem.clone());
    }
    let has_drop = program
        .strokes
        .iter()
        .any(|stroke| stroke.focus_drop_mm.abs() > 1e-9);
    if !has_drop {
        return Ok(None);
    }
    z_axis.validate().map_err(|e| e.to_string())?;
    let mut ranges: Vec<(usize, usize, f64)> = Vec::new();
    for (idx, stroke) in program.strokes.iter().enumerate() {
        let drop = stroke.focus_drop_mm;
        if !drop.is_finite() {
            return Err("Invalid focus drop value in galvo job.".to_string());
        }
        if drop.abs() > z_axis.max_travel_mm + 1e-9 {
            return Err(format!(
                "Requested Z travel of {:.2} mm exceeds the profile Z limit of {:.1} mm.",
                drop.abs(),
                z_axis.max_travel_mm
            ));
        }
        if let Some(last) = ranges.last_mut()
            && (drop - last.2).abs() <= 1e-9
        {
            last.1 = idx + 1;
        } else {
            ranges.push((idx, idx + 1, drop));
        }
    }
    let mut stretches = Vec::with_capacity(ranges.len());
    for (range_idx, (start, end, drop)) in ranges.iter().copied().enumerate() {
        let is_last = range_idx + 1 == ranges.len();
        let strokes = program.strokes[start..end].to_vec();
        let smooth_points = if program.smooth_points.len() >= end {
            program.smooth_points[start..end].to_vec()
        } else {
            Vec::new()
        };
        let pass_markers: Vec<GalvoPassMarker> = program
            .pass_markers
            .iter()
            .filter(|m| m.first_stroke >= start && m.first_stroke < end)
            .map(|m| GalvoPassMarker {
                first_stroke: m.first_stroke - start,
                ..*m
            })
            .collect();
        let waits: Vec<GalvoWait> = program
            .waits
            .iter()
            .filter(|w| {
                (w.before_stroke >= start && w.before_stroke < end)
                    || (is_last && w.before_stroke == program.strokes.len())
            })
            .map(|w| GalvoWait {
                before_stroke: (w.before_stroke - start).min(end - start),
                seconds: w.seconds,
            })
            .collect();
        stretches.push((
            GalvoProgram {
                params: program.params.clone(),
                strokes,
                pass_markers,
                waits,
                focus_step_problem: None,
                smooth_points,
                grayscale_ranges: Vec::new(),
            },
            drop,
        ));
    }
    Ok(Some(stretches))
}

fn start_point(inputs: &JczJobInputs) -> Point2D {
    // Used only for the time estimate, so the field centre is close enough.
    Point2D::new(
        inputs.settings.field_width_mm / 2.0,
        inputs.settings.field_height_mm / 2.0,
    )
}

/// Build a marking job. `cylinder` bends the artwork for a round object.
pub fn build_jcz_mark_job(
    inputs: &JczJobInputs,
    plan: &ExecutionPlan,
    project: &Project,
    cylinder: Option<&CylinderWarp>,
) -> Result<JczBuiltJob, String> {
    let mut program = beambench_planner::galvo::lower_plan_to_jcz(
        plan,
        project,
        &inputs.settings,
        JCZ_GRAYSCALE_STROKE_LIMIT,
        JCZ_GRAYSCALE_BUCKETS,
    )
    .map_err(|error| format!("The job cannot run on this galvo machine: {error}"))?;
    if let Some(cylinder) = cylinder {
        cylinder
            .apply(&mut program)
            .map_err(|error| error.to_string())?;
    }
    if !program.has_marks() {
        return Err("The job has nothing to mark".to_string());
    }
    let config =
        JczListConfig::from_profile(&inputs.settings, inputs.start).map_err(|e| e.to_string())?;
    if let Some(stretches) = split_program_by_focus_drop(&program, &inputs.settings.z_axis)? {
        let z_axis = inputs.settings.z_axis;
        let sign = if z_axis.reverse { -1.0 } else { 1.0 };
        let mut prev_steps: i64 = 0;
        let mut estimated_secs = 0.0;
        let mut compiled = Vec::with_capacity(stretches.len());
        let mut cursor = config.start;
        for (stretch_program, drop_mm) in stretches {
            estimated_secs += estimate_galvo_duration_secs(
                &stretch_program,
                &inputs.settings.timing,
                start_point(inputs),
            );
            let passes: Vec<DepthPassProgress> = stretch_program
                .pass_markers
                .iter()
                .map(|marker| DepthPassProgress {
                    pass: marker.pass,
                    total: marker.total,
                    round: marker.round,
                })
                .collect();
            let mut stretch_config = config.clone();
            stretch_config.start = cursor;
            let (job, pass_packets) = beambench_galvo::jcz::list::prepare_mark_job(
                stretch_program,
                &inputs.settings,
                stretch_config,
            )?;
            if job.kind != JczJobKind::Mark {
                return Err("The job has nothing to mark".to_string());
            }
            cursor = job.final_position;
            // Positive focus_drop_mm lowers the head (negative Z delta).
            let target_steps = (-drop_mm * z_axis.steps_per_mm * sign).round() as i64;
            let z_delta_steps = target_steps - prev_steps;
            if z_delta_steps != 0 {
                estimated_secs += 0.6;
            }
            prev_steps = target_steps;
            let pass_starts = pass_packets.into_iter().zip(passes).collect();
            compiled.push(JczBuiltZStretch {
                job,
                z_delta_steps,
                pass_starts,
            });
        }
        if prev_steps != 0 {
            estimated_secs += 0.6;
        }
        let mut iter = compiled.into_iter();
        let first = iter
            .next()
            .ok_or_else(|| "The job has nothing to mark".to_string())?;
        let remaining: Vec<JczBuiltZStretch> = iter.collect();
        return Ok(JczBuiltJob {
            job: first.job,
            estimated_secs,
            pass_starts: first.pass_starts,
            rotary: None,
            z_plan: Some(JczBuiltZPlan {
                first_z_delta_steps: first.z_delta_steps,
                remaining,
                z_axis,
            }),
        });
    }
    let estimated_secs =
        estimate_galvo_duration_secs(&program, &inputs.settings.timing, start_point(inputs));
    let passes: Vec<DepthPassProgress> = program
        .pass_markers
        .iter()
        .map(|marker| DepthPassProgress {
            pass: marker.pass,
            total: marker.total,
            round: marker.round,
        })
        .collect();
    let (job, pass_packets) =
        beambench_galvo::jcz::list::prepare_mark_job(program, &inputs.settings, config)?;
    let pass_starts = pass_packets.into_iter().zip(passes).collect();
    if job.kind != JczJobKind::Mark {
        return Err("The job has nothing to mark".to_string());
    }
    Ok(JczBuiltJob {
        job,
        estimated_secs,
        pass_starts,
        rotary: None,
        z_plan: None,
    })
}

/// Build a split-by-width galvo rotary marking job for a JCZ board.
pub fn build_jcz_rotary_mark_job(
    inputs: &JczJobInputs,
    plan: &ExecutionPlan,
    project: &Project,
    rotary: &GalvoRotaryConfig,
) -> Result<JczBuiltJob, String> {
    let program = lower_plan_to_galvo_with_grayscale_buckets(
        plan,
        project,
        &inputs.settings,
        JCZ_GRAYSCALE_STROKE_LIMIT,
        JCZ_GRAYSCALE_BUCKETS,
    )
    .map_err(|error| format!("The job cannot run on this galvo machine: {error}"))?;
    if !program.has_marks() {
        return Err("The job has nothing to mark".to_string());
    }
    let strips = split_galvo_program(&program, rotary);
    if strips.is_empty() {
        return Err("The job has nothing to mark".to_string());
    }
    let center = start_point(inputs);
    let mut estimated_secs = estimated_turn_secs(&strips, rotary.steps_per_rotation);
    let config =
        JczListConfig::from_profile(&inputs.settings, inputs.start).map_err(|e| e.to_string())?;
    let mut compiled = Vec::with_capacity(strips.len());
    for strip in strips {
        estimated_secs +=
            estimate_galvo_duration_secs(&strip.program, &inputs.settings.timing, center);
        let (job, _) = beambench_galvo::jcz::list::prepare_mark_job(
            strip.program,
            &inputs.settings,
            config.clone(),
        )?;
        if job.kind != JczJobKind::Mark {
            return Err("The job has nothing to mark".to_string());
        }
        compiled.push(JczBuiltRotaryStrip {
            job,
            turn: strip.turn,
        });
    }
    let mut iter = compiled.into_iter();
    let first = iter
        .next()
        .ok_or_else(|| "The job has nothing to mark".to_string())?;
    let remaining: Vec<JczBuiltRotaryStrip> = iter.collect();
    Ok(JczBuiltJob {
        job: first.job,
        estimated_secs,
        pass_starts: Vec::new(),
        rotary: Some(JczBuiltRotaryPlan {
            remaining,
            steps_per_rotation: rotary.steps_per_rotation,
        }),
        z_plan: None,
    })
}

/// Build a framing job: the pointer traces the outline with the source off.
/// A plan that would mark anything is refused.
pub fn build_jcz_frame_job(
    inputs: &JczJobInputs,
    plan: &ExecutionPlan,
    cylinder: Option<&CylinderWarp>,
) -> Result<JczBuiltJob, String> {
    let mut program = lower_plan_to_galvo(plan, &[], &inputs.settings)
        .map_err(|error| format!("The frame cannot run on this galvo machine: {error}"))?;
    if let Some(cylinder) = cylinder {
        cylinder
            .apply(&mut program)
            .map_err(|error| error.to_string())?;
    }
    if program.has_marks() {
        return Err("A galvo frame must not contain marks".to_string());
    }
    let estimated_secs =
        estimate_galvo_duration_secs(&program, &inputs.settings.timing, start_point(inputs));
    let list = compile_galvo_program(&program, &inputs.settings, &GalvoCompileConfig::default())
        .map_err(|error| format!("The frame cannot run on this galvo machine: {error}"))?;
    if !list.is_zero_output() {
        return Err("A galvo frame must not contain marks".to_string());
    }
    let config = JczListConfig::from_profile(&inputs.settings, inputs.start)
        .map_err(|error| error.to_string())?;
    let job = build_jcz_job(&list, &config).map_err(|error| error.to_string())?;
    if job.kind != JczJobKind::Frame {
        return Err("A galvo frame must not contain marks".to_string());
    }
    Ok(JczBuiltJob {
        job,
        estimated_secs,
        pass_starts: Vec::new(),
        rotary: None,
        z_plan: None,
    })
}

pub struct JczRuntimeSession {
    session: JczSession<RuntimeIo>,
    device: JczUsbDeviceInfo,
    settings: GalvoProfileSettings,
    board_key: String,
    board_key_source: JczBoardKeySource,
    /// The kind of job this session started and has not seen end.
    active: Option<JczJobKind>,
    /// Last output port bitmask written while idle (e.g. `done_output_bit`).
    output_port_mask: u16,
    correction_loaded: bool,
    connected: bool,
    /// Cumulative manual Z-axis offset from session start, in millimetres
    /// (`+` = up / away from material, `-` = down / closer to material).
    z_offset_mm: f64,
    // Retain a pending target on interruption. A new connection and
    // physically re-established reference are then required.
    pending_z_mm: Option<f64>,
}

impl JczRuntimeSession {
    pub const fn driver(&self) -> ControllerDriverId {
        ControllerDriverId::JczGalvo
    }

    pub const fn controller_model(&self) -> ControllerModel {
        ControllerModel::JczLmc
    }

    pub const fn product_tier(&self) -> ControllerProductTier {
        ControllerProductTier::Beta
    }

    /// Emulated: the backend has passed against the virtual board only.
    pub const fn evidence_state(&self) -> ControllerEvidenceState {
        ControllerEvidenceState::Emulated
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        jcz_capabilities(self.session.config().source)
    }

    pub fn board_key(&self) -> &str {
        &self.board_key
    }

    pub const fn board_key_source(&self) -> JczBoardKeySource {
        self.board_key_source
    }

    pub fn settings(&self) -> &GalvoProfileSettings {
        &self.settings
    }

    /// Keep the live session's IO configuration and door-check toggle in sync
    /// with profile edits saved while connected.
    pub fn update_io_settings(
        &mut self,
        io: beambench_core::galvo::GalvoIoConfig,
        cover_check_disabled: bool,
    ) {
        self.settings.io = io;
        self.settings.cover_check_disabled = cover_check_disabled;
    }

    /// Keep the live session's framing pointer offset and scale in sync with
    /// pointer calibration saved while connected and idle.
    pub fn update_pointer_settings(&mut self, offset: [f64; 2], scale_pct: Option<[f64; 2]>) {
        self.settings.pointer_offset_x_mm = offset[0];
        self.settings.pointer_offset_y_mm = offset[1];
        if let Some(scale) = scale_pct {
            self.settings.pointer_scale_x_pct = scale[0];
            self.settings.pointer_scale_y_pct = scale[1];
        }
    }

    /// Read the board's 16-bit digital input port mask (`ReadPort` `0x0025`).
    pub fn read_ports(&mut self) -> Result<u16, String> {
        if !self.connected {
            return Err("Not connected".into());
        }
        self.session.read_ports().map_err(|error| error.to_string())
    }

    /// Write the full 16-bit digital output port mask (`WritePort` `0x0021`)
    /// while the session is idle.
    pub fn write_port(&mut self, mask: u16) -> Result<(), String> {
        if !self.connected {
            return Err("Not connected".into());
        }
        if self.session.config().source == JczSourceMode::Uv {
            let pointer = self
                .settings
                .pointer_port_bit
                .unwrap_or(beambench_galvo::jcz::protocol::DEFAULT_POINTER_PORT_BIT);
            if mask
                .checked_shr(pointer.into())
                .is_some_and(|bits| bits & 1 != 0)
            {
                return Err(crate::ops::galvo_io::UV_FRAME_DISABLED.into());
            }
        }
        self.session
            .write_port(mask)
            .map_err(|error| error.to_string())?;
        self.output_port_mask = mask;
        Ok(())
    }

    /// Set or clear a single general-purpose output bit (`0..16`) while idle,
    /// preserving any other output bits. Bit 0 is reserved for the marking gate.
    pub fn set_output_bit(&mut self, bit: u8, high: bool) -> Result<(), String> {
        if bit >= 16 {
            return Err("JCZ output port bits must be between 0 and 15.".into());
        }
        if bit == beambench_galvo::jcz::protocol::PORT_BIT_MARKING {
            return Err("JCZ output bit 0 is reserved for the laser marking gate.".into());
        }
        let bit_mask = 1u16 << bit;
        let next = if high {
            self.output_port_mask | bit_mask
        } else {
            self.output_port_mask & !bit_mask
        };
        self.write_port(next)
    }

    pub const fn z_offset_mm(&self) -> f64 {
        self.z_offset_mm
    }

    /// Update runtime Z-axis settings from the active profile when idle.
    pub fn sync_z_axis_config(&mut self, z_axis: GalvoZAxisConfig) {
        self.settings.z_axis = z_axis;
    }

    pub fn detected_identity(&self) -> PositiveControllerIdentity {
        let identity = self.session.identity();
        PositiveControllerIdentity {
            family: ControllerFamily::Galvo,
            model: ControllerModel::JczLmc,
            firmware_identity: Some("JCZ LMC galvo board".to_string()),
            firmware_version: Some(format!("{:04x}", identity.version[0])),
            evidence: vec![format!(
                "USB {:04x}:{:04x} answered the serial number and version questions",
                self.device.vendor_id, self.device.product_id
            )],
        }
    }

    pub fn session_state(&self) -> SessionState {
        if !self.connected {
            return SessionState::Disconnected;
        }
        match self.session.phase() {
            JczPhase::Identified => SessionState::Validating,
            JczPhase::Ready => SessionState::Ready,
            JczPhase::Running => SessionState::Running,
            JczPhase::Paused => SessionState::Paused,
            JczPhase::Recovery(_) => SessionState::Error,
        }
    }

    pub fn machine_status(&self) -> MachineStatus {
        let run_state = if !self.connected {
            MachineRunState::Sleep
        } else {
            match self.session.phase() {
                JczPhase::Identified | JczPhase::Ready => MachineRunState::Idle,
                JczPhase::Running => MachineRunState::Run,
                JczPhase::Paused => MachineRunState::Hold,
                JczPhase::Recovery(_) => MachineRunState::Alarm,
            }
        };
        MachineStatus {
            run_state,
            feed_override: 100,
            spindle_override: 100,
            rapid_override: 100,
            ..MachineStatus::default()
        }
    }

    pub fn controller_info(&self) -> HashMap<String, String> {
        let identity = self.session.identity();
        let source = match self.session.config().source {
            JczSourceMode::Fiber => "Fiber",
            JczSourceMode::Co2 => "CO2",
            JczSourceMode::Uv => "UV",
        };
        let mut info = HashMap::from([
            ("Controller".to_string(), "JCZ LMC galvo board".to_string()),
            (
                "USB ID".to_string(),
                format!(
                    "{:04x}:{:04x}",
                    self.device.vendor_id, self.device.product_id
                ),
            ),
            ("Transport".to_string(), "Direct USB".to_string()),
            ("USB path".to_string(), self.device.stable_id()),
            ("Support tier".to_string(), "Beta".to_string()),
            (
                "Hardware testing".to_string(),
                "Never run on a physical machine".to_string(),
            ),
            ("Laser source".to_string(), source.to_string()),
            (
                "Field size".to_string(),
                format!(
                    "{:.0} x {:.0} mm",
                    self.settings.field_width_mm, self.settings.field_height_mm
                ),
            ),
            (
                "Lens correction".to_string(),
                if self.correction_loaded {
                    "Loaded from file"
                } else {
                    "None"
                }
                .to_string(),
            ),
            (
                "Board version".to_string(),
                format!("{:04x}", identity.version[0]),
            ),
        ]);
        if let Some(manufacturer) = &self.device.manufacturer {
            info.insert("USB manufacturer".to_string(), manufacturer.clone());
        }
        if let Some(product) = &self.device.product {
            info.insert("USB product".to_string(), product.clone());
        }
        if let Some(driver) = &self.device.driver {
            info.insert("USB driver".to_string(), driver.clone());
        }
        info
    }

    pub fn job_inputs(&self) -> JczJobInputs {
        JczJobInputs {
            settings: self.settings.clone(),
            start: self.session.position(),
        }
    }

    /// Accept a built job. Nothing is sent here: the job tick loop sends one
    /// small piece per tick, so Stop stays reachable between pieces.
    pub fn start_job(&mut self, built: JczBuiltJob) -> Result<JczRuntimeJob, String> {
        if built.job.kind == JczJobKind::Frame && !self.capabilities().can_frame {
            return Err(crate::ops::galvo_io::UV_FRAME_DISABLED.into());
        }
        self.require_known_z()?;
        if let Some(plan) = &built.z_plan {
            if plan.z_axis != self.settings.z_axis || !plan.z_axis.enabled {
                return Err("Z-axis settings changed. Rebuild the job.".into());
            }
            let mut target = self.z_offset_mm;
            let mut total = 0i64;
            for delta in std::iter::once(plan.first_z_delta_steps)
                .chain(plan.remaining.iter().map(|step| step.z_delta_steps))
            {
                target = self.checked_z_target(target, delta)?;
                total = total.checked_add(delta).ok_or("Z travel overflow")?;
            }
            self.checked_z_target(target, total.checked_neg().ok_or("Z return overflow")?)?;
        }
        let kind = built.job.kind;
        let rotary = built.rotary.map(|plan| JczRotaryState {
            remaining: VecDeque::from(plan.remaining),
            steps_per_rotation: plan.steps_per_rotation,
            total_turned: 0,
            phase: JczRotaryPhase::MarkingStrip,
            paused_during_turn: false,
        });
        let z_state = if let Some(plan) = built.z_plan {
            let mut remaining = VecDeque::from(plan.remaining);
            if plan.first_z_delta_steps != 0 {
                remaining.push_front(JczBuiltZStretch {
                    job: built.job,
                    z_delta_steps: plan.first_z_delta_steps,
                    pass_starts: built.pass_starts,
                });
                self.start_z_step(plan.first_z_delta_steps)?;
                self.active = Some(kind);
                return Ok(JczRuntimeJob {
                    state: JobState::Running,
                    kind,
                    started_at: Instant::now(),
                    paused_at: None,
                    paused_duration: Duration::ZERO,
                    steps_done: 0,
                    steps_total: 0,
                    packets_sent: 0,
                    packets_total: 0,
                    pass_starts: Vec::new(),
                    estimated_secs: built.estimated_secs,
                    error_message: None,
                    rotary: None,
                    z_state: Some(JczZState {
                        remaining,
                        total_moved_steps: plan.first_z_delta_steps,
                        phase: JczZPhase::SteppingBeforeStretch,
                        paused_during_move: false,
                    }),
                });
            }
            Some(JczZState {
                remaining,
                total_moved_steps: 0,
                phase: JczZPhase::MarkingStretch,
                paused_during_move: false,
            })
        } else {
            None
        };
        self.session
            .start(built.job)
            .map_err(|error| error.to_string())?;
        self.active = Some(kind);
        Ok(JczRuntimeJob {
            state: JobState::Running,
            kind,
            started_at: Instant::now(),
            paused_at: None,
            paused_duration: Duration::ZERO,
            steps_done: 0,
            steps_total: 0,
            packets_sent: 0,
            packets_total: 0,
            pass_starts: built.pass_starts,
            estimated_secs: built.estimated_secs,
            error_message: None,
            rotary,
            z_state,
        })
    }

    fn require_known_z(&self) -> Result<(), String> {
        if self.pending_z_mm.is_some() {
            return Err("Z position is uncertain. Re-establish the physical reference and reconnect before moving or marking.".into());
        }
        Ok(())
    }

    fn checked_z_target(&self, origin: f64, steps: i64) -> Result<f64, String> {
        let axis = self.settings.z_axis;
        axis.validate().map_err(|e| e.to_string())?;
        let delta = steps as f64 / axis.steps_per_mm * if axis.reverse { -1. } else { 1. };
        let target = origin + delta;
        if !target.is_finite() || target.abs().max(delta.abs()) > axis.max_travel_mm + 1e-9 {
            return Err(format!(
                "Z move {delta:+.3} mm to {target:.3} mm exceeds the maximum travel limit of {:.3} mm.",
                axis.max_travel_mm
            ));
        }
        Ok(target)
    }

    fn start_z_step(&mut self, steps: i64) -> Result<bool, String> {
        self.require_known_z()?;
        let target = self.checked_z_target(self.z_offset_mm, steps)?;
        if !self
            .session
            .start_z_move(steps, self.settings.z_axis.steps_per_mm)
            .map_err(|e| e.to_string())?
        {
            return Ok(false);
        }
        self.pending_z_mm = Some(target);
        Ok(true)
    }

    fn advance_z_step(&mut self) -> Result<bool, String> {
        if !self
            .session
            .advance_axis_move()
            .map_err(|e| e.to_string())?
        {
            return Ok(false);
        }
        if let Some(target) = self.pending_z_mm.take() {
            self.z_offset_mm = target;
        }
        Ok(true)
    }

    // Manual moves own the session lock through completion. The background
    // monitor cannot read a latched stop or catch a new press in that time.
    fn check_manual_axis_stop(&mut self, moving: bool) -> Result<(), String> {
        let io = self.settings.io;
        let Some(bit) = io.stop_input_bit else {
            return Ok(());
        };
        let error = match self.read_ports() {
            Ok(mask)
                if !crate::ops::galvo_io::is_bit_active(
                    u32::from(mask),
                    bit,
                    io.stop_active_high,
                ) =>
            {
                return Ok(());
            }
            Ok(_) => format!(
                "[galvo_io_stop_active] Hardware stop input is active on IN{}.",
                bit + 1
            ),
            Err(error) => {
                format!("[galvo_io_read_failed] Cannot check the hardware stop input: {error}")
            }
        };
        if moving {
            self.stop_outputs()?;
        }
        Err(error)
    }

    /// Manually jog the JCZ motorized Z-axis by `delta_mm` millimetres
    /// (`+` = up/away from material, `-` = down/closer) while idle, with a
    /// fail-closed `max_travel_mm` clamp. Interruptible by `cancelled`.
    pub fn move_z_axis(
        &mut self,
        delta_mm: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<f64, String> {
        if !self.connected {
            return Err("Not connected".into());
        }
        if self.active.is_some() || self.session.phase() != JczPhase::Ready {
            return Err("The JCZ board must be idle before moving the Z axis.".into());
        }
        let z_axis = self.settings.z_axis;
        if !z_axis.enabled {
            return Err("Galvo motorized Z-axis is not enabled on this profile.".into());
        }
        z_axis.validate().map_err(|e| e.to_string())?;
        if !delta_mm.is_finite() || delta_mm == 0.0 {
            return Err("Z-axis move distance must be a non-zero finite number.".into());
        }
        self.require_known_z()?;
        let next_offset = self.z_offset_mm + delta_mm;
        if delta_mm.abs() > z_axis.max_travel_mm + 1e-9
            || next_offset.abs() > z_axis.max_travel_mm + 1e-9
        {
            return Err(format!(
                "Requested Z move ({delta_mm:+.2} mm, target {next_offset:+.2} mm) exceeds the maximum travel limit of {:.1} mm.",
                z_axis.max_travel_mm
            ));
        }
        self.check_manual_axis_stop(false)?;
        if cancelled() {
            return Err("Z-axis move was interrupted by Stop.".into());
        }
        let sign = if z_axis.reverse { -1.0 } else { 1.0 };
        let steps = (delta_mm * z_axis.steps_per_mm * sign).round() as i64;
        if !self.start_z_step(steps)? {
            return Ok(self.z_offset_mm);
        }
        loop {
            if cancelled() {
                self.stop_outputs()?;
                return Err("Z-axis move was interrupted by Stop.".into());
            }
            self.check_manual_axis_stop(true)?;
            if self.advance_z_step()? {
                return Ok(self.z_offset_mm);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Turn the JCZ extra-axis rotary motor while the session is idle,
    /// interruptible by `cancelled`. Returns `Ok(true)` on completion and
    /// `Ok(false)` if interrupted by Stop.
    pub fn turn_rotary(
        &mut self,
        steps: i64,
        steps_per_rotation: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        if !self.connected {
            return Err("Not connected".into());
        }
        if self.active.is_some() || self.session.phase() != JczPhase::Ready {
            return Err("The JCZ board must be idle before turning the rotary.".into());
        }
        self.check_manual_axis_stop(false)?;
        if cancelled() {
            return Ok(false);
        }
        if !self
            .session
            .start_rotary_turn(steps, steps_per_rotation)
            .map_err(|e| e.to_string())?
        {
            return Ok(true);
        }
        loop {
            if cancelled() {
                self.stop_outputs()?;
                return Ok(false);
            }
            self.check_manual_axis_stop(true)?;
            if self
                .session
                .advance_rotary_turn()
                .map_err(|e| e.to_string())?
            {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn stop_outputs(&mut self) -> Result<(), String> {
        let outcome = self.session.stop();
        self.active = None;
        self.output_port_mask = self.session.inactive_port();
        match outcome {
            JczStopOutcome::Stopped | JczStopOutcome::NothingToStop => Ok(()),
            JczStopOutcome::OutputMayBeActive => Err(format!(
                "{OUTPUT_MAY_BE_ACTIVE} The board did not confirm the stop. The laser may still be active. Use the machine's own stop, then reconnect."
            )),
        }
    }

    pub fn emergency_stop(&mut self) -> Result<(), String> {
        if !self.connected {
            return Ok(());
        }
        self.stop_outputs()
    }

    pub fn disconnect(&mut self) -> Result<(), String> {
        let result = self.emergency_stop();
        self.connected = false;
        result
    }
}

impl Drop for JczRuntimeSession {
    fn drop(&mut self) {
        if self.connected && self.active.is_some() {
            let _ = self.stop_outputs();
            self.connected = false;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JczRotaryPhase {
    MarkingStrip,
    TurningBeforeStrip,
    ReturningToOrigin,
}

struct JczRotaryState {
    remaining: VecDeque<JczBuiltRotaryStrip>,
    steps_per_rotation: f64,
    total_turned: i64,
    phase: JczRotaryPhase,
    paused_during_turn: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JczZPhase {
    MarkingStretch,
    SteppingBeforeStretch,
    ReturningToOrigin,
}

struct JczZState {
    remaining: VecDeque<JczBuiltZStretch>,
    total_moved_steps: i64,
    phase: JczZPhase,
    paused_during_move: bool,
}

pub struct JczRuntimeJob {
    state: JobState,
    kind: JczJobKind,
    started_at: Instant,
    paused_at: Option<Instant>,
    paused_duration: Duration,
    steps_done: usize,
    steps_total: usize,
    packets_sent: usize,
    packets_total: usize,
    pass_starts: Vec<(usize, DepthPassProgress)>,
    estimated_secs: f64,
    error_message: Option<String>,
    rotary: Option<JczRotaryState>,
    z_state: Option<JczZState>,
}

impl JczRuntimeJob {
    pub fn tick(&mut self, session: &mut JczRuntimeSession) -> JobProgress {
        if !matches!(self.state, JobState::Running | JobState::Paused) {
            return self.progress();
        }
        if session.active.is_none() && session.session.phase() == JczPhase::Ready {
            // Emergency Stop reached the board through the session and the
            // board confirmed it. Discard any remaining rotary/Z stretches and do
            // NOT return to origin.
            self.rotary = None;
            self.z_state = None;
            self.state = JobState::Cancelled;
            return self.progress();
        }
        if let Some(phase) = self.z_state.as_ref().map(|z| z.phase)
            && phase != JczZPhase::MarkingStretch
        {
            match session.advance_z_step() {
                Ok(false) => return self.progress(),
                Ok(true) => {
                    let Some(z_state) = self.z_state.as_mut() else {
                        return self.progress();
                    };
                    if z_state.phase == JczZPhase::ReturningToOrigin {
                        self.z_state = None;
                        self.state = JobState::Completed;
                        session.active = None;
                        return self.progress();
                    }
                    if z_state.paused_during_move {
                        return self.progress();
                    }
                    if let Some(next) = z_state.remaining.pop_front() {
                        if let Err(error) = session.session.start(next.job) {
                            self.z_state = None;
                            self.fail(session, error.to_string());
                            return self.progress();
                        }
                        self.packets_sent = 0;
                        self.pass_starts = next.pass_starts;
                        z_state.phase = JczZPhase::MarkingStretch;
                    } else {
                        self.z_state = None;
                        self.state = JobState::Completed;
                        session.active = None;
                    }
                    return self.progress();
                }
                Err(error) => {
                    self.z_state = None;
                    self.fail(session, error.to_string());
                    return self.progress();
                }
            }
        }
        if let Some(phase) = self.rotary.as_ref().map(|r| r.phase)
            && phase != JczRotaryPhase::MarkingStrip
        {
            match session.session.advance_rotary_turn() {
                Ok(false) => return self.progress(),
                Ok(true) => {
                    let Some(rotary) = self.rotary.as_mut() else {
                        return self.progress();
                    };
                    if rotary.phase == JczRotaryPhase::ReturningToOrigin {
                        self.rotary = None;
                        self.state = JobState::Completed;
                        session.active = None;
                        return self.progress();
                    }
                    if rotary.paused_during_turn {
                        // Hold between strips until the operator resumes.
                        return self.progress();
                    }
                    if let Some(next) = rotary.remaining.pop_front() {
                        if let Err(error) = session.session.start(next.job) {
                            self.fail(session, error.to_string());
                            return self.progress();
                        }
                        rotary.phase = JczRotaryPhase::MarkingStrip;
                    } else {
                        self.rotary = None;
                        self.state = JobState::Completed;
                        session.active = None;
                    }
                    return self.progress();
                }
                Err(error) => {
                    self.rotary = None;
                    self.fail(session, error.to_string());
                    return self.progress();
                }
            }
        }
        match session.session.advance() {
            Ok(progress) => {
                if progress.steps_total > 0 {
                    self.steps_done = progress.steps_done;
                    self.steps_total = progress.steps_total;
                }
                if progress.packets_total > 0 {
                    // Never step back: the pass shown must not either.
                    self.packets_sent = self.packets_sent.max(progress.packets_sent);
                    self.packets_total = progress.packets_total;
                }
                if progress.completed {
                    if let Some(rotary) = self.rotary.as_mut() {
                        if let Some(next) = rotary.remaining.front() {
                            let turn = next.turn;
                            let spr = rotary.steps_per_rotation;
                            if turn != 0 {
                                match session.session.start_rotary_turn(turn, spr) {
                                    Ok(_) => {
                                        rotary.total_turned =
                                            rotary.total_turned.saturating_add(turn);
                                        rotary.phase = JczRotaryPhase::TurningBeforeStrip;
                                    }
                                    Err(error) => {
                                        self.rotary = None;
                                        self.fail(session, error.to_string());
                                    }
                                }
                            } else if let Some(next) = rotary.remaining.pop_front()
                                && let Err(error) = session.session.start(next.job)
                            {
                                self.rotary = None;
                                self.fail(session, error.to_string());
                            }
                        } else if rotary.total_turned != 0 {
                            let back = -rotary.total_turned;
                            let spr = rotary.steps_per_rotation;
                            match session.session.start_rotary_turn(back, spr) {
                                Ok(_) => {
                                    rotary.total_turned = 0;
                                    rotary.phase = JczRotaryPhase::ReturningToOrigin;
                                }
                                Err(error) => {
                                    self.rotary = None;
                                    self.fail(session, error.to_string());
                                }
                            }
                        } else {
                            self.rotary = None;
                            self.packets_sent = self.packets_total;
                            self.steps_done = self.steps_total;
                            self.state = JobState::Completed;
                            session.active = None;
                        }
                    } else if let Some(z_state) = self.z_state.as_mut() {
                        if let Some(next) = z_state.remaining.front() {
                            let delta = next.z_delta_steps;
                            if delta != 0 {
                                match session.start_z_step(delta) {
                                    Ok(_) => {
                                        z_state.total_moved_steps =
                                            z_state.total_moved_steps.saturating_add(delta);
                                        z_state.phase = JczZPhase::SteppingBeforeStretch;
                                    }
                                    Err(error) => {
                                        self.z_state = None;
                                        self.fail(session, error.to_string());
                                    }
                                }
                            } else if let Some(next) = z_state.remaining.pop_front() {
                                self.packets_sent = 0;
                                self.pass_starts = next.pass_starts;
                                if let Err(error) = session.session.start(next.job) {
                                    self.z_state = None;
                                    self.fail(session, error.to_string());
                                }
                            }
                        } else if z_state.total_moved_steps != 0 {
                            let back = -z_state.total_moved_steps;
                            match session.start_z_step(back) {
                                Ok(_) => {
                                    z_state.total_moved_steps = 0;
                                    z_state.phase = JczZPhase::ReturningToOrigin;
                                }
                                Err(error) => {
                                    self.z_state = None;
                                    self.fail(session, error.to_string());
                                }
                            }
                        } else {
                            self.z_state = None;
                            self.packets_sent = self.packets_total;
                            self.steps_done = self.steps_total;
                            self.state = JobState::Completed;
                            session.active = None;
                        }
                    } else {
                        self.packets_sent = self.packets_total;
                        self.steps_done = self.steps_total;
                        self.state = JobState::Completed;
                        session.active = None;
                    }
                } else {
                    match progress.phase {
                        JczPhase::Running => self.state = JobState::Running,
                        JczPhase::Paused => self.state = JobState::Paused,
                        phase => self.fail(session, format!("the session entered {phase:?}")),
                    }
                }
            }
            Err(error) => {
                self.rotary = None;
                self.z_state = None;
                self.fail(session, error.to_string());
            }
        }
        self.progress()
    }

    fn fail(&mut self, session: &mut JczRuntimeSession, detail: String) {
        session.active = None;
        self.state = JobState::Failed;
        self.error_message = Some(format!(
            "{OUTPUT_MAY_BE_ACTIVE} The galvo job failed: {detail}. The laser may still be active. Use the machine's own stop, then reconnect."
        ));
    }

    pub fn pause(&mut self, session: &mut JczRuntimeSession) -> Result<JobProgress, String> {
        if let Some(rotary) = self.rotary.as_mut()
            && rotary.phase != JczRotaryPhase::MarkingStrip
        {
            rotary.paused_during_turn = true;
            self.paused_at.get_or_insert_with(Instant::now);
            self.state = JobState::Paused;
            return Ok(self.progress());
        }
        if let Some(z_state) = self.z_state.as_mut()
            && z_state.phase != JczZPhase::MarkingStretch
        {
            z_state.paused_during_move = true;
            self.paused_at.get_or_insert_with(Instant::now);
            self.state = JobState::Paused;
            return Ok(self.progress());
        }
        session.session.pause().map_err(|error| error.to_string())?;
        self.paused_at.get_or_insert_with(Instant::now);
        self.state = JobState::Paused;
        Ok(self.progress())
    }

    pub fn resume(&mut self, session: &mut JczRuntimeSession) -> Result<JobProgress, String> {
        if let Some(rotary) = self.rotary.as_mut()
            && rotary.paused_during_turn
        {
            rotary.paused_during_turn = false;
            if let Some(paused_at) = self.paused_at.take() {
                self.paused_duration += paused_at.elapsed();
            }
            self.state = JobState::Running;
            return Ok(self.progress());
        }
        if let Some(z_state) = self.z_state.as_mut()
            && z_state.paused_during_move
        {
            z_state.paused_during_move = false;
            if let Some(paused_at) = self.paused_at.take() {
                self.paused_duration += paused_at.elapsed();
            }
            self.state = JobState::Running;
            return Ok(self.progress());
        }
        session
            .session
            .resume()
            .map_err(|error| error.to_string())?;
        if let Some(paused_at) = self.paused_at.take() {
            self.paused_duration += paused_at.elapsed();
        }
        self.state = JobState::Running;
        Ok(self.progress())
    }

    pub fn cancel(&mut self, session: &mut JczRuntimeSession) -> Result<JobProgress, String> {
        // Never return to origin or start remaining strips/stretches after Stop.
        self.rotary = None;
        self.z_state = None;
        let result = session.stop_outputs();
        self.state = if result.is_ok() {
            JobState::Cancelled
        } else {
            JobState::Failed
        };
        result?;
        Ok(self.progress())
    }

    pub const fn is_frame(&self) -> bool {
        matches!(self.kind, JczJobKind::Frame)
    }

    pub fn progress(&self) -> JobProgress {
        let elapsed = self.active_elapsed_secs();
        JobProgress {
            state: self.state,
            total_lines: self.steps_total,
            queued_lines: self.steps_total.saturating_sub(self.steps_done),
            sent_lines: self.steps_done,
            acknowledged_lines: self.steps_done,
            elapsed_secs: elapsed,
            estimated_remaining_secs: if matches!(self.state, JobState::Running | JobState::Paused)
            {
                (self.estimated_secs - elapsed).max(0.0)
            } else {
                0.0
            },
            buffer_fill_bytes: 0,
            error_message: self.error_message.clone(),
            buckets: Vec::new(),
            continuous_frame: None,
            grbl_pause: None,
            depth_pass: self.depth_pass(),
            planned_laser_source: None,
            resent_line_batches: 0,
            part: None,
        }
    }

    /// The last depth pass whose first packet has been reached. Packets are
    /// counted, not strokes, so outlines before or after a sliced image do
    /// not shift the number.
    fn depth_pass(&self) -> Option<DepthPassProgress> {
        self.pass_starts
            .iter()
            .take_while(|(packet, _)| *packet <= self.packets_sent)
            .last()
            .map(|(_, pass)| *pass)
    }

    fn active_elapsed_secs(&self) -> f64 {
        let current_pause = self
            .paused_at
            .map(|paused_at| paused_at.elapsed())
            .unwrap_or(Duration::ZERO);
        self.started_at
            .elapsed()
            .saturating_sub(self.paused_duration + current_pause)
            .as_secs_f64()
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::io;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use beambench_galvo::jcz::{JczUsbDeviceInfo, JczUsbIo, VirtualLmcBoard};

    /// A virtual board the test can still inspect after the session owns it.
    #[derive(Clone)]
    pub(crate) struct SharedBoard(pub Arc<Mutex<VirtualLmcBoard>>);

    impl SharedBoard {
        pub(crate) fn new() -> Self {
            Self(Arc::new(Mutex::new(VirtualLmcBoard::new())))
        }

        pub(crate) fn with<T>(&self, read: impl FnOnce(&mut VirtualLmcBoard) -> T) -> T {
            read(&mut self.0.lock().unwrap())
        }
    }

    impl JczUsbIo for SharedBoard {
        fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<()> {
            self.0.lock().unwrap().write(data, timeout)
        }

        fn read_reply(&mut self, timeout: Duration) -> io::Result<[u8; 8]> {
            self.0.lock().unwrap().read_reply(timeout)
        }
    }

    pub(crate) fn virtual_device() -> JczUsbDeviceInfo {
        JczUsbDeviceInfo {
            bus_id: "virtual".to_string(),
            device_address: 1,
            port_numbers: vec![1, 4],
            vendor_id: beambench_galvo::jcz::protocol::USB_VENDOR_ID,
            product_id: beambench_galvo::jcz::protocol::USB_PRODUCT_ID,
            manufacturer: Some("Virtual".to_string()),
            product: Some("Virtual LMC board".to_string()),
            needs_firmware: false,
            driver: None,
            windows_driver_compatible: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_core::galvo::GalvoSource;
    use beambench_core::layer::{Layer, OperationType};
    use beambench_galvo::jcz::protocol::{SingleCommand, fiber_current};
    use beambench_planner::PlanSegment;

    use super::test_support::{SharedBoard, virtual_device};
    use super::*;

    fn settings() -> GalvoProfileSettings {
        GalvoProfileSettings {
            field_width_mm: 100.0,
            field_height_mm: 100.0,
            sources: vec![GalvoSource::default()],
            ..GalvoProfileSettings::default()
        }
    }

    fn plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: uuid::Uuid::nil(),
            project_id: uuid::Uuid::nil(),
            revision_hash: "jcz-runtime".to_owned(),
            created_at: chrono::DateTime::UNIX_EPOCH,
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments,
            layer_order: Vec::new(),
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        }
    }

    fn project_of(layer: &Layer) -> Project {
        let mut project = Project::new("Test");
        project.layers = vec![layer.clone()];
        project
    }

    fn frame_plan() -> ExecutionPlan {
        plan(vec![PlanSegment::Frame {
            path: [
                (25.0, 25.0),
                (75.0, 25.0),
                (75.0, 75.0),
                (25.0, 75.0),
                (25.0, 25.0),
            ]
            .iter()
            .map(|(x, y)| Point2D::new(*x, *y))
            .collect(),
            power_percent: 0.0,
            speed_mm_min: 6000.0,
        }])
    }

    fn mark_plan(layer: &Layer, power_percent: f64) -> ExecutionPlan {
        plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(25.0, 25.0), Point2D::new(75.0, 25.0)],
            closed: false,
            power_percent,
            speed_mm_min: 60_000.0,
            layer_id: layer.id.to_string(),
            cut_entry_id: layer.primary_entry().id.to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }])
    }

    fn connect(board: &SharedBoard) -> JczRuntimeSession {
        JczIdentifiedBoard::identify(board.clone(), virtual_device(), settings())
            .unwrap()
            .into_session(true, None)
            .unwrap()
    }

    fn run_to_end(session: &mut JczRuntimeSession, job: &mut JczRuntimeJob) -> JobProgress {
        for _ in 0..10_000 {
            let progress = job.tick(session);
            if progress.state != JobState::Running {
                return progress;
            }
        }
        panic!("the job did not finish");
    }

    #[test]
    fn identifying_a_board_sends_only_the_two_identity_questions() {
        let board = SharedBoard::new();
        let identified =
            JczIdentifiedBoard::identify(board.clone(), virtual_device(), settings()).unwrap();
        assert_eq!(
            identified.board_key_source(),
            JczBoardKeySource::BoardSerial
        );
        let singles = board.with(|board| {
            board
                .singles()
                .iter()
                .map(|(command, _)| *command)
                .collect::<Vec<_>>()
        });
        assert_eq!(
            singles,
            vec![SingleCommand::GetSerialNo, SingleCommand::GetVersion]
        );
    }

    #[test]
    fn a_board_whose_notice_was_not_accepted_is_never_initialized() {
        let board = SharedBoard::new();
        let identified =
            JczIdentifiedBoard::identify(board.clone(), virtual_device(), settings()).unwrap();
        let error = identified.into_session(false, None).err().unwrap();
        assert!(
            error.contains(FIRST_USE_ACKNOWLEDGEMENT_REQUIRED),
            "{error}"
        );
        // Still nothing but the identity questions.
        assert_eq!(board.with(|board| board.singles().len()), 2);
    }

    #[test]
    fn the_board_key_follows_the_board_not_the_usb_port() {
        let identity = JczIdentity {
            serial: [0x1111, 0x2222, 0x3333, 0x0020],
            version: [0, 0, 0, 0],
        };
        let mut moved = virtual_device();
        moved.port_numbers = vec![7];
        moved.device_address = 9;
        let (key, source) = jcz_board_key(&identity, &virtual_device());
        assert_eq!(source, JczBoardKeySource::BoardSerial);
        assert_eq!(key, jcz_board_key(&identity, &moved).0);

        // The status word changes all the time and must not change the key.
        let busy = JczIdentity {
            serial: [0x1111, 0x2222, 0x3333, 0x0004],
            ..identity
        };
        assert_eq!(key, jcz_board_key(&busy, &virtual_device()).0);

        let other = JczIdentity {
            serial: [0x1111, 0x2222, 0x3334, 0x0020],
            ..identity
        };
        assert_ne!(key, jcz_board_key(&other, &virtual_device()).0);

        // The readable serial number is not in the key.
        assert!(!key.contains("1111"));
        assert!(!key.contains("2222"));
    }

    #[test]
    fn a_board_without_a_serial_number_is_keyed_on_its_usb_port() {
        let identity = JczIdentity {
            serial: [0, 0, 0, 0x0020],
            version: [0, 0, 0, 0],
        };
        let (key, source) = jcz_board_key(&identity, &virtual_device());
        assert_eq!(source, JczBoardKeySource::UsbPort);
        let mut moved = virtual_device();
        moved.port_numbers = vec![7];
        assert_ne!(key, jcz_board_key(&identity, &moved).0);
        // The USB address changes on every reconnect and must not matter.
        let mut readdressed = virtual_device();
        readdressed.device_address = 42;
        assert_eq!(key, jcz_board_key(&identity, &readdressed).0);
    }

    /// One pass of a sliced depth stack: 600 hatch lines across the field.
    fn depth_pass_segment(layer: &Layer, pass: u32, total: u32, cleanup: bool) -> PlanSegment {
        use beambench_planner::{
            DepthPassTag, DirectionMode, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
        };
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines: (0..600)
                .map(|row| Scanline {
                    y_mm: 20.0 + f64::from(row) * 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 30.0,
                        end_x_mm: 40.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                })
                .collect(),
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Unidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 120_000.0,
            layer_id: layer.id.to_string(),
            cut_entry_id: layer.primary_entry().id.to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::default(),
            power_max_percent: 8.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: Some(DepthPassTag {
                round: None,
                stack: 0,
                pass,
                total,
                cleanup,
            }),
        }
    }

    /// Every pass the job reports from start to end, without repeats.
    fn reported_passes(
        session: &mut JczRuntimeSession,
        job: &mut JczRuntimeJob,
    ) -> Vec<beambench_common::DepthPassProgress> {
        let mut seen = Vec::new();
        for _ in 0..10_000 {
            let progress = job.tick(session);
            if let Some(pass) = progress.depth_pass
                && seen.last() != Some(&pass)
            {
                seen.push(pass);
            }
            if progress.state != JobState::Running {
                assert_eq!(progress.state, JobState::Completed);
                return seen;
            }
        }
        panic!("the job did not finish");
    }

    #[test]
    fn a_curve_runs_without_corner_pauses_or_a_setting_change_while_the_laser_is_on() {
        use beambench_galvo::jcz::{list::decode_packet, protocol::ListCommand};
        let layer = Layer::new("Line", OperationType::Line);
        let run = |points: Vec<Point2D>| {
            let board = SharedBoard::new();
            let session = connect(&board);
            let mut job_plan = mark_plan(&layer, 20.0);
            let PlanSegment::Vector {
                polyline, closed, ..
            } = &mut job_plan.segments[0]
            else {
                unreachable!()
            };
            (*polyline, *closed) = (points, true);
            let built =
                build_jcz_mark_job(&session.job_inputs(), &job_plan, &project_of(&layer), None)
                    .unwrap();
            // The pause each mark is sent with, in the order of the marks.
            let mut pause = 0;
            let mut pauses = Vec::new();
            let mut changed_while_on = false;
            for (opcode, words) in built.job.packets.iter().flat_map(|p| decode_packet(p)) {
                if opcode == ListCommand::PolygonDelay as u16 {
                    pause = words[0];
                    changed_while_on |= !pauses.is_empty();
                } else if opcode == ListCommand::MarkTo as u16 {
                    pauses.push(pause);
                }
            }
            (pauses, changed_while_on)
        };
        let ring = (0..48)
            .map(|i| {
                let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / 48.0).sin_cos();
                Point2D::new(50.0 + 5.0 * cos, 50.0 + 5.0 * sin)
            })
            .collect();
        assert_eq!(run(ring), (vec![0; 48], false));
        let square = [(40.0, 40.0), (60.0, 40.0), (60.0, 60.0), (40.0, 60.0)];
        let (pauses, changed) = run(square.map(|(x, y)| Point2D::new(x, y)).to_vec());
        assert!(pauses.len() == 4 && pauses.iter().all(|&pause| pause > 0));
        assert!(!changed);
    }

    #[test]
    fn a_job_with_waits_sends_them_runs_to_the_end_and_counts_them_in_its_time() {
        let layer = Layer::new("Depth", OperationType::Image);
        let build = |before_s: f64, after_s: f64| {
            let board = SharedBoard::new();
            let session = connect(&board);
            let mut first = depth_pass_segment(&layer, 1, 2, false);
            let mut second = depth_pass_segment(&layer, 2, 2, false);
            first.wait_mut().unwrap().before_s = before_s;
            second.wait_mut().unwrap().after_s = after_s;
            let built = build_jcz_mark_job(
                &session.job_inputs(),
                &plan(vec![first, second]),
                &project_of(&layer),
                None,
            )
            .unwrap();
            (board, session, built)
        };
        let delay_units = |job: &beambench_galvo::jcz::list::JczJob| -> u64 {
            job.packets
                .iter()
                .map(|packet| beambench_galvo::jcz::list::packet_delay(packet).as_micros() as u64)
                .sum()
        };
        let (_, _, plain) = build(0.0, 0.0);
        let (_board, mut session, waiting) = build(1.5, 2.0);
        // Left at zero, the packets are byte for byte what they were.
        let (_, _, zero) = build(0.0, 0.0);
        assert_eq!(zero.job.packets, plain.job.packets);
        assert_eq!(
            delay_units(&waiting.job) - delay_units(&plain.job),
            3_500_000
        );
        let extra = waiting.estimated_secs - plain.estimated_secs;
        assert!((extra - 3.5).abs() < 1e-6, "{extra}");
        // The pass is reported only once the wait before it has been sent.
        assert!(waiting.pass_starts[0].0 >= plain.pass_starts[0].0);
        let mut job = session.start_job(waiting).unwrap();
        let passes: Vec<u32> = reported_passes(&mut session, &mut job)
            .iter()
            .map(|progress| progress.pass)
            .collect();
        assert_eq!(passes, [1, 2]);
    }

    #[test]
    fn a_repeated_depth_layer_reports_the_round_and_the_pass_within_it() {
        use beambench_common::DepthRound;
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let layer = Layer::new("Depth", OperationType::Image);
        let mut segments = Vec::new();
        for round in 1..=3 {
            for pass in 1..=2 {
                let mut segment = depth_pass_segment(&layer, pass, 2, false);
                if let PlanSegment::Raster {
                    depth_pass: Some(tag),
                    ..
                } = &mut segment
                {
                    tag.round = Some(DepthRound { round, of: 3 });
                }
                segments.push(segment);
            }
        }
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &plan(segments),
            &project_of(&layer),
            None,
        )
        .unwrap();
        let mut job = session.start_job(built).unwrap();
        let reported: Vec<(u32, u32)> = reported_passes(&mut session, &mut job)
            .iter()
            .map(|progress| {
                let round = progress.round.unwrap();
                assert_eq!((round.of, progress.total), (3, 2));
                (round.round, progress.pass)
            })
            .collect();
        assert_eq!(reported, [(1, 1), (1, 2), (2, 1), (2, 2), (3, 1), (3, 2)]);
    }

    #[test]
    fn a_depth_job_reports_its_pass_and_never_goes_backwards() {
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let layer = Layer::new("Depth", OperationType::Image);
        let mut segments = Vec::new();
        for pass in 1..=6 {
            segments.push(depth_pass_segment(&layer, pass, 6, false));
            if pass % 2 == 0 {
                segments.push(depth_pass_segment(&layer, pass, 6, true));
            }
        }
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &plan(segments),
            &project_of(&layer),
            None,
        )
        .unwrap();
        let mut job = session.start_job(built).unwrap();
        assert_eq!(
            job.progress().depth_pass,
            Some(beambench_common::DepthPassProgress {
                round: None,
                pass: 1,
                total: 6
            })
        );
        let passes: Vec<u32> = reported_passes(&mut session, &mut job)
            .iter()
            .map(|progress| {
                assert_eq!(progress.total, 6);
                progress.pass
            })
            .collect();
        assert_eq!(passes, [1, 2, 3, 4, 5, 6]);
        assert_eq!(job.progress().depth_pass.map(|p| p.pass), Some(6));
    }

    #[test]
    fn a_depth_pass_is_not_reported_while_an_earlier_outline_is_still_being_sent() {
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let outline = Layer::new("Outline", OperationType::Line);
        let depth = Layer::new("Depth", OperationType::Image);
        // One long curve is a single stroke of 20,000 commands. The two
        // passes after it are 1,200 short strokes.
        let curve = (0..20_000)
            .map(|step| {
                let angle = f64::from(step) * 0.001;
                Point2D::new(50.0 + 20.0 * angle.cos(), 50.0 + 20.0 * angle.sin())
            })
            .collect();
        let segments = vec![
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: curve,
                closed: false,
                power_percent: 10.0,
                speed_mm_min: 60_000.0,
                layer_id: outline.id.to_string(),
                cut_entry_id: outline.primary_entry().id.to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
            depth_pass_segment(&depth, 1, 2, false),
            depth_pass_segment(&depth, 2, 2, false),
        ];
        let mut project = project_of(&outline);
        project.layers.push(depth.clone());
        let built =
            build_jcz_mark_job(&session.job_inputs(), &plan(segments), &project, None).unwrap();
        let mut job = session.start_job(built).unwrap();
        assert_eq!(job.progress().depth_pass, None);
        let mut first = None;
        for _ in 0..10_000 {
            let progress = job.tick(&mut session);
            if let Some(pass) = progress.depth_pass {
                first = Some(pass.pass);
                break;
            }
            assert_eq!(progress.state, JobState::Running);
        }
        assert_eq!(first, Some(1));
        let commands_sent = job.packets_sent * beambench_galvo::jcz::protocol::COMMANDS_PER_PACKET;
        assert!(
            commands_sent >= 19_000,
            "pass 1 was shown after {commands_sent} commands, while the outline was still running"
        );
        let passes: Vec<u32> = reported_passes(&mut session, &mut job)
            .iter()
            .map(|progress| progress.pass)
            .collect();
        assert_eq!(passes, [1, 2]);
    }

    #[test]
    fn a_job_started_at_a_later_pass_reports_from_that_pass() {
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let layer = Layer::new("Depth", OperationType::Image);
        let segments = (4..=6)
            .map(|pass| depth_pass_segment(&layer, pass, 6, false))
            .collect();
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &plan(segments),
            &project_of(&layer),
            None,
        )
        .unwrap();
        let mut job = session.start_job(built).unwrap();
        let passes: Vec<u32> = reported_passes(&mut session, &mut job)
            .iter()
            .map(|progress| progress.pass)
            .collect();
        assert_eq!(passes, [4, 5, 6]);
    }

    #[test]
    fn a_plain_job_reports_no_pass() {
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let layer = Layer::new("Outline", OperationType::Line);
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &mark_plan(&layer, 10.0),
            &project_of(&layer),
            None,
        )
        .unwrap();
        assert!(built.pass_starts.is_empty());
        let mut job = session.start_job(built).unwrap();
        assert!(reported_passes(&mut session, &mut job).is_empty());

        let built = build_jcz_frame_job(&session.job_inputs(), &frame_plan(), None).unwrap();
        let mut job = session.start_job(built).unwrap();
        assert!(job.progress().depth_pass.is_none());
        run_to_end(&mut session, &mut job);
        assert!(job.progress().depth_pass.is_none());
    }

    #[test]
    fn the_first_mark_starts_at_once_and_at_the_power_the_layer_asks_for() {
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let layer = Layer::new("Outline", OperationType::Line);
        // No frame and no Stop came first, and nothing limits the power.
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &mark_plan(&layer, 80.0),
            &project_of(&layer),
            None,
        )
        .unwrap();
        let mut job = session.start_job(built).unwrap();
        assert_eq!(
            run_to_end(&mut session, &mut job).state,
            JobState::Completed
        );
        let marks = board.with(|board| board.marks().to_vec());
        assert!(!marks.is_empty());
        assert!(
            marks
                .iter()
                .all(|mark| mark.current == Some(fiber_current(80.0)))
        );
        assert!(board.with(|board| board.is_dark()));
    }

    #[test]
    fn a_traced_frame_of_several_shapes_runs_dark_and_stays_a_frame() {
        use beambench_core::object::{ObjectData, ShapeKind};
        let shape = |x: f64, kind| {
            beambench_core::ProjectObject::new(
                "Shape",
                beambench_core::LayerId::new(),
                Bounds::new(Point2D::new(x, 20.0), Point2D::new(x + 20.0, 40.0)),
                ObjectData::Shape {
                    kind,
                    width: 20.0,
                    height: 20.0,
                    corner_radius: 0.0,
                },
            )
        };
        let shapes = [
            shape(10.0, ShapeKind::Rectangle),
            shape(60.0, ShapeKind::Ellipse),
        ];
        let tour = crate::ops::planning::contour_loop(&shapes).unwrap();
        let traced = beambench_planner::build_hull_frame_plan(
            &tour,
            &Bounds::new(Point2D::new(10.0, 20.0), Point2D::new(80.0, 40.0)),
            0.0,
            6000.0,
        );
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let frame = build_jcz_frame_job(&session.job_inputs(), &traced, None).unwrap();
        assert_eq!(frame.job.kind, JczJobKind::Frame);
        let mut job = session.start_job(frame).unwrap();
        run_to_end(&mut session, &mut job);
        assert!(board.with(|board| board.is_dark()));
    }

    #[test]
    fn a_frame_plan_that_would_mark_is_refused() {
        let board = SharedBoard::new();
        let session = connect(&board);
        let layer = Layer::new("Outline", OperationType::Line);
        assert!(
            build_jcz_frame_job(&session.job_inputs(), &mark_plan(&layer, 20.0), None).is_err()
        );
    }

    #[test]
    fn an_unconfirmed_stop_says_the_laser_may_still_be_active() {
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let frame = build_jcz_frame_job(&session.job_inputs(), &frame_plan(), None).unwrap();
        let mut job = session.start_job(frame).unwrap();
        job.tick(&mut session);
        board.with(|board| board.unplug());
        let error = job.cancel(&mut session).unwrap_err();
        assert!(error.contains(OUTPUT_MAY_BE_ACTIVE), "{error}");
        assert_eq!(session.session_state(), SessionState::Error);
    }

    #[test]
    fn a_job_stopped_by_emergency_stop_ends_cancelled_without_a_false_alarm() {
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let frame = build_jcz_frame_job(&session.job_inputs(), &frame_plan(), None).unwrap();
        let mut job = session.start_job(frame).unwrap();
        job.tick(&mut session);
        // Emergency Stop goes through the session, not through the job.
        session.emergency_stop().unwrap();
        let progress = job.tick(&mut session);
        assert_eq!(progress.state, JobState::Cancelled);
        assert_eq!(progress.error_message, None);
        assert!(board.with(|board| board.is_dark()));
    }

    #[test]
    fn a_job_whose_stop_was_not_confirmed_reports_the_laser_may_be_active() {
        let board = SharedBoard::new();
        let mut session = connect(&board);
        let frame = build_jcz_frame_job(&session.job_inputs(), &frame_plan(), None).unwrap();
        let mut job = session.start_job(frame).unwrap();
        job.tick(&mut session);
        board.with(|board| board.unplug());
        assert!(session.emergency_stop().is_err());
        let progress = job.tick(&mut session);
        assert_eq!(progress.state, JobState::Failed);
        assert!(
            progress
                .error_message
                .unwrap()
                .contains(OUTPUT_MAY_BE_ACTIVE)
        );
    }

    #[test]
    fn cylinder_correction_bends_a_jcz_job_and_frame_and_adds_no_corner_pauses() {
        use beambench_core::galvo::{CylinderAxis, CylinderCorrection};
        let board = SharedBoard::new();
        let session = connect(&board);
        let inputs = session.job_inputs();
        let layer = Layer::new("Outline", OperationType::Line);
        // A line round the object, 30 mm from the centre line of the field.
        let mut plan = mark_plan(&layer, 10.0);
        if let PlanSegment::Vector { polyline, .. } = &mut plan.segments[0] {
            *polyline = vec![Point2D::new(25.0, 80.0), Point2D::new(75.0, 80.0)];
        }
        let warp = CylinderWarp::new(
            &CylinderCorrection {
                enabled: true,
                diameter_mm: 75.0,
                axis: CylinderAxis::X,
                concave: false,
            },
            250.0,
            Point2D::new(50.0, 50.0),
            50.0,
        )
        .unwrap();
        let project = project_of(&layer);
        let flat = build_jcz_mark_job(&inputs, &plan, &project, None).unwrap();
        // Off is byte for byte what it was.
        assert_eq!(
            build_jcz_mark_job(&inputs, &plan, &project, None)
                .unwrap()
                .job
                .packets,
            flat.job.packets
        );
        let bent = build_jcz_mark_job(&inputs, &plan, &project, Some(&warp)).unwrap();
        assert_ne!(bent.job.packets, flat.job.packets);
        // The bent line is a little shorter in the flat field, and the points
        // that bend it cost no corner pause, so the job is no slower.
        assert!(bent.estimated_secs < flat.estimated_secs);

        let framed = build_jcz_frame_job(&inputs, &frame_plan(), None).unwrap();
        let bent_frame = build_jcz_frame_job(&inputs, &frame_plan(), Some(&warp)).unwrap();
        assert_ne!(bent_frame.job.packets, framed.job.packets);
        assert_eq!(bent_frame.job.kind, JczJobKind::Frame);

        // Too wide for the object: refused with the plain reason.
        if let PlanSegment::Vector { polyline, .. } = &mut plan.segments[0] {
            *polyline = vec![Point2D::new(50.0, 50.0), Point2D::new(99.0, 50.0)];
        }
        let small = CylinderWarp::new(
            &CylinderCorrection {
                enabled: true,
                diameter_mm: 20.0,
                axis: CylinderAxis::X,
                concave: false,
            },
            250.0,
            Point2D::new(50.0, 50.0),
            50.0,
        )
        .unwrap();
        let error = build_jcz_mark_job(&inputs, &plan, &project, Some(&small)).unwrap_err();
        assert!(error.starts_with("[cylinder_out_of_reach] "), "{error}");
    }

    #[test]
    fn dropping_an_active_session_shuts_off_fiber_mo_and_port() {
        let board = SharedBoard::new();
        {
            let mut session = connect(&board);
            let layer = Layer::new("Mark", OperationType::Line);
            let built = build_jcz_mark_job(
                &session.job_inputs(),
                &mark_plan(&layer, 40.0),
                &project_of(&layer),
                None,
            )
            .unwrap();
            let mut job = session.start_job(built).unwrap();
            // Advance past ResetList, WritePort(1), and FiberSetMo(1).
            for _ in 0..3 {
                job.tick(&mut session);
            }
            assert!(board.with(|board| board.mo_open()));
        }
        // Dropping the session while a job is active stops execution, closes MO, and clears port.
        assert!(board.with(|board| board.is_dark()));
    }

    #[test]
    fn jcz_marks_quantized_grayscale_rasters_across_fiber_co2_and_uv() {
        use beambench_core::galvo::{GalvoSource, GalvoSourceKind};
        use beambench_planner::{
            DirectionMode, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
        };

        for kind in [
            GalvoSourceKind::Fiber,
            GalvoSourceKind::Co2,
            GalvoSourceKind::Uv,
        ] {
            let board = SharedBoard::new();
            let mut profile = settings();
            profile.sources[0] = GalvoSource {
                kind,
                frequency_khz_min: 1.0,
                frequency_khz_max: 200.0,
                default_frequency_khz: 30.0,
                ..GalvoSource::default()
            };
            let identified =
                JczIdentifiedBoard::identify(board.clone(), virtual_device(), profile).unwrap();
            let mut session = identified.into_session(true, None).unwrap();

            let layer = Layer::new("Photo", OperationType::Image);
            let plan = ExecutionPlan {
                id: uuid::Uuid::new_v4(),
                project_id: uuid::Uuid::new_v4(),
                revision_hash: "grayscale".to_owned(),
                created_at: chrono::Utc::now(),
                bounds: Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(60.0, 30.0)),
                total_distance_mm: 40.0,
                estimated_duration_secs: 0.1,
                segments: vec![PlanSegment::Raster {
                    wait: Default::default(),
                    scanlines: vec![Scanline {
                        y_mm: 25.0,
                        direction: ScanDirection::LeftToRight,
                        runs: vec![ScanRun {
                            start_x_mm: 20.0,
                            end_x_mm: 60.0,
                            power_values: vec![0, 64, 128, 192, 255],
                        }]
                        .into(),
                    }],
                    line_interval_mm: 0.1,
                    direction_mode: DirectionMode::Bidirectional,
                    power_mode: PowerMode::Grayscale,
                    speed_mm_min: 60_000.0,
                    layer_id: layer.id.to_string(),
                    cut_entry_id: layer.primary_entry().id.to_string(),
                    scan_angle_deg: 0.0,
                    scan_origin: Point2D::new(0.0, 0.0),
                    overscan_mm: 0.0,
                    outlines: Vec::new(),
                    scan_axis: ScanAxis::Horizontal,
                    power_max_percent: 80.0,
                    power_min_percent: 0.0,
                    dot_width_correction_mm: 0.0,
                    ramp_length_mm: 0.0,
                    x_pixel_mm: 0.0,
                    depth_pass: None,
                }],
                layer_order: Vec::new(),
                warnings: Vec::new(),
                failed_entries: Vec::new(),
            };

            let built = build_jcz_mark_job(&session.job_inputs(), &plan, &project_of(&layer), None)
                .unwrap();
            let mut job = session.start_job(built).unwrap();
            for _ in 0..10_000 {
                if job.tick(&mut session).state == JobState::Completed {
                    break;
                }
            }
            assert!(board.with(|b| b.is_dark()));
            let marks = board.with(|b| b.marks().to_vec());
            assert_eq!(marks.len(), 4, "4 nonzero tone spans for {kind:?}");
            match kind {
                GalvoSourceKind::Fiber => {
                    let currents: Vec<_> = marks.iter().map(|m| m.current.unwrap()).collect();
                    assert!(currents.windows(2).all(|w| w[0] < w[1]), "{currents:?}");
                }
                GalvoSourceKind::Co2 | GalvoSourceKind::Uv => {
                    let ratios: Vec<_> = marks.iter().map(|m| m.power_ratio.unwrap()).collect();
                    assert!(ratios.windows(2).all(|w| w[0] < w[1]), "{ratios:?}");
                }
                GalvoSourceKind::Diode => unreachable!(),
            }
        }
    }

    #[test]
    fn manual_axes_check_held_and_new_stops_while_the_monitor_cannot_poll() {
        let board = SharedBoard::new();
        let mut s = settings();
        s.z_axis.enabled = true;
        s.io.stop_input_bit = Some(2);
        s.io.stop_active_high = true;
        let mut session = JczIdentifiedBoard::identify(board.clone(), virtual_device(), s)
            .unwrap()
            .into_session(true, None)
            .unwrap();
        board.with(|b| b.set_input_port_bits(4));
        assert!(
            session
                .turn_rotary(100, 3200., &|| false)
                .unwrap_err()
                .contains("galvo_io_stop_active")
        );
        assert!(
            session
                .move_z_axis(1., &|| false)
                .unwrap_err()
                .contains("galvo_io_stop_active")
        );
        assert!(board.with(|b| b.axis_moves().is_empty()));
        board.with(|b| b.queue_input_port_changes([0, 4]));
        assert!(
            session
                .turn_rotary(100, 3200., &|| false)
                .unwrap_err()
                .contains("galvo_io_stop_active")
        );
        board.with(|b| b.queue_input_port_changes([0, 4]));
        assert!(
            session
                .move_z_axis(1., &|| false)
                .unwrap_err()
                .contains("galvo_io_stop_active")
        );
        assert!(session.require_known_z().is_err());
        assert!(board.with(|b| b.is_dark()));
    }

    #[test]
    fn manual_z_axis_jog_sends_enable_z_and_enforces_max_travel_fail_closed() {
        let board = SharedBoard::new();
        let mut s = settings();
        s.z_axis = GalvoZAxisConfig {
            enabled: true,
            steps_per_mm: 800.0,
            reverse: false,
            max_travel_mm: 5.0,
        };
        let mut session = JczIdentifiedBoard::identify(board.clone(), virtual_device(), s)
            .unwrap()
            .into_session(true, None)
            .unwrap();
        let init_enable_z = board.with(|b| b.single_count(SingleCommand::EnableZ));

        // Down 2 mm -> -1600 steps.
        let pos = session.move_z_axis(-2.0, &|| false).unwrap();
        assert!((pos - (-2.0)).abs() < 1e-9);
        assert_eq!(
            board.with(|b| b.single_count(SingleCommand::EnableZ)),
            init_enable_z + 1
        );
        assert_eq!(board.with(|b| b.axis_moves().to_vec()), vec![-1600]);

        // Down another 4 mm would reach -6 mm (> 5 mm limit) -> fail-closed refusal!
        let err = session.move_z_axis(-4.0, &|| false).unwrap_err();
        assert!(err.contains("5.0 mm"), "{err}");
        assert_eq!(board.with(|b| b.axis_moves().to_vec()), vec![-1600]);
        assert!((session.z_offset_mm() - (-2.0)).abs() < 1e-9);

        // Up 2 mm returns cleanly to 0 mm.
        let back = session.move_z_axis(2.0, &|| false).unwrap();
        assert!(back.abs() < 1e-9);
        assert_eq!(board.with(|b| b.axis_moves().to_vec()), vec![-1600, 0]);
    }

    #[test]
    fn automatic_focus_drop_z_stepping_steps_between_depth_passes_and_returns_on_completion() {
        let board = SharedBoard::new();
        let mut s = settings();
        s.z_axis = GalvoZAxisConfig {
            enabled: true,
            steps_per_mm: 1000.0,
            reverse: false,
            max_travel_mm: 10.0,
        };
        let mut session = JczIdentifiedBoard::identify(board.clone(), virtual_device(), s)
            .unwrap()
            .into_session(true, None)
            .unwrap();
        let mut layer = Layer::new("Depth", OperationType::Image);
        layer.primary_entry_mut().raster_settings = Some(beambench_core::RasterSettings {
            mode: beambench_common::RasterMode::DepthMap,
            depth_layers: 3,
            depth_focus_step_mm: 0.5,
            ..Default::default()
        });
        let segments = vec![
            depth_pass_segment(&layer, 1, 3, false),
            depth_pass_segment(&layer, 2, 3, false),
            depth_pass_segment(&layer, 3, 3, false),
        ];
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &plan(segments),
            &project_of(&layer),
            None,
        )
        .unwrap();
        assert!(built.z_plan.is_some());
        // Each drop fits, but returning in a single 12 mm move does not.
        session.z_offset_mm = 6.;
        let mut long_return = built.clone();
        for step in &mut long_return.z_plan.as_mut().unwrap().remaining {
            step.z_delta_steps = -6000;
        }
        assert!(session.start_job(long_return).is_err());
        session.z_offset_mm = -9.5;
        assert!(
            session
                .start_job(built.clone())
                .err()
                .unwrap()
                .contains("travel limit")
        );
        assert!(board.with(|b| b.axis_moves().is_empty()));
        session.z_offset_mm = 0.;
        let retry = built.clone();
        let mut job = session.start_job(built).unwrap();
        let done = run_to_end(&mut session, &mut job);
        assert_eq!(done.state, JobState::Completed);
        // Pass 1 at 0 mm, Pass 2 at -0.5 mm (-500), Pass 3 at -1.0 mm (-1000), return to 0!
        assert_eq!(
            board.with(|b| b.axis_moves().to_vec()),
            vec![-500, -1000, 0]
        );
        assert!(board.with(|b| b.is_dark()));
        assert_eq!(session.z_offset_mm(), 0.);
        let mut job = session.start_job(retry.clone()).unwrap();
        for _ in 0..1000 {
            job.tick(&mut session);
            if session.pending_z_mm.is_some() {
                break;
            }
        }
        assert!(session.pending_z_mm.is_some());
        job.cancel(&mut session).unwrap();
        assert!(session.start_job(retry).is_err());
        assert!(session.move_z_axis(0.1, &|| false).is_err());
    }

    #[test]
    fn focus_drop_exceeding_max_travel_mm_is_refused_fail_closed() {
        let board = SharedBoard::new();
        let mut s = settings();
        s.z_axis = GalvoZAxisConfig {
            enabled: true,
            steps_per_mm: 1000.0,
            reverse: false,
            max_travel_mm: 0.8,
        };
        let session = JczIdentifiedBoard::identify(board.clone(), virtual_device(), s)
            .unwrap()
            .into_session(true, None)
            .unwrap();
        let mut layer = Layer::new("Depth", OperationType::Image);
        layer.primary_entry_mut().raster_settings = Some(beambench_core::RasterSettings {
            mode: beambench_common::RasterMode::DepthMap,
            depth_layers: 3,
            depth_focus_step_mm: 0.5, // pass 3 asks for 1.0 mm > 0.8 mm
            ..Default::default()
        });
        let segments = vec![
            depth_pass_segment(&layer, 1, 3, false),
            depth_pass_segment(&layer, 2, 3, false),
            depth_pass_segment(&layer, 3, 3, false),
        ];
        let err = build_jcz_mark_job(
            &session.job_inputs(),
            &plan(segments),
            &project_of(&layer),
            None,
        )
        .unwrap_err();
        assert!(err.contains("0.8 mm"), "{err}");
    }
}
