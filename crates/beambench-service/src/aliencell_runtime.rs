//! Service runtime adapter for Aliencell X1 / X1 Lite / E1 Wi-Fi controllers.
//!
//! Enforces fail-closed safety gating: software Stop only cancels an armed job waiting
//! for the physical button (state 4) and returns `[aliencell_physical_stop_required]`
//! while a job is running or paused on the machine. Software Pause, Resume, and Jog
//! return `[aliencell_wifi_unsupported]`.

use std::collections::HashMap;
use std::time::Instant;

use beambench_aliencell::{
    AliencellError, AliencellJobPhase, AliencellMachineState, AliencellNetConfig, AliencellSession,
    AliencellStopOutcome,
};
use beambench_common::controller_choice::{
    ControllerDriverId, ExplicitControllerSelection, PositiveControllerIdentity,
};
use beambench_common::machine::{
    ControllerEvidenceState, ControllerFamily, ControllerModel, ControllerProductTier,
    DeviceCapabilities, JobProgress, JobState, MachinePosition, MachineRunState, MachineStatus,
    SessionState,
};
use beambench_core::MachineProfile;
use beambench_grbl::{GcodeConfig, generate_gcode};
use beambench_planner::ExecutionPlan;

/// Stable error code returned when software Stop is attempted while an Aliencell job is firing or paused.
pub const ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG: &str = "[aliencell_physical_stop_required]";
/// Stable error code returned when software Pause, Resume, or Jog is attempted over Aliencell Wi-Fi.
pub const ALIENCELL_WIFI_UNSUPPORTED_TAG: &str = "[aliencell_wifi_unsupported]";

fn format_aliencell_error(err: AliencellError) -> String {
    match err {
        AliencellError::PhysicalStopRequired => {
            format!("{ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG} {err}")
        }
        AliencellError::UnsupportedOverWifi(_) => {
            format!("{ALIENCELL_WIFI_UNSUPPORTED_TAG} {err}")
        }
        other => other.to_string(),
    }
}

/// Compiled G-code payload ready for HTTP upload to `/Gcode/upload` + `ExecFile`.
#[derive(Debug, Clone)]
pub struct AliencellCompiledJob {
    pub gcode_bytes: Vec<u8>,
    pub line_count: usize,
    pub estimated_secs: f64,
}

/// Bounding box frame trace parameters for `/Gcode/upload` (`border.gcode`) + `WalkBorder`.
#[derive(Debug, Clone, Copy)]
pub struct AliencellCompiledFrame {
    pub start_x: f64,
    pub start_y: f64,
    pub width_mm: f64,
    pub height_mm: f64,
    pub feed_mm_per_min: f64,
}

/// Compiles a Beam Bench [`ExecutionPlan`] into G-code bytes for Aliencell Wi-Fi upload.
pub fn compile_aliencell_job(
    plan: &ExecutionPlan,
    gcode_config: &GcodeConfig,
) -> Result<AliencellCompiledJob, String> {
    let lines = generate_gcode(plan, gcode_config)
        .map_err(|err| format!("Aliencell G-code generation failed: {err}"))?;
    if lines.is_empty() {
        return Err("Aliencell job produced no G-code commands".to_string());
    }
    let line_count = lines.len();
    let mut gcode = lines.join("\n");
    gcode.push('\n');
    Ok(AliencellCompiledJob {
        gcode_bytes: gcode.into_bytes(),
        line_count,
        estimated_secs: plan.estimated_duration_secs.max(0.0),
    })
}

/// Extracts rectangular frame bounds from an [`ExecutionPlan`] for `WalkBorder`.
pub fn compile_aliencell_frame(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    feed_mm_per_min: f64,
) -> Result<AliencellCompiledFrame, String> {
    let bounds = &plan.bounds;
    if !bounds.min.x.is_finite()
        || !bounds.min.y.is_finite()
        || !bounds.max.x.is_finite()
        || !bounds.max.y.is_finite()
    {
        return Err("Aliencell frame bounds are not finite".to_string());
    }
    let width_mm = bounds.width().max(0.0);
    let height_mm = bounds.height().max(0.0);
    if bounds.min.x < -0.5
        || bounds.min.y < -0.5
        || bounds.max.x > profile.bed_width_mm + 0.5
        || bounds.max.y > profile.bed_height_mm + 0.5
    {
        return Err(format!(
            "Aliencell frame ({:.1}–{:.1} × {:.1}–{:.1} mm) extends outside the {:.0} × {:.0} mm bed",
            bounds.min.x,
            bounds.max.x,
            bounds.min.y,
            bounds.max.y,
            profile.bed_width_mm,
            profile.bed_height_mm
        ));
    }
    Ok(AliencellCompiledFrame {
        start_x: bounds.min.x.max(0.0),
        start_y: bounds.min.y.max(0.0),
        width_mm,
        height_mm,
        feed_mm_per_min: feed_mm_per_min.max(1.0),
    })
}

