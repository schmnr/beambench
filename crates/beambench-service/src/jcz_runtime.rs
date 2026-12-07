//! Service session for a JCZ LMC galvo board.
//!
//! The backend has only been run against the virtual board. It has never
//! been run on a physical machine. The first-use checks in this file exist
//! because of that:
//!
//! - nothing but two identity questions is sent until the user has accepted
//!   the first-use warning for this board;
//! - marking stays refused until the pointer has traced one frame and Stop
//!   has been used once while framing;
//! - job power is limited until one mark has completed.
//!
//! The record of those checks is kept per board in the settings file. This
//! session holds a copy and reports changes through
//! [`JczRuntimeSession::take_first_use_update`].

use std::collections::HashMap;
use std::time::{Duration, Instant};

use beambench_common::geometry::Point2D;
use beambench_common::{
    ControllerDriverId, ControllerEvidenceState, ControllerFamily, ControllerModel,
    ControllerProductTier, DepthPassProgress, DeviceCapabilities, JobProgress, JobState,
    MachineRunState, MachineStatus, PositiveControllerIdentity, SessionState,
};
use beambench_core::galvo::{GalvoFirstUseRecord, GalvoProfileSettings};
use beambench_core::layer::Layer;
use beambench_galvo::jcz::{
    JczCorrectionTable, JczIdentity, JczJob, JczJobKind, JczListConfig, JczPhase, JczSession,
    JczSessionConfig, JczSourceMode, JczStopOutcome, JczUsbDeviceInfo, JczUsbIo, build_jcz_job,
    build_jcz_job_with_marks,
};
use beambench_galvo::{
    FieldPoint, GalvoCompileConfig, compile_galvo_program, compile_galvo_program_with_pass_starts,
};
use beambench_planner::{ExecutionPlan, estimate_galvo_duration_secs, lower_plan_to_galvo};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Error codes the desktop turns into translated messages.
pub const FIRST_USE_ACKNOWLEDGEMENT_REQUIRED: &str = "[galvo_first_use_acknowledgement_required]";
pub const DRY_RUN_REQUIRED: &str = "[galvo_dry_run_required]";
pub const OUTPUT_MAY_BE_ACTIVE: &str = "[galvo_output_may_be_active]";

type RuntimeIo = Box<dyn JczUsbIo + Send>;

/// What the per-board first-use record is keyed on.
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

fn jcz_capabilities() -> DeviceCapabilities {
    DeviceCapabilities {
        can_pause_resume: true,
        can_frame: true,
        can_run_job: true,
        ..DeviceCapabilities::disabled()
    }
}

fn source_mode(settings: &GalvoProfileSettings) -> Result<JczSourceMode, String> {
    JczListConfig::from_profile(settings, FieldPoint::CENTRE)
        .map(|config| config.source)
        .map_err(|error| error.to_string())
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
        let source = source_mode(&settings)?;
        let session = JczSession::connect(Box::new(io) as RuntimeIo, JczSessionConfig::new(source))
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
    /// first-use warning has been accepted for this board.
    pub fn into_session(
        mut self,
        first_use: GalvoFirstUseRecord,
        correction: Option<&JczCorrectionTable>,
    ) -> Result<JczRuntimeSession, String> {
        if !first_use.acknowledged {
            return Err(format!(
                "{FIRST_USE_ACKNOWLEDGEMENT_REQUIRED} The first-use warning for this galvo board has not been accepted. Nothing was sent to the board beyond reading its identity."
            ));
        }
        self.session
            .initialize(correction)
            .map_err(|error| format!("{OUTPUT_MAY_BE_ACTIVE} Setting up the board failed: {error}. If the laser is active, use the machine's own stop."))?;
        Ok(JczRuntimeSession {
            session: self.session,
            device: self.device,
            settings: self.settings,
            board_key: self.board_key,
            board_key_source: self.board_key_source,
            first_use,
            first_use_changed: false,
            active: None,
            correction_loaded: correction.is_some(),
            connected: true,
        })
    }
}