/// Live service-layer session wrapping [`beambench_aliencell::AliencellSession`].
pub struct AliencellRuntimeSession {
    session: AliencellSession,
    host: String,
    port: u16,
    machine_status: MachineStatus,
}

impl AliencellRuntimeSession {
    /// Connects to an Aliencell Wi-Fi controller on `host` using `port` as the ZMTP command port.
    pub fn connect(host: &str, port: u16) -> Result<Self, String> {
        let config = AliencellNetConfig::with_cmd_port(port);
        Self::connect_with_config(host, config)
    }

    /// Connects with explicit ports/timeouts (used by loopback integration tests).
    pub fn connect_with_config(host: &str, config: AliencellNetConfig) -> Result<Self, String> {
        let session =
            AliencellSession::connect_with_config(host, config).map_err(format_aliencell_error)?;
        let mut runtime = Self {
            host: session.host().to_string(),
            port: config.cmd_port,
            session,
            machine_status: MachineStatus::default(),
        };
        runtime.refresh_machine_status();
        Ok(runtime)
    }

    pub const fn driver(&self) -> ControllerDriverId {
        ControllerDriverId::AliencellWifi
    }

    pub const fn controller_model(&self) -> ControllerModel {
        ControllerModel::AliencellWifi
    }

    pub const fn product_tier(&self) -> ControllerProductTier {
        ControllerProductTier::Experimental
    }

    pub const fn evidence_state(&self) -> ControllerEvidenceState {
        ControllerEvidenceState::Emulated
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        DeviceCapabilities::experimental_aliencell_wifi()
    }

    pub fn selection(&self) -> ExplicitControllerSelection {
        ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::AliencellWifi,
        }
    }

    pub fn detected_identity(&self) -> PositiveControllerIdentity {
        let info = self.session.info();
        let firmware_identity = if !info.laser_model.trim().is_empty() {
            Some(info.laser_model.clone())
        } else if !info.name.trim().is_empty() {
            Some(info.name.clone())
        } else {
            Some("Aliencell Wi-Fi".to_string())
        };
        let firmware_version =
            (!info.firmware_version.trim().is_empty()).then(|| info.firmware_version.clone());
        PositiveControllerIdentity {
            family: ControllerFamily::Gcode,
            model: ControllerModel::AliencellWifi,
            firmware_identity,
            firmware_version,
            evidence: vec![
                "Aliencell Wi-Fi identity confirmed over ZMTP 3.1 GetAllInfo".to_string(),
            ],
        }
    }

    pub fn session_state(&self) -> SessionState {
        match self.session.machine_state() {
            AliencellMachineState::Idle
            | AliencellMachineState::Uploading
            | AliencellMachineState::TakingPhoto
            | AliencellMachineState::ArmedForButton
            | AliencellMachineState::Unknown(_) => SessionState::Ready,
            AliencellMachineState::Preparing
            | AliencellMachineState::Running
            | AliencellMachineState::Finishing
            | AliencellMachineState::Framing => SessionState::Running,
            AliencellMachineState::PausedByButton => SessionState::Paused,
        }
    }

    pub fn controller_info(&self) -> HashMap<String, String> {
        let info = self.session.info();
        let mut map = HashMap::new();
        map.insert(
            "transport".to_string(),
            "Aliencell Wi-Fi (ZMTP 3.1)".to_string(),
        );
        map.insert("host".to_string(), self.host.clone());
        map.insert("port".to_string(), self.port.to_string());
        if !info.name.is_empty() {
            map.insert("device_name".to_string(), info.name.clone());
        }
        if !info.laser_model.is_empty() {
            map.insert("laser_model".to_string(), info.laser_model.clone());
        }
        if !info.firmware_version.is_empty() {
            map.insert(
                "firmware_version".to_string(),
                info.firmware_version.clone(),
            );
        }
        map.insert(
            "safety_notice".to_string(),
            "Software Stop, Pause, and Jog are unavailable over Wi-Fi; use the physical button or power switch on the laser."
                .to_string(),
        );
        map
    }

    pub fn endpoint_name(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    pub fn machine_status(&self) -> &MachineStatus {
        &self.machine_status
    }

    pub fn machine_state(&self) -> AliencellMachineState {
        self.session.machine_state()
    }

    pub fn job_phase(&self) -> AliencellJobPhase {
        self.session.job_phase()
    }

    pub fn poll(&mut self) -> Result<(), String> {
        self.session.poll().map_err(format_aliencell_error)?;
        self.refresh_machine_status();
        Ok(())
    }

    pub fn frame(&mut self, frame: &AliencellCompiledFrame) -> Result<String, String> {
        let path = self
            .session
            .frame_bounds(
                frame.start_x,
                frame.start_y,
                frame.width_mm,
                frame.height_mm,
                frame.feed_mm_per_min,
            )
            .map_err(format_aliencell_error)?;
        self.refresh_machine_status();
        Ok(path)
    }

    pub fn upload_gcode_job(&mut self, filename: &str, gcode: &[u8]) -> Result<String, String> {
        let path = self
            .session
            .start_gcode_job(filename, gcode)
            .map_err(format_aliencell_error)?;
        self.refresh_machine_status();
        Ok(path)
    }

    pub fn stop(&mut self) -> Result<AliencellStopOutcome, String> {
        let result = self.session.stop().map_err(format_aliencell_error);
        self.refresh_machine_status();
        result
    }

    pub fn emergency_stop(&mut self) -> Result<(), String> {
        self.stop().map(|_| ())
    }

    pub fn pause(&mut self) -> Result<(), String> {
        self.session.pause().map_err(format_aliencell_error)
    }

    pub fn resume(&mut self) -> Result<(), String> {
        self.session.resume().map_err(format_aliencell_error)
    }

    pub fn jog(&mut self, dx_mm: f64, dy_mm: f64, feed_mm_per_min: f64) -> Result<(), String> {
        self.session
            .jog(dx_mm, dy_mm, feed_mm_per_min)
            .map_err(format_aliencell_error)
    }

    pub fn disconnect(&mut self) -> Result<(), String> {
        self.session.disconnect();
        self.refresh_machine_status();
        Ok(())
    }

    fn refresh_machine_status(&mut self) {
        self.machine_status.run_state = match self.session.machine_state() {
            AliencellMachineState::Preparing
            | AliencellMachineState::Running
            | AliencellMachineState::Finishing
            | AliencellMachineState::Framing => MachineRunState::Run,
            AliencellMachineState::PausedByButton => MachineRunState::Hold,
            AliencellMachineState::Idle
            | AliencellMachineState::Uploading
            | AliencellMachineState::TakingPhoto
            | AliencellMachineState::ArmedForButton
            | AliencellMachineState::Unknown(_) => MachineRunState::Idle,
        };
        if let Some((x, y)) = self.session.beam_position() {
            let pos = MachinePosition { x, y, z: 0.0 };
            self.machine_status.machine_position = pos;
            self.machine_status.work_position = pos;
        }
    }
}

/// Active job or frame handle for an Aliencell Wi-Fi controller.
pub struct AliencellRuntimeJob {
    is_frame: bool,
    total_lines: usize,
    started_at: Instant,
    state: JobState,
    seen_active: bool,
    error_message: Option<String>,
    planned_duration_secs: Option<f64>,
}

impl AliencellRuntimeJob {
    pub fn start_job(
        compiled: &AliencellCompiledJob,
        session: &mut AliencellRuntimeSession,
        planned_duration_secs: Option<f64>,
    ) -> Result<Self, String> {
        session.upload_gcode_job("beambench.gcode", &compiled.gcode_bytes)?;
        Ok(Self {
            is_frame: false,
            total_lines: compiled.line_count.max(1),
            started_at: Instant::now(),
            state: JobState::ReadyToRun,
            seen_active: false,
            error_message: None,
            planned_duration_secs: planned_duration_secs
                .or(Some(compiled.estimated_secs))
                .filter(|v| *v > 0.0),
        })
    }

    pub fn start_frame(
        frame: &AliencellCompiledFrame,
        session: &mut AliencellRuntimeSession,
    ) -> Result<Self, String> {
        session.frame(frame)?;
        Ok(Self {
            is_frame: true,
            total_lines: 1,
            started_at: Instant::now(),
            state: JobState::Running,
            seen_active: true,
            error_message: None,
            planned_duration_secs: None,
        })
    }