/// What a job build needs from the session, read under the session lock so
/// the job can be built without it.
#[derive(Debug, Clone)]
pub struct JczJobInputs {
    pub settings: GalvoProfileSettings,
    pub start: FieldPoint,
    pub first_use: GalvoFirstUseRecord,
}

/// A job ready to hand to the session.
#[derive(Debug, Clone)]
pub struct JczBuiltJob {
    pub job: JczJob,
    /// The first-use record the job was built under.
    pub first_use: GalvoFirstUseRecord,
    /// The power limit that was applied, when it lowered any power value.
    pub power_cap_applied: Option<f64>,
    pub estimated_secs: f64,
    /// The packet in which each pass of a sliced depth engraving starts, in
    /// order. Empty for every other job.
    pub pass_starts: Vec<(usize, DepthPassProgress)>,
}

fn start_point(inputs: &JczJobInputs) -> Point2D {
    // Used only for the time estimate, so the field centre is close enough.
    Point2D::new(
        inputs.settings.field_width_mm / 2.0,
        inputs.settings.field_height_mm / 2.0,
    )
}

/// Build a marking job. Refused until the dry run is done for this board,
/// and limited in power until the board has completed one mark.
pub fn build_jcz_mark_job(
    inputs: &JczJobInputs,
    plan: &ExecutionPlan,
    layers: &[Layer],
) -> Result<JczBuiltJob, String> {
    if !inputs.first_use.dry_run_complete() {
        return Err(format!(
            "{DRY_RUN_REQUIRED} Before the first mark on this board, frame once with the pointer and press Stop once while framing."
        ));
    }
    let mut program = lower_plan_to_galvo(plan, layers, &inputs.settings)
        .map_err(|error| format!("The job cannot run on this galvo machine: {error}"))?;
    if !program.has_marks() {
        return Err("The job has nothing to mark".to_string());
    }
    let mut power_cap_applied = None;
    if let Some(cap) = inputs.first_use.power_cap_percent() {
        for params in &mut program.params {
            if params.power_percent > cap {
                params.power_percent = cap;
                power_cap_applied = Some(cap);
            }
        }
    }
    let estimated_secs =
        estimate_galvo_duration_secs(&program, &inputs.settings.timing, start_point(inputs));
    let passes: Vec<DepthPassProgress> = program
        .pass_markers
        .iter()
        .map(|marker| DepthPassProgress {
            pass: marker.pass,
            total: marker.total,
        })
        .collect();
    let (list, pass_commands) = compile_galvo_program_with_pass_starts(
        &program,
        &inputs.settings,
        &GalvoCompileConfig::default(),
    )
    .map_err(|error| format!("The job cannot run on this galvo machine: {error}"))?;
    // A many-pass job is large in every form. Let go of each one as soon as
    // the next exists.
    drop(program);
    let config = JczListConfig::from_profile(&inputs.settings, inputs.start)
        .map_err(|error| error.to_string())?;
    let (job, pass_packets) = build_jcz_job_with_marks(&list, &config, &pass_commands)
        .map_err(|error| error.to_string())?;
    drop(list);
    let pass_starts = pass_packets.into_iter().zip(passes).collect();
    if job.kind != JczJobKind::Mark {
        return Err("The job has nothing to mark".to_string());
    }
    Ok(JczBuiltJob {
        job,
        first_use: inputs.first_use,
        power_cap_applied,
        estimated_secs,
        pass_starts,
    })
}

/// Build a framing job: the pointer traces the outline with the source off.
/// A plan that would mark anything is refused.
pub fn build_jcz_frame_job(
    inputs: &JczJobInputs,
    plan: &ExecutionPlan,
) -> Result<JczBuiltJob, String> {
    let program = lower_plan_to_galvo(plan, &[], &inputs.settings)
        .map_err(|error| format!("The frame cannot run on this galvo machine: {error}"))?;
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
        first_use: inputs.first_use,
        power_cap_applied: None,
        estimated_secs,
        pass_starts: Vec::new(),
    })
}

pub struct JczRuntimeSession {
    session: JczSession<RuntimeIo>,
    device: JczUsbDeviceInfo,
    settings: GalvoProfileSettings,
    board_key: String,
    board_key_source: JczBoardKeySource,
    first_use: GalvoFirstUseRecord,
    first_use_changed: bool,
    /// The kind of job this session started and has not seen end.
    active: Option<JczJobKind>,
    correction_loaded: bool,
    connected: bool,
}

impl JczRuntimeSession {
    pub const fn driver(&self) -> ControllerDriverId {
        ControllerDriverId::JczGalvo
    }

    pub const fn controller_model(&self) -> ControllerModel {
        ControllerModel::JczLmc
    }

    pub const fn product_tier(&self) -> ControllerProductTier {
        ControllerProductTier::Experimental
    }

    /// Emulated: the backend has passed against the virtual board only.
    pub const fn evidence_state(&self) -> ControllerEvidenceState {
        ControllerEvidenceState::Emulated
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        jcz_capabilities()
    }

    pub fn board_key(&self) -> &str {
        &self.board_key
    }

    pub const fn board_key_source(&self) -> JczBoardKeySource {
        self.board_key_source
    }

    pub const fn first_use(&self) -> GalvoFirstUseRecord {
        self.first_use
    }

    pub fn settings(&self) -> &GalvoProfileSettings {
        &self.settings
    }

    /// A change to the first-use record that has not been stored yet.
    pub fn take_first_use_update(&mut self) -> Option<(String, GalvoFirstUseRecord)> {
        std::mem::take(&mut self.first_use_changed)
            .then(|| (self.board_key.clone(), self.first_use))
    }

    /// Forget every first-use check for this board. The caller clears the
    /// stored record.
    pub fn reset_first_use(&mut self) {
        self.first_use = GalvoFirstUseRecord::default();
        self.first_use_changed = false;
    }