    pub fn progress(&self) -> JobProgress {
        let elapsed_secs = self.started_at.elapsed().as_secs_f64();
        let completed = self.state == JobState::Completed;
        let estimated_remaining_secs = if matches!(self.state, JobState::ReadyToRun) {
            self.planned_duration_secs.unwrap_or(0.0)
        } else if completed || matches!(self.state, JobState::Failed | JobState::Cancelled) {
            0.0
        } else {
            self.planned_duration_secs
                .map(|planned| (planned - elapsed_secs).max(0.0))
                .unwrap_or(0.0)
        };
        let acknowledged_lines = if completed { self.total_lines } else { 0 };
        JobProgress {
            state: self.state,
            grbl_pause: None,
            total_lines: self.total_lines,
            queued_lines: 0,
            sent_lines: self.total_lines,
            acknowledged_lines,
            elapsed_secs,
            estimated_remaining_secs,
            buffer_fill_bytes: 0,
            error_message: self.error_message.clone(),
            buckets: Vec::new(),
            continuous_frame: None,
            depth_pass: None,
            planned_laser_source: None,
            resent_line_batches: 0,
            part: None,
        }
    }

    pub fn tick(&mut self, session: &mut AliencellRuntimeSession) -> JobProgress {
        if matches!(
            self.state,
            JobState::Completed | JobState::Failed | JobState::Cancelled
        ) {
            return self.progress();
        }
        if let Err(err) = session.poll() {
            self.state = JobState::Failed;
            self.error_message = Some(err);
            return self.progress();
        }

        if self.is_frame {
            match session.machine_state() {
                AliencellMachineState::Framing => {
                    self.seen_active = true;
                    self.state = JobState::Running;
                }
                AliencellMachineState::Idle if self.seen_active => {
                    self.state = JobState::Completed;
                }
                _ => {}
            }
            return self.progress();
        }

        match (session.machine_state(), session.job_phase()) {
            (AliencellMachineState::ArmedForButton, _) | (_, AliencellJobPhase::ArmedForButton) => {
                self.state = JobState::ReadyToRun;
            }
            (AliencellMachineState::Preparing, _)
            | (AliencellMachineState::Running, _)
            | (AliencellMachineState::Finishing, _) => {
                self.seen_active = true;
                self.state = JobState::Running;
            }
            (AliencellMachineState::PausedByButton, _) => {
                self.seen_active = true;
                self.state = JobState::Paused;
            }
            (AliencellMachineState::Idle, AliencellJobPhase::None) => {
                self.state = if self.seen_active {
                    JobState::Completed
                } else {
                    JobState::Cancelled
                };
            }
            _ => {}
        }
        self.progress()
    }

    pub fn cancel(&mut self, session: &mut AliencellRuntimeSession) -> Result<JobProgress, String> {
        if let Err(err) = session.stop() {
            match session.machine_state() {
                AliencellMachineState::Preparing
                | AliencellMachineState::Running
                | AliencellMachineState::Finishing => {
                    self.seen_active = true;
                    self.state = JobState::Running;
                }
                AliencellMachineState::PausedByButton => {
                    self.seen_active = true;
                    self.state = JobState::Paused;
                }
                _ => {}
            }
            return Err(err);
        }
        self.state = JobState::Cancelled;
        Ok(self.progress())
    }

    pub fn pause(&mut self, session: &mut AliencellRuntimeSession) -> Result<JobProgress, String> {
        session.pause()?;
        Ok(self.progress())
    }