    fn note(&mut self, change: impl FnOnce(&mut GalvoFirstUseRecord)) {
        let before = self.first_use;
        change(&mut self.first_use);
        if self.first_use != before {
            self.first_use_changed = true;
        }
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
            ("Support tier".to_string(), "Experimental".to_string()),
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
            first_use: self.first_use,
        }
    }

    /// Accept a built job. Nothing is sent here: the job tick loop sends one
    /// small piece per tick, so Stop stays reachable between pieces.
    pub fn start_job(&mut self, built: JczBuiltJob) -> Result<JczRuntimeJob, String> {
        if built.first_use != self.first_use {
            return Err(
                "The first-use checks for this board changed while the job was being prepared. Start again."
                    .to_string(),
            );
        }
        let kind = built.job.kind;
        if kind == JczJobKind::Mark && !self.first_use.dry_run_complete() {
            return Err(format!(
                "{DRY_RUN_REQUIRED} Before the first mark on this board, frame once with the pointer and press Stop once while framing."
            ));
        }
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
        })
    }

    fn stop_outputs(&mut self) -> Result<(), String> {
        let framing = self.active == Some(JczJobKind::Frame);
        let outcome = self.session.stop();
        self.active = None;
        match outcome {
            JczStopOutcome::Stopped => {
                if framing {
                    self.note(|record| record.stop_pressed_during_frame = true);
                }
                Ok(())
            }
            JczStopOutcome::NothingToStop => Ok(()),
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
}

impl JczRuntimeJob {
    pub fn tick(&mut self, session: &mut JczRuntimeSession) -> JobProgress {
        if !matches!(self.state, JobState::Running | JobState::Paused) {
            return self.progress();
        }
        if session.active.is_none() && session.session.phase() == JczPhase::Ready {
            // Emergency Stop reached the board through the session and the
            // board confirmed it. The job ended by being stopped, not by a
            // fault, so it must not report that the laser may be active.
            self.state = JobState::Cancelled;
            return self.progress();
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
                    self.packets_sent = self.packets_total;
                    self.steps_done = self.steps_total;
                    self.state = JobState::Completed;
                    session.active = None;
                    match self.kind {
                        JczJobKind::Frame => {
                            session.note(|record| record.pointer_frame_completed = true);
                        }
                        JczJobKind::Mark => {
                            session.note(|record| record.first_mark_completed = true);
                        }
                    }
                } else {
                    match progress.phase {
                        JczPhase::Running => self.state = JobState::Running,
                        JczPhase::Paused => self.state = JobState::Paused,
                        phase => self.fail(session, format!("the session entered {phase:?}")),
                    }
                }
            }
            Err(error) => self.fail(session, error.to_string()),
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
        session.session.pause().map_err(|error| error.to_string())?;
        self.paused_at.get_or_insert_with(Instant::now);
        self.state = JobState::Paused;
        Ok(self.progress())
    }

    pub fn resume(&mut self, session: &mut JczRuntimeSession) -> Result<JobProgress, String> {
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
            depth_pass: self.depth_pass(),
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
    use beambench_core::galvo::{GALVO_FIRST_MARK_POWER_CAP_PERCENT, GalvoSource};
    use beambench_core::layer::OperationType;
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

    fn acknowledged() -> GalvoFirstUseRecord {
        GalvoFirstUseRecord {
            acknowledged: true,
            ..GalvoFirstUseRecord::default()
        }
    }

    fn connect(board: &SharedBoard, first_use: GalvoFirstUseRecord) -> JczRuntimeSession {
        JczIdentifiedBoard::identify(board.clone(), virtual_device(), settings())
            .unwrap()
            .into_session(first_use, None)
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
    fn a_board_that_was_not_acknowledged_is_never_initialized() {
        let board = SharedBoard::new();
        let identified =
            JczIdentifiedBoard::identify(board.clone(), virtual_device(), settings()).unwrap();
        let error = identified
            .into_session(GalvoFirstUseRecord::default(), None)
            .err()
            .unwrap();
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

    #[test]
    fn marking_is_refused_until_the_dry_run_is_done() {
        let board = SharedBoard::new();
        let mut session = connect(&board, acknowledged());
        let layer = Layer::new("Outline", OperationType::Line);
        let layers = [layer.clone()];

        let refused = build_jcz_mark_job(&session.job_inputs(), &mark_plan(&layer, 20.0), &layers)
            .unwrap_err();
        assert!(refused.contains(DRY_RUN_REQUIRED), "{refused}");

        // One frame to the end is half of the dry run.
        let frame = build_jcz_frame_job(&session.job_inputs(), &frame_plan()).unwrap();
        let mut job = session.start_job(frame).unwrap();
        assert_eq!(
            run_to_end(&mut session, &mut job).state,
            JobState::Completed
        );
        assert!(session.first_use().pointer_frame_completed);
        assert!(!session.first_use().dry_run_complete());
        assert!(
            build_jcz_mark_job(&session.job_inputs(), &mark_plan(&layer, 20.0), &layers).is_err()
        );

        // Stop while framing is the other half.
        let frame = build_jcz_frame_job(&session.job_inputs(), &frame_plan()).unwrap();
        let mut job = session.start_job(frame).unwrap();
        job.tick(&mut session);
        assert_eq!(job.cancel(&mut session).unwrap().state, JobState::Cancelled);
        assert!(session.first_use().dry_run_complete());
        assert!(board.with(|board| board.is_dark()));
        assert!(board.with(|board| board.marks().is_empty()));

        let (key, record) = session.take_first_use_update().unwrap();
        assert_eq!(key, session.board_key());
        assert!(record.dry_run_complete());
        assert_eq!(session.take_first_use_update(), None);

        assert!(
            build_jcz_mark_job(&session.job_inputs(), &mark_plan(&layer, 20.0), &layers).is_ok()
        );
    }

    #[test]
    fn a_stop_outside_framing_does_not_count_as_the_dry_run_stop() {
        let board = SharedBoard::new();
        let mut session = connect(&board, acknowledged());
        session.emergency_stop().unwrap();
        assert!(!session.first_use().stop_pressed_during_frame);
        assert_eq!(session.take_first_use_update(), None);
    }

    #[test]
    fn the_first_mark_is_limited_and_the_limit_lifts_after_one_completed_mark() {
        let board = SharedBoard::new();
        let mut session = connect(
            &board,
            GalvoFirstUseRecord {
                acknowledged: true,
                pointer_frame_completed: true,
                stop_pressed_during_frame: true,
                first_mark_completed: false,
            },
        );
        let layer = Layer::new("Outline", OperationType::Line);
        let layers = [layer.clone()];

        let built =
            build_jcz_mark_job(&session.job_inputs(), &mark_plan(&layer, 80.0), &layers).unwrap();
        assert_eq!(
            built.power_cap_applied,
            Some(GALVO_FIRST_MARK_POWER_CAP_PERCENT)
        );
        let mut job = session.start_job(built).unwrap();
        assert_eq!(
            run_to_end(&mut session, &mut job).state,
            JobState::Completed
        );
        let currents = board.with(|board| {
            board
                .marks()
                .iter()
                .map(|mark| mark.current)
                .collect::<Vec<_>>()
        });
        assert!(!currents.is_empty());
        assert!(
            currents
                .iter()
                .all(|current| *current == Some(fiber_current(GALVO_FIRST_MARK_POWER_CAP_PERCENT)))
        );
        assert!(board.with(|board| board.is_dark()));
        assert!(session.first_use().first_mark_completed);

        // The same job again now runs at the power the layer asks for.
        let built =
            build_jcz_mark_job(&session.job_inputs(), &mark_plan(&layer, 80.0), &layers).unwrap();
        assert_eq!(built.power_cap_applied, None);
        let before = board.with(|board| board.marks().len());
        let mut job = session.start_job(built).unwrap();
        assert_eq!(
            run_to_end(&mut session, &mut job).state,
            JobState::Completed
        );
        let after = board.with(|board| board.marks()[before..].to_vec());
        assert!(
            after
                .iter()
                .all(|mark| mark.current == Some(fiber_current(80.0)))
        );
    }

    /// One pass of a sliced depth stack: 600 hatch lines across the field.
    fn depth_pass_segment(layer: &Layer, pass: u32, total: u32, cleanup: bool) -> PlanSegment {
        use beambench_planner::{
            DepthPassTag, DirectionMode, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
        };
        PlanSegment::Raster {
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
                stack: 0,
                pass,
                total,
                cleanup,
            }),
        }
    }

    fn ready_to_mark() -> GalvoFirstUseRecord {
        GalvoFirstUseRecord {
            acknowledged: true,
            pointer_frame_completed: true,
            stop_pressed_during_frame: true,
            first_mark_completed: true,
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
    fn a_depth_job_reports_its_pass_and_never_goes_backwards() {
        let board = SharedBoard::new();
        let mut session = connect(&board, ready_to_mark());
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
            std::slice::from_ref(&layer),
        )
        .unwrap();
        let mut job = session.start_job(built).unwrap();
        assert_eq!(
            job.progress().depth_pass,
            Some(beambench_common::DepthPassProgress { pass: 1, total: 6 })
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
        let mut session = connect(&board, ready_to_mark());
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
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &plan(segments),
            &[outline.clone(), depth.clone()],
        )
        .unwrap();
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
        let mut session = connect(&board, ready_to_mark());
        let layer = Layer::new("Depth", OperationType::Image);
        let segments = (4..=6)
            .map(|pass| depth_pass_segment(&layer, pass, 6, false))
            .collect();
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &plan(segments),
            std::slice::from_ref(&layer),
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
        let mut session = connect(&board, ready_to_mark());
        let layer = Layer::new("Outline", OperationType::Line);
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &mark_plan(&layer, 10.0),
            std::slice::from_ref(&layer),
        )
        .unwrap();
        assert!(built.pass_starts.is_empty());
        let mut job = session.start_job(built).unwrap();
        assert!(reported_passes(&mut session, &mut job).is_empty());

        let built = build_jcz_frame_job(&session.job_inputs(), &frame_plan()).unwrap();
        let mut job = session.start_job(built).unwrap();
        assert!(job.progress().depth_pass.is_none());
        run_to_end(&mut session, &mut job);
        assert!(job.progress().depth_pass.is_none());
    }

    #[test]
    fn a_job_below_the_limit_is_left_alone() {
        let board = SharedBoard::new();
        let session = connect(
            &board,
            GalvoFirstUseRecord {
                acknowledged: true,
                pointer_frame_completed: true,
                stop_pressed_during_frame: true,
                first_mark_completed: false,
            },
        );
        let layer = Layer::new("Outline", OperationType::Line);
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &mark_plan(&layer, 10.0),
            std::slice::from_ref(&layer),
        )
        .unwrap();
        assert_eq!(built.power_cap_applied, None);
    }

    #[test]
    fn a_stopped_mark_does_not_lift_the_limit() {
        let board = SharedBoard::new();
        let mut session = connect(
            &board,
            GalvoFirstUseRecord {
                acknowledged: true,
                pointer_frame_completed: true,
                stop_pressed_during_frame: true,
                first_mark_completed: false,
            },
        );
        let layer = Layer::new("Outline", OperationType::Line);
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &mark_plan(&layer, 80.0),
            std::slice::from_ref(&layer),
        )
        .unwrap();
        let mut job = session.start_job(built).unwrap();
        job.tick(&mut session);
        job.cancel(&mut session).unwrap();
        assert!(!session.first_use().first_mark_completed);
        assert!(board.with(|board| board.is_dark()));
    }

    #[test]
    fn a_frame_plan_that_would_mark_is_refused() {
        let board = SharedBoard::new();
        let session = connect(&board, acknowledged());
        let layer = Layer::new("Outline", OperationType::Line);
        assert!(build_jcz_frame_job(&session.job_inputs(), &mark_plan(&layer, 20.0)).is_err());
    }

    #[test]
    fn an_unconfirmed_stop_says_the_laser_may_still_be_active() {
        let board = SharedBoard::new();
        let mut session = connect(&board, acknowledged());
        let frame = build_jcz_frame_job(&session.job_inputs(), &frame_plan()).unwrap();
        let mut job = session.start_job(frame).unwrap();
        job.tick(&mut session);
        board.with(|board| board.unplug());
        let error = job.cancel(&mut session).unwrap_err();
        assert!(error.contains(OUTPUT_MAY_BE_ACTIVE), "{error}");
        // A stop that was not confirmed proves nothing about the stop path.
        assert!(!session.first_use().stop_pressed_during_frame);
        assert_eq!(session.session_state(), SessionState::Error);
    }

    #[test]
    fn a_job_stopped_by_emergency_stop_ends_cancelled_without_a_false_alarm() {
        let board = SharedBoard::new();
        let mut session = connect(&board, acknowledged());
        let frame = build_jcz_frame_job(&session.job_inputs(), &frame_plan()).unwrap();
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
        let mut session = connect(&board, acknowledged());
        let frame = build_jcz_frame_job(&session.job_inputs(), &frame_plan()).unwrap();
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
    fn a_job_built_under_an_older_record_is_refused() {
        let board = SharedBoard::new();
        let mut session = connect(
            &board,
            GalvoFirstUseRecord {
                acknowledged: true,
                pointer_frame_completed: true,
                stop_pressed_during_frame: true,
                first_mark_completed: true,
            },
        );
        let layer = Layer::new("Outline", OperationType::Line);
        let built = build_jcz_mark_job(
            &session.job_inputs(),
            &mark_plan(&layer, 80.0),
            std::slice::from_ref(&layer),
        )
        .unwrap();
        session.reset_first_use();
        assert!(session.start_job(built).is_err());
        assert!(board.with(|board| board.marks().is_empty()));
    }
}