    pub fn resume(&mut self, session: &mut AliencellRuntimeSession) -> Result<JobProgress, String> {
        session.resume()?;
        Ok(self.progress())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use beambench_aliencell::mock::VirtualAliencell;

    use super::*;

    fn wait_for_tick(
        job: &mut AliencellRuntimeJob,
        session: &mut AliencellRuntimeSession,
        expected: JobState,
    ) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let progress = job.tick(session);
            if progress.state == expected {
                return;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        panic!(
            "timed out waiting for job state {expected:?}; last={:?}",
            job.progress().state
        );
    }

    #[test]
    fn loopback_connect_status_frame_upload_and_running_stop_refusal() {
        let mock = VirtualAliencell::start().expect("start VirtualAliencell");
        let mut session = AliencellRuntimeSession::connect_with_config(mock.host(), mock.config())
            .expect("connect AliencellRuntimeSession");

        assert_eq!(session.driver(), ControllerDriverId::AliencellWifi);
        assert_eq!(session.controller_model(), ControllerModel::AliencellWifi);
        assert_eq!(session.product_tier(), ControllerProductTier::Experimental);
        assert!(!session.capabilities().can_jog);
        assert!(!session.capabilities().can_pause_resume);
        assert!(session.capabilities().can_frame);
        assert!(session.capabilities().can_run_job);

        // Verify position polling applies cross_offset (25.5 - 10.5 = 15.0, 15.75 - (-4.25) = 20.0).
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            session.poll().expect("poll status");
            let pos = session.machine_status().machine_position;
            if (pos.x - 15.0).abs() < 1e-6 && (pos.y - 20.0).abs() < 1e-6 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!((session.machine_status().machine_position.x - 15.0).abs() < 1e-6);
        assert!((session.machine_status().machine_position.y - 20.0).abs() < 1e-6);

        // Unsupported Wi-Fi operations return [aliencell_wifi_unsupported].
        let jog_err = session
            .jog(5.0, 0.0, 3000.0)
            .expect_err("jog must fail closed");
        assert!(jog_err.contains(ALIENCELL_WIFI_UNSUPPORTED_TAG));

        // Frame using WalkBorder, then return mock to Idle.
        let frame = AliencellCompiledFrame {
            start_x: 10.0,
            start_y: 10.0,
            width_mm: 30.0,
            height_mm: 20.0,
            feed_mm_per_min: 9000.0,
        };
        let mut frame_job =
            AliencellRuntimeJob::start_frame(&frame, &mut session).expect("start frame");
        assert_eq!(frame_job.progress().state, JobState::Running);
        mock.set_raw_state(2);
        wait_for_tick(&mut frame_job, &mut session, JobState::Completed);

        // Upload & arm a job, then cancel cleanly while armed (state 4).
        let compiled = AliencellCompiledJob {
            gcode_bytes: b"G90\nG1 X20 Y20 S200 F3000\nM2\n".to_vec(),
            line_count: 3,
            estimated_secs: 5.0,
        };
        let mut armed_job =
            AliencellRuntimeJob::start_job(&compiled, &mut session, Some(5.0)).expect("arm job");
        assert_eq!(armed_job.progress().state, JobState::ReadyToRun);
        let cancelled = armed_job
            .cancel(&mut session)
            .expect("cancel armed job before firing");
        assert_eq!(cancelled.state, JobState::Cancelled);

        // Upload & arm again, advance through button press (5 -> auto CancelReadyTask -> 6 Running).
        let mut running_job = AliencellRuntimeJob::start_job(&compiled, &mut session, Some(5.0))
            .expect("arm second job");
        mock.set_raw_state(5);
        wait_for_tick(&mut running_job, &mut session, JobState::Running);
        mock.set_raw_state(6);
        wait_for_tick(&mut running_job, &mut session, JobState::Running);

        // Software pause/resume must return [aliencell_wifi_unsupported].
        let pause_err = running_job
            .pause(&mut session)
            .expect_err("pause must fail closed");
        assert!(pause_err.contains(ALIENCELL_WIFI_UNSUPPORTED_TAG));
        let resume_err = running_job
            .resume(&mut session)
            .expect_err("resume must fail closed");
        assert!(resume_err.contains(ALIENCELL_WIFI_UNSUPPORTED_TAG));

        // Software Stop / Emergency Stop MUST refuse with [aliencell_physical_stop_required]!
        let cancel_err = running_job
            .cancel(&mut session)
            .expect_err("cancel MUST fail closed while running");
        assert!(cancel_err.contains(ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG));
        assert_eq!(running_job.progress().state, JobState::Running);

        let estop_err = session
            .emergency_stop()
            .expect_err("emergency_stop MUST fail closed while running");
        assert!(estop_err.contains(ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG));
    }

    #[test]
    fn loopback_cancel_fails_closed_when_armed_job_silently_enters_running() {
        let mock = VirtualAliencell::start().expect("start VirtualAliencell");
        let mut session = AliencellRuntimeSession::connect_with_config(mock.host(), mock.config())
            .expect("connect AliencellRuntimeSession");

        let compiled = AliencellCompiledJob {
            gcode_bytes: b"G90\nG1 X20 Y20 S200 F3000\nM2\n".to_vec(),
            line_count: 3,
            estimated_secs: 5.0,
        };
        let mut armed_job =
            AliencellRuntimeJob::start_job(&compiled, &mut session, Some(5.0)).expect("arm job");
        assert_eq!(armed_job.progress().state, JobState::ReadyToRun);

        // Simulate physical button press transitioning to Running (6) without PUB delivery.
        {
            let state = mock.state();
            let mut guard = state.lock().unwrap();
            guard.suppress_feed_status = true;
            guard.raw_state = 6;
        }

        let cancel_err = armed_job
            .cancel(&mut session)
            .expect_err("cancel MUST query live GetAllInfo and fail closed");
        assert!(cancel_err.contains(ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG));
        assert_eq!(armed_job.progress().state, JobState::Running);
        assert_eq!(session.machine_status().run_state, MachineRunState::Run);
    }
}
