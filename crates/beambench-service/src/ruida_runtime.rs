use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use beambench_common::{
    ControllerDriverId, ControllerEvidenceState, ControllerFamily, ControllerModel,
    ControllerProductTier, DeviceCapabilities, JobProgress, JobState, MachinePosition,
    MachineRunState, MachineStatus, PositiveControllerIdentity, SessionState, TransportKind,
};
use beambench_ruida::{
    RuidaCompatibilityTarget, RuidaCompiledJob, RuidaEthernetAdapter, RuidaJogAxis,
    RuidaRotaryAxisChannel, RuidaRotaryReadback, RuidaRotarySettings, RuidaRuntime,
    RuidaRuntimeConfig, RuidaRuntimeError, RuidaRuntimePhase, RuidaRuntimeSnapshot,
    RuidaSettingValue, RuidaStoredFile, RuidaTransferConfig, RuidaTransport, RuidaUdpIo,
    RuidaUploadReceipt, RuidaUsbAdapter, RuidaUsbPort, RuidaUsbTransport,
};

pub(crate) mod focus;

pub struct RuidaRuntimeSession {
    directory: Option<(String, Vec<RuidaStoredFile>)>,
    runtime: Box<RuidaRuntime<Box<dyn RuidaTransport + Send>>>,
    stop_requested: Option<Arc<AtomicBool>>,
    target: RuidaCompatibilityTarget,
    transport_kind: TransportKind,
    mainboard_version: Option<String>,
    endpoint: String,
    product_tier: ControllerProductTier,
    capabilities: DeviceCapabilities,
    machine_status: MachineStatus,
    connected: bool,
    /// When the file of an ended job was last tried to be removed.
    last_cleanup: Option<Instant>,
    moving_focus_table: bool,
}

impl RuidaRuntimeSession {
    const CLEANUP_INTERVAL: Duration = Duration::from_secs(5);

    pub fn connect(io: RuidaUdpIo, endpoint: String) -> Result<Self, String> {
        Self::connect_transport(Box::new(io), endpoint, TransportKind::Udp)
    }

    pub fn connect_usb<P: RuidaUsbPort + Send + 'static>(
        transport: RuidaUsbTransport<P>,
        endpoint: String,
    ) -> Result<Self, String> {
        Self::connect_transport(Box::new(transport), endpoint, TransportKind::Serial)
    }

    pub(crate) fn connect_transport(
        io: Box<dyn RuidaTransport + Send>,
        endpoint: String,
        transport_kind: TransportKind,
    ) -> Result<Self, String> {
        let stop_requested = io.stop_flag();
        let mut runtime = RuidaRuntime::new(
            io,
            RuidaTransferConfig::default(),
            RuidaRuntimeConfig::default(),
        )
        .map_err(|error| error.to_string())?;
        let snapshot = runtime.connect().map_err(|error| error.to_string())?;
        if snapshot.phase != RuidaRuntimePhase::Ready {
            return Err(format!(
                "Ruida controller is not idle after identity validation ({:?})",
                snapshot.phase
            ));
        }
        let target = runtime
            .compatibility_target()
            .ok_or_else(|| "Ruida runtime reached Ready without a verified target".to_string())?;
        let mainboard_version = runtime
            .identity_probe()
            .and_then(|probe| probe.mainboard_version.clone());
        let descriptor = if transport_kind == TransportKind::Serial {
            RuidaUsbAdapter::for_target(target).descriptor()
        } else {
            RuidaEthernetAdapter::for_target(target).descriptor()
        };
        let machine_status = machine_status_from_snapshot(&snapshot);
        Ok(Self {
            directory: None,
            runtime: Box::new(runtime),
            stop_requested,
            target,
            transport_kind,
            mainboard_version,
            endpoint,
            product_tier: descriptor.product_tier,
            capabilities: descriptor.capabilities,
            machine_status,
            connected: true,
            last_cleanup: None,
            moving_focus_table: false,
        })
    }

    /// Returns a cloned handle to the underlying transport's interruptible stop
    /// flag (present on Ruida USB serial transports) so callers can abort a
    /// stalled write/read without waiting for the session lock.
    pub fn stop_flag(&self) -> Option<Arc<AtomicBool>> {
        self.stop_requested.clone()
    }

    pub fn request_transport_stop(&self) {
        if let Some(flag) = &self.stop_requested {
            flag.store(true, Ordering::Release);
        }
    }

    fn transport_interrupted(&self) -> bool {
        self.stop_requested
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    }

    pub fn clear_transport_stop(&self) {
        if let Some(flag) = &self.stop_requested {
            flag.store(false, Ordering::Release);
        }
    }

    pub const fn transport_kind(&self) -> TransportKind {
        self.transport_kind
    }

    pub const fn driver(&self) -> ControllerDriverId {
        ControllerDriverId::Ruida
    }

    pub const fn controller_model(&self) -> ControllerModel {
        ControllerModel::Ruida
    }

    pub const fn product_tier(&self) -> ControllerProductTier {
        self.product_tier
    }

    pub const fn evidence_state(&self) -> ControllerEvidenceState {
        ControllerEvidenceState::Emulated
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        self.capabilities.clone()
    }

    pub fn detected_identity(&self) -> PositiveControllerIdentity {
        PositiveControllerIdentity {
            family: ControllerFamily::Dsp,
            model: ControllerModel::Ruida,
            firmware_identity: Some(self.target.model.to_string()),
            firmware_version: self.mainboard_version.clone(),
            evidence: vec![format!(
                "Read-only Ruida card ID matched {:#x}",
                self.target.card_id
            )],
        }
    }

    pub fn session_state(&self) -> SessionState {
        if !self.connected {
            return SessionState::Disconnected;
        }
        match self.runtime.phase() {
            RuidaRuntimePhase::Ready
            | RuidaRuntimePhase::Uploaded
            | RuidaRuntimePhase::Queued
            | RuidaRuntimePhase::Completed
            | RuidaRuntimePhase::Stopped => SessionState::Ready,
            RuidaRuntimePhase::Paused => SessionState::Paused,
            RuidaRuntimePhase::Disconnected => SessionState::Disconnected,
            RuidaRuntimePhase::RecoveryRequired => SessionState::Error,
            RuidaRuntimePhase::BusyUnowned => SessionState::Validating,
            RuidaRuntimePhase::Uploading
            | RuidaRuntimePhase::Starting
            | RuidaRuntimePhase::Running
            | RuidaRuntimePhase::Pausing
            | RuidaRuntimePhase::Resuming
            | RuidaRuntimePhase::CompletionVerifying
            | RuidaRuntimePhase::ManualMotion
            | RuidaRuntimePhase::Stopping => SessionState::Running,
        }
    }

    pub fn fresh_position(&mut self) -> Result<MachinePosition, String> {
        if self.session_state() != SessionState::Ready {
            return Err(
                "Wait for the Ruida controller to be idle before capturing its position.".into(),
            );
        }
        let position = self.runtime.read_position();
        self.machine_status = machine_status_from_snapshot(&self.runtime.snapshot());
        position.map_err(|e| format!("Ruida position unavailable: {e}"))?;
        Ok(self.machine_status.work_position)
    }

    pub fn machine_status(&self) -> &MachineStatus {
        &self.machine_status
    }

    pub fn controller_info(&self) -> HashMap<String, String> {
        let transport_label = if self.transport_kind == TransportKind::Serial {
            "USB Serial (FTDI VCP)"
        } else {
            "Ethernet / UDP"
        };
        let support_tier = match self.product_tier {
            ControllerProductTier::Beta => "Beta",
            ControllerProductTier::Supported => "Supported",
            _ => "Experimental",
        };
        let mut info = HashMap::from([
            (
                "Controller".to_string(),
                format!("Ruida {}", self.target.model),
            ),
            ("Card ID".to_string(), format!("{:#x}", self.target.card_id)),
            ("Transport".to_string(), transport_label.to_string()),
            ("Endpoint".to_string(), self.endpoint.clone()),
            (
                "Protocol key".to_string(),
                format!("0x{:02X}", self.target.magic),
            ),
            ("Support tier".to_string(), support_tier.to_string()),
        ]);
        if let Some(version) = &self.mainboard_version {
            info.insert("Mainboard version".to_string(), version.clone());
        }
        info
    }

    pub fn poll(&mut self) -> Result<RuidaRuntimeSnapshot, String> {
        let snapshot = self.runtime.poll().map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(snapshot)
    }

    /// Poll while no job runs. The file of the last job may still be on the
    /// controller because it was too busy to remove it, and no other job can
    /// start until it is gone. So try again.
    pub fn poll_between_jobs(&mut self) -> Result<(), String> {
        let result = self.poll();
        if self.transport_interrupted() {
            return Ok(());
        }
        result?;
        // Removing a file holds the connection for a moment, and a Stop has to
        // wait for that. So not on every poll.
        if self
            .last_cleanup
            .is_none_or(|last| last.elapsed() >= Self::CLEANUP_INTERVAL)
        {
            self.clean_up_ended_job();
        }
        Ok(())
    }

    pub fn home(&mut self) -> Result<(), String> {
        let snapshot = self.runtime.home_xy().map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    pub fn jog(&mut self, x_mm: f64, y_mm: f64, speed_mm_min: f64) -> Result<(), String> {
        let snapshot = self
            .runtime
            .jog(x_mm, y_mm, speed_mm_min)
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    pub fn jog_table(
        &mut self,
        axis: RuidaJogAxis,
        distance_mm: f64,
        speed_mm_min: f64,
    ) -> Result<(), String> {
        let snapshot = self
            .runtime
            .jog_axis(axis, distance_mm, speed_mm_min)
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    pub fn move_to(
        &mut self,
        x_mm: f64,
        y_mm: f64,
        z_axis: Option<(RuidaJogAxis, f64)>,
        speed_mm_min: f64,
        bed_width_mm: f64,
        bed_height_mm: f64,
    ) -> Result<(), String> {
        let snapshot = self
            .runtime
            .move_to(
                x_mm,
                y_mm,
                z_axis,
                speed_mm_min,
                bed_width_mm,
                bed_height_mm,
            )
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    pub fn read_settings(&mut self) -> Result<Vec<RuidaSettingValue>, String> {
        self.runtime
            .read_settings()
            .map_err(|error| error.to_string())
    }

    pub fn write_setting(&mut self, address: u16, raw: u64) -> Result<u64, String> {
        self.runtime
            .write_setting(address, raw)
            .map_err(|error| error.to_string())
    }

    pub fn read_rotary_settings(&mut self) -> Result<RuidaRotaryReadback, String> {
        self.runtime
            .read_rotary_settings()
            .map_err(|error| error.to_string())
    }

    pub fn apply_rotary_settings(
        &mut self,
        settings: RuidaRotarySettings,
    ) -> Result<RuidaRotaryReadback, String> {
        self.runtime
            .apply_rotary_settings(settings)
            .map_err(|error| error.to_string())
    }

    pub fn restore_rotary_settings(
        &mut self,
        settings: RuidaRotarySettings,
    ) -> Result<RuidaRotaryReadback, String> {
        self.runtime
            .restore_rotary_settings(settings)
            .map_err(|e| e.to_string())
    }

    pub fn rotary_test_turn_360(
        &mut self,
        axis: RuidaRotaryAxisChannel,
        diameter_mm: f64,
        reverse: bool,
        speed_mm_min: f64,
    ) -> Result<(), String> {
        let snapshot = self
            .runtime
            .rotary_test_turn_360(axis, diameter_mm, reverse, speed_mm_min)
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }
    /// Stage the job for a tick-driven upload. Nothing is transferred here:
    /// the job tick loop advances the upload in bounded steps so stop,
    /// cancel, and status stay reachable between ticks; queueing and the
    /// start command follow automatically once the upload is confirmed.
    pub fn start_job(
        &mut self,
        compiled: &RuidaCompiledJob,
        frame: bool,
    ) -> Result<RuidaRuntimeJob, String> {
        let snapshot = self
            .runtime
            .begin_upload(compiled)
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(self.preparing_job(frame))
    }

    fn preparing_job(&self, frame: bool) -> RuidaRuntimeJob {
        RuidaRuntimeJob {
            // Preparing keeps Stop available but Pause disabled in the UI:
            // the runtime cannot pause an upload, only a running job.
            state: JobState::Preparing,
            started_at: Instant::now(),
            paused_at: None,
            paused_duration: Duration::ZERO,
            acknowledged_phases: 0,
            upload_progress: self.runtime.upload_progress(),
            error_message: None,
            frame,
            ephemeral: true,
            stop_requested: self.stop_requested.clone(),
            focus: None,
        }
    }

    pub fn list_files(&mut self) -> Result<Vec<RuidaStoredFile>, RuidaRuntimeError> {
        self.directory = None;
        let files = self.runtime.list_files()?;
        self.directory = Some((uuid::Uuid::new_v4().to_string(), files.clone()));
        Ok(files)
    }

    pub fn directory_id(&self) -> String {
        self.directory
            .as_ref()
            .map(|(id, _)| id.clone())
            .unwrap_or_default()
    }

    fn confirmed_directory(&self, id: &str) -> Result<&[RuidaStoredFile], RuidaRuntimeError> {
        self.directory
            .as_ref()
            .filter(|(expected, _)| expected == id)
            .map(|(_, files)| files.as_slice())
            .ok_or_else(|| beambench_ruida::RuidaTransferError::DirectoryChanged.into())
    }

    pub fn watch_storage_stop(&mut self, generation: Arc<AtomicU64>, before: u64) {
        self.runtime.watch_storage_stop(generation, before);
    }

    /// Send a compiled job to controller flash memory under a persistent 1–8
    /// character filename without auto-starting it.
    pub fn send_job(
        &mut self,
        compiled: &RuidaCompiledJob,
        name: &str,
        overwrite: bool,
    ) -> Result<RuidaUploadReceipt, RuidaRuntimeError> {
        self.directory = None;
        let receipt = self.runtime.send_job(compiled, name, overwrite)?;
        let snapshot = self.runtime.snapshot();
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(receipt)
    }

    /// Validate a swizzled `.rd` file and upload it to controller flash memory
    /// under a persistent 1–8 character filename without auto-starting it.
    pub fn upload_rd_file(
        &mut self,
        rd_bytes: &[u8],
        name: &str,
        overwrite: bool,
        bed_bounds_mm: Option<(f64, f64)>,
    ) -> Result<RuidaUploadReceipt, RuidaRuntimeError> {
        self.directory = None;
        let receipt = self
            .runtime
            .upload_rd_file(rd_bytes, name, overwrite, bed_bounds_mm)?;
        let snapshot = self.runtime.snapshot();
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(receipt)
    }

    /// Select and start an existing persistent controller file by 1-based
    /// index. Tracks completion or cancellation without deleting the file.
    pub fn run_stored_file(
        &mut self,
        index: u16,
        id: &str,
    ) -> Result<RuidaRuntimeJob, RuidaRuntimeError> {
        let confirmed = self.confirmed_directory(id)?.to_vec();
        self.directory = None;
        let snapshot = self.runtime.run_stored_file(&confirmed, index)?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(RuidaRuntimeJob {
            state: JobState::Running,
            started_at: Instant::now(),
            paused_at: None,
            paused_duration: Duration::ZERO,
            acknowledged_phases: 3,
            upload_progress: None,
            error_message: None,
            frame: false,
            ephemeral: false,
            focus: None,
            stop_requested: self.stop_requested.clone(),
        })
    }

    pub fn delete_stored_files_bottom_up(
        &mut self,
        indices: &[u16],
        id: &str,
    ) -> Result<Vec<u16>, RuidaRuntimeError> {
        let confirmed = self.confirmed_directory(id)?.to_vec();
        self.directory = None;
        self.runtime
            .delete_stored_files_bottom_up(&confirmed, indices)
    }

    pub fn is_uploading(&self) -> bool {
        self.runtime.phase() == RuidaRuntimePhase::Uploading
    }

    pub fn upload_progress(&self) -> Option<(usize, usize)> {
        self.runtime.upload_progress()
    }

    pub fn advance_upload(&mut self) -> Result<(), String> {
        let snapshot = self
            .runtime
            .advance_upload()
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    /// Queue the confirmed upload and issue the start command (bounded phase
    /// confirmations, a couple of seconds worst case).
    pub fn queue_and_start(&mut self) -> Result<(), String> {
        self.queue_verified(None)
    }

    fn queue_verified(&mut self, focus: Option<&focus::Sequence>) -> Result<(), String> {
        if let Err(error) = self.runtime.queue_uploaded() {
            // Receipt inspection can fail before selection. Only this phase
            // proves no start was issued. Preserve ambiguous recovery states.
            if self.runtime.phase() == RuidaRuntimePhase::Uploaded
                && let Err(cleanup) = self.delete_terminal_job()
            {
                return Err(format!(
                    "{error}. Could not verify and remove the upload: {cleanup}. Reconnect before trying again."
                ));
            }
            return Err(error.to_string());
        }
        if let Some(sequence) = focus
            && let Err(error) = sequence.verify(self)
        {
            self.delete_terminal_job()
                .map_err(|cleanup| format!("{error}. Upload cleanup: {cleanup}"))?;
            return Err(error);
        }
        let snapshot = self.runtime.start().map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    fn abort_upload(&mut self) -> Result<(), String> {
        let snapshot = self
            .runtime
            .abort_upload()
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    pub fn pause_job(&mut self) -> Result<(), String> {
        let snapshot = self.runtime.pause().map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    pub fn resume_job(&mut self) -> Result<(), String> {
        let snapshot = self.runtime.resume().map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    pub fn stop_job(&mut self) -> Result<(), String> {
        self.clear_transport_stop();
        if self.is_uploading() {
            return self.abort_upload();
        }
        let result = self.runtime.stop();
        self.take_stop_result(result)
    }

    fn take_stop_result(
        &mut self,
        result: Result<RuidaRuntimeSnapshot, RuidaRuntimeError>,
    ) -> Result<(), String> {
        self.machine_status = machine_status_from_snapshot(&self.runtime.snapshot());
        if result.is_ok() {
            self.moving_focus_table = false;
        }
        result.map(|_| ()).map_err(|error| error.to_string())
    }

    /// A job was started and nothing has confirmed yet that it ended.
    pub fn may_still_work(&self) -> bool {
        self.moving_focus_table || self.runtime.snapshot().output_may_be_active
    }

    /// The user pressed Emergency Stop: send Stop even if the laser looked idle
    /// or runs something that Beam Bench did not start. `unconfirmed` is
    /// called once if the laser takes long to answer, while this keeps trying.
    pub fn emergency_stop_now(&mut self, unconfirmed: &mut dyn FnMut(&str)) -> Result<(), String> {
        /// Added to the wait of the first Stop. Some controllers are silent
        /// for a few seconds while they stop and take the head back.
        const LATE_ANSWER_WAIT: Duration = Duration::from_secs(4);
        match self.runtime.phase() {
            RuidaRuntimePhase::Disconnected => return Ok(()),
            // Until the upload is closed, the laser takes Stop for file data.
            RuidaRuntimePhase::Uploading => self.stop_job()?,
            _ => {}
        }
        if let Err(error) = self.stop_job() {
            if self.runtime.phase() != RuidaRuntimePhase::Stopping {
                return Err(error);
            }
            unconfirmed(&error);
            let result = self.runtime.wait_for_stop(LATE_ANSWER_WAIT);
            self.take_stop_result(result)?;
        }
        self.clean_up_ended_job();
        Ok(())
    }

    /// The job has ended, so a file that could not be removed is no reason
    /// to report a failure.
    fn clean_up_ended_job(&mut self) {
        if !(matches!(
            self.runtime.phase(),
            RuidaRuntimePhase::Completed | RuidaRuntimePhase::Stopped
        ) || (self.runtime.is_active_job_ephemeral()
            && matches!(
                self.runtime.phase(),
                RuidaRuntimePhase::Uploaded | RuidaRuntimePhase::Queued
            )))
        {
            return;
        }
        self.last_cleanup = Some(Instant::now());
        let cleanup = if self.runtime.is_active_job_ephemeral() {
            self.delete_terminal_job()
        } else {
            self.finish_stored_file_run()
        };
        if let Err(error) = cleanup {
            tracing::warn!(%error, "could not remove the last job from the Ruida controller");
        }
    }

    /// Stop and release what Beam Bench started. Work it did not start is left
    /// alone: this also runs on Disconnect and when the connection is lost.
    pub fn emergency_stop(&mut self) -> Result<(), String> {
        self.clear_transport_stop();
        match self.runtime.phase() {
            RuidaRuntimePhase::Starting
            | RuidaRuntimePhase::Running
            | RuidaRuntimePhase::Pausing
            | RuidaRuntimePhase::Paused
            | RuidaRuntimePhase::Resuming
            | RuidaRuntimePhase::CompletionVerifying
            | RuidaRuntimePhase::Stopping => {
                self.stop_job()?;
                self.clean_up_ended_job();
                Ok(())
            }
            RuidaRuntimePhase::RecoveryRequired if self.may_still_work() => {
                self.stop_job()?;
                self.clean_up_ended_job();
                Ok(())
            }
            // A staged upload never starts motion; abort it and clean up.
            RuidaRuntimePhase::Uploading => self.abort_upload(),
            RuidaRuntimePhase::Uploaded
            | RuidaRuntimePhase::Queued
            | RuidaRuntimePhase::Completed
            | RuidaRuntimePhase::Stopped => {
                if self.runtime.is_active_job_ephemeral() {
                    self.delete_terminal_job()
                } else {
                    self.finish_stored_file_run()
                }
            }
            RuidaRuntimePhase::Ready | RuidaRuntimePhase::Disconnected => Ok(()),
            RuidaRuntimePhase::ManualMotion if self.moving_focus_table => self.stop_job(),
            RuidaRuntimePhase::ManualMotion => Err(
                "Ruida manual motion has no verified software abort command; use the machine's physical stop"
                    .to_string(),
            ),
            RuidaRuntimePhase::BusyUnowned => Err(
                "Ruida reports controller activity that Beam Bench did not start; use the machine's physical stop"
                    .to_string(),
            ),
            RuidaRuntimePhase::RecoveryRequired => Err(
                "Ruida could not confirm a software stop; use the machine's physical stop".to_string(),
            ),
        }
    }

    fn delete_terminal_job(&mut self) -> Result<(), String> {
        let snapshot = self
            .runtime
            .delete_uploaded()
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    fn finish_stored_file_run(&mut self) -> Result<(), String> {
        let snapshot = self
            .runtime
            .finish_stored_file_run()
            .map_err(|error| error.to_string())?;
        self.machine_status = machine_status_from_snapshot(&snapshot);
        Ok(())
    }

    pub fn disconnect(&mut self) -> Result<(), String> {
        self.emergency_stop()?;
        self.connected = false;
        self.machine_status = MachineStatus::default();
        Ok(())
    }
}

pub struct RuidaRuntimeJob {
    state: JobState,
    started_at: Instant,
    paused_at: Option<Instant>,
    paused_duration: Duration,
    acknowledged_phases: usize,
    upload_progress: Option<(usize, usize)>,
    error_message: Option<String>,
    frame: bool,
    ephemeral: bool,
    focus: Option<Box<focus::Sequence>>,
    stop_requested: Option<Arc<AtomicBool>>,
}

impl RuidaRuntimeJob {
    const TOTAL_PHASES: usize = 4;

    pub fn stop_flag(&self) -> Option<Arc<AtomicBool>> {
        self.stop_requested.clone()
    }

    pub fn request_stop(&self) {
        if let Some(flag) = &self.stop_requested {
            flag.store(true, Ordering::Release);
        }
    }

    pub fn tick(&mut self, session: &mut RuidaRuntimeSession) -> JobProgress {
        if !matches!(
            self.state,
            JobState::Preparing | JobState::Running | JobState::Paused
        ) {
            return self.progress();
        }
        // The Stop caller sets the transport flag before waiting for
        // the job/session locks. Leave the job and upload cursor in place
        // for that caller instead of treating the cut-short I/O as a loss.
        if session.transport_interrupted() {
            return self.progress();
        }
        if session.runtime.phase() == RuidaRuntimePhase::RecoveryRequired {
            self.state = JobState::Failed;
            self.error_message =
                Some("Ruida requires recovery. Check the machine and reconnect.".into());
            return self.progress();
        }
        // Stop without an owned file returns the controller to Ready. Do
        // not let that look like permission to begin the next focus stage.
        if self.focus.is_some() && session.runtime.phase() == RuidaRuntimePhase::Stopping {
            match session.poll() {
                Ok(snapshot) if snapshot.phase == RuidaRuntimePhase::Ready => {
                    session.moving_focus_table = false;
                    self.state = JobState::Cancelled;
                }
                Ok(snapshot) if snapshot.phase == RuidaRuntimePhase::Stopped => {
                    session.moving_focus_table = false;
                    self.finish_cancelled(session);
                }
                Ok(_) => {}
                Err(error) => {
                    self.state = JobState::Failed;
                    self.error_message = Some(error);
                }
            }
            return self.progress();
        }
        if let Some(sequence) = &mut self.focus
            && self.state == JobState::Preparing
            && !session.is_uploading()
        {
            match sequence.advance(session) {
                Err(_) if session.transport_interrupted() => return self.progress(),
                Ok(true) => self.state = JobState::Completed,
                Ok(false) => self.upload_progress = session.upload_progress(),
                Err(error) => {
                    self.state = JobState::Failed;
                    self.error_message = Some(if sequence.moving.is_some() {
                        match session.stop_job() {
                            Ok(()) => format!(
                                "{error}. Ruida focus sequence stopped. Check the table height."
                            ),
                            Err(stop) => format!(
                                "{error}. Stop unconfirmed ({stop}). Use the physical stop."
                            ),
                        }
                    } else {
                        error
                    });
                }
            }
            return self.progress();
        }
        // While the upload is staged, each tick advances it by a bounded
        // number of chunk exchanges; once controller storage confirms the
        // file, the same tick queues it and issues the start command.
        if session.is_uploading() {
            if let Err(error) = session.advance_upload() {
                if session.transport_interrupted() {
                    return self.progress();
                }
                self.state = JobState::Failed;
                self.error_message = Some(error);
                return self.progress();
            }
            self.upload_progress = session.upload_progress();
            if !session.is_uploading() {
                if let Err(error) = session.queue_verified(self.focus.as_deref()) {
                    if session.transport_interrupted() {
                        return self.progress();
                    }
                    self.state = JobState::Failed;
                    self.error_message = Some(error);
                } else {
                    self.state = JobState::Running;
                    self.acknowledged_phases = 3;
                    self.upload_progress = None;
                }
            }
            return self.progress();
        }
        match session.poll() {
            Err(_) if session.transport_interrupted() => return self.progress(),
            Ok(snapshot) => match snapshot.phase {
                RuidaRuntimePhase::Completed => {
                    self.state = JobState::Completed;
                    self.acknowledged_phases = Self::TOTAL_PHASES;
                    let cleanup = if self.ephemeral {
                        session.delete_terminal_job()
                    } else {
                        session.finish_stored_file_run()
                    };
                    if let Some(sequence) = &mut self.focus {
                        if let Err(error) = cleanup {
                            self.state = JobState::Failed;
                            self.error_message = Some(format!("Ruida focus sequence stopped. File cleanup failed: {error}"));
                        } else {
                            sequence.finished += 1;
                            self.state = JobState::Preparing;
                            self.acknowledged_phases = 0;
                        }
                    } else if let Err(error) = cleanup {
                        self.error_message = Some(format!(
                            "Job completed but controller-file cleanup failed: {error}"
                        ));
                    }
                }
                RuidaRuntimePhase::Paused => self.state = JobState::Paused,
                RuidaRuntimePhase::Starting
                | RuidaRuntimePhase::Running
                | RuidaRuntimePhase::Pausing
                | RuidaRuntimePhase::Resuming
                | RuidaRuntimePhase::CompletionVerifying
                // The laser has not confirmed Stop yet. The session keeps
                // asking, and sends it again if the laser still works.
                | RuidaRuntimePhase::Stopping => self.state = JobState::Running,
                RuidaRuntimePhase::Stopped => self.finish_cancelled(session),
                RuidaRuntimePhase::RecoveryRequired => {
                    self.state = JobState::Failed;
                    self.error_message = snapshot
                        .recovery_reason
                        .map(|reason| {
                            format!(
                                "Ruida recovery required: {reason:?}. If the machine is still moving, use its physical stop, then reconnect."
                            )
                        });
                }
                phase => {
                    self.state = JobState::Failed;
                    self.error_message = Some(format!(
                        "Ruida job entered unexpected runtime phase {phase:?}"
                    ));
                }
            },
            Err(error) => {
                self.state = JobState::Failed;
                self.error_message = Some(error);
            }
        }
        self.progress()
    }

    pub fn pause(&mut self, session: &mut RuidaRuntimeSession) -> Result<JobProgress, String> {
        if session.is_uploading() {
            return Err(
                "The job file is still uploading to the controller; stop the job instead of pausing"
                    .to_string(),
            );
        }
        session.pause_job()?;
        self.paused_at.get_or_insert_with(Instant::now);
        self.state = JobState::Paused;
        Ok(self.progress())
    }

    pub fn resume(&mut self, session: &mut RuidaRuntimeSession) -> Result<JobProgress, String> {
        session.resume_job()?;
        if let Some(paused_at) = self.paused_at.take() {
            self.paused_duration += paused_at.elapsed();
        }
        self.state = JobState::Running;
        Ok(self.progress())
    }

    pub fn cancel(&mut self, session: &mut RuidaRuntimeSession) -> Result<JobProgress, String> {
        self.request_stop();
        let was_uploading = session.is_uploading();
        session.stop_job()?;
        if was_uploading
            || (self.focus.is_some() && session.runtime.phase() == RuidaRuntimePhase::Ready)
        {
            // The abort already deleted the truncated file and returned the
            // runtime to Ready; a second delete would be an invalid phase.
            self.state = JobState::Cancelled;
            self.acknowledged_phases = Self::TOTAL_PHASES;
            self.upload_progress = None;
        } else {
            self.finish_cancelled(session);
        }
        Ok(self.progress())
    }

    /// The laser confirmed Stop.
    fn finish_cancelled(&mut self, session: &mut RuidaRuntimeSession) {
        self.state = JobState::Cancelled;
        self.acknowledged_phases = Self::TOTAL_PHASES;
        self.upload_progress = None;
        // Persistent stored-file runs must never delete the user's file.
        let cleanup = if self.ephemeral {
            session.delete_terminal_job()
        } else {
            session.finish_stored_file_run()
        };
        if let Err(error) = cleanup {
            self.error_message = Some(format!(
                "Job stopped but controller-file cleanup failed: {error}"
            ));
        }
    }

    pub fn progress(&self) -> JobProgress {
        // During the staged upload, report chunk-level progress; afterwards
        // fall back to the coarse lifecycle phases.
        let (total, acknowledged) = if let Some(sequence) = &self.focus {
            let (total, completed) = sequence.progress();
            (
                total,
                if self.state == JobState::Completed {
                    total
                } else {
                    completed
                },
            )
        } else {
            match self.upload_progress {
                Some((acknowledged, total)) => (total.max(1), acknowledged),
                None => (Self::TOTAL_PHASES, self.acknowledged_phases),
            }
        };
        JobProgress {
            state: self.state,
            total_lines: total,
            queued_lines: total.saturating_sub(acknowledged),
            sent_lines: acknowledged,
            acknowledged_lines: acknowledged,
            elapsed_secs: self.active_elapsed_secs(),
            estimated_remaining_secs: 0.0,
            buffer_fill_bytes: 0,
            error_message: self.error_message.clone(),
            buckets: Vec::new(),
            continuous_frame: None,
            grbl_pause: None,
            depth_pass: None,
            planned_laser_source: None,
            resent_line_batches: 0,
            part: None,
        }
    }

    pub const fn is_frame(&self) -> bool {
        self.frame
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

fn machine_status_from_snapshot(snapshot: &RuidaRuntimeSnapshot) -> MachineStatus {
    let run_state = match snapshot.phase {
        RuidaRuntimePhase::Ready
        | RuidaRuntimePhase::Uploaded
        | RuidaRuntimePhase::Queued
        | RuidaRuntimePhase::Completed
        | RuidaRuntimePhase::Stopped => MachineRunState::Idle,
        RuidaRuntimePhase::Paused => MachineRunState::Hold,
        RuidaRuntimePhase::ManualMotion => MachineRunState::Jog,
        RuidaRuntimePhase::RecoveryRequired => MachineRunState::Alarm,
        RuidaRuntimePhase::Uploading => MachineRunState::Run,
        RuidaRuntimePhase::BusyUnowned => MachineRunState::Unknown,
        RuidaRuntimePhase::Disconnected => MachineRunState::Sleep,
        RuidaRuntimePhase::Starting
        | RuidaRuntimePhase::Running
        | RuidaRuntimePhase::Pausing
        | RuidaRuntimePhase::Resuming
        | RuidaRuntimePhase::CompletionVerifying
        | RuidaRuntimePhase::Stopping => MachineRunState::Run,
    };
    let position = snapshot
        .position_micrometres
        .map(|pos| MachinePosition {
            x: f64::from(pos.x) / 1_000.0,
            y: f64::from(pos.y) / 1_000.0,
            z: f64::from(pos.z) / 1_000.0,
        })
        .unwrap_or_default();
    MachineStatus {
        run_state,
        machine_position: position,
        work_position: position,
        feed_rate: 0.0,
        spindle_speed: if snapshot.output_may_be_active {
            1.0
        } else {
            0.0
        },
        feed_override: 100,
        spindle_override: 100,
        rapid_override: 100,
        pin_states: String::new(),
        run_substate: None,
        machine_position_unavailable: snapshot.position_micrometres.is_none(),
        work_position_unavailable: snapshot.position_micrometres.is_none(),
        position_unavailable: snapshot.position_micrometres.is_none(),
        spindle_enabled: None,
        invalid_spindle_speed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_ruida::{
        RuidaCompilationConfig, RuidaVirtualUsbPort, compile_ruida_storage_sentinel,
    };

    #[test]
    fn usb_stop_during_upload_keeps_the_cursor_for_verified_cleanup() {
        for phase in ["announcement", "chunk", "running"] {
            let ready = Arc::new(AtomicBool::new(true));
            let port = RuidaVirtualUsbPort::rdc6442s().with_cts_line(ready.clone());
            let mut session = RuidaRuntimeSession::connect_usb(
                RuidaUsbTransport::new(port).with_write_timeout(Duration::from_secs(5)),
                "virtual".into(),
            )
            .unwrap();
            let sentinel =
                compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
            let mut job = session.start_job(&sentinel, false).unwrap();
            if phase == "chunk" {
                job.tick(&mut session);
                assert!(session.is_uploading());
            } else if phase == "running" {
                for _ in 0..16 {
                    if job.tick(&mut session).state == JobState::Running {
                        break;
                    }
                }
                assert_eq!(job.progress().state, JobState::Running);
            }
            let trigger = job.stop_flag().unwrap();
            let before = job.progress().state;
            ready.store(false, Ordering::Release);
            let signal = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(25));
                trigger.store(true, Ordering::Release);
            });
            let progress = job.tick(&mut session);
            signal.join().unwrap();
            ready.store(true, Ordering::Release);
            assert_eq!(progress.state, before, "{phase} {progress:?}");
            assert_eq!(job.cancel(&mut session).unwrap().state, JobState::Cancelled);
            assert_eq!(session.runtime.phase(), RuidaRuntimePhase::Ready);
            assert!(session.list_files().unwrap().is_empty());
            let mut next = session.start_job(&sentinel, false).unwrap();
            next.cancel(&mut session).unwrap();
        }
    }

    #[test]
    fn ruida_status_preserves_controller_coordinates_at_either_end_of_the_bed() {
        let port = RuidaVirtualUsbPort::rdc6442s();
        let session =
            RuidaRuntimeSession::connect_usb(RuidaUsbTransport::new(port), "/dev/ttyUSB0".into())
                .unwrap();
        let mut snapshot = session.runtime.snapshot();
        for y in [0, 1_000_000, -1_250] {
            snapshot.position_micrometres.as_mut().unwrap().y = y;
            let status = machine_status_from_snapshot(&snapshot);
            assert!(!status.position_unavailable);
            assert_eq!(status.machine_position.y, f64::from(y) / 1000.0);
            assert_eq!(status.machine_position, status.work_position);
        }
    }

    #[test]
    fn usb_session_stop_flag_interrupts_stalled_poll_and_delivers_stop() {
        let cts_ready = Arc::new(AtomicBool::new(true));
        let port = RuidaVirtualUsbPort::rdc6442s().with_cts_line(Arc::clone(&cts_ready));
        let transport = RuidaUsbTransport::new(port).with_write_timeout(Duration::from_secs(5));
        let mut session = RuidaRuntimeSession::connect_usb(transport, "/dev/ttyUSB0".to_string())
            .expect("connect virtual USB Ruida session");

        let mut no_position = session.runtime.snapshot();
        no_position.position_micrometres = None;
        let status = machine_status_from_snapshot(&no_position);
        assert_eq!(status.run_state, MachineRunState::Idle);
        assert!(status.position_unavailable);

        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
        let mut job = session.start_job(&sentinel, false).expect("stage upload");
        while job.progress().state == JobState::Preparing {
            job.tick(&mut session);
        }
        assert_eq!(job.progress().state, JobState::Running);

        let stop_flag = job
            .stop_flag()
            .expect("USB Ruida job exposes interruptible stop flag");

        // Stall CTS before the next status poll, then flip stop_flag from another thread.
        cts_ready.store(false, Ordering::Release);
        let trigger = Arc::clone(&stop_flag);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            trigger.store(true, Ordering::Release);
        });

        let started = Instant::now();
        let poll_err = session
            .poll()
            .expect_err("stalled USB status poll must abort on stop_flag");
        let elapsed = started.elapsed();
        handle.join().expect("trigger thread");
        assert!(
            elapsed < Duration::from_millis(200),
            "stop_flag took too long to interrupt stalled USB poll: {elapsed:?}"
        );
        assert!(
            poll_err.contains("aborted by Stop"),
            "unexpected poll error: {poll_err}"
        );

        // Once CTS recovers, cancel() clears stop_flag and confirms the Stop command.
        cts_ready.store(true, Ordering::Release);
        let cancelled = job
            .cancel(&mut session)
            .expect("cancel must clear stop_flag and deliver Stop");
        assert_eq!(cancelled.state, JobState::Cancelled);
    }

    #[test]
    fn a_job_file_left_behind_after_stop_does_not_block_the_next_job() {
        let transport = RuidaUsbTransport::new(RuidaVirtualUsbPort::rdc6442s());
        let mut session = RuidaRuntimeSession::connect_usb(transport, "/dev/ttyUSB0".to_string())
            .expect("connect virtual USB Ruida session");
        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
        let mut job = session.start_job(&sentinel, false).expect("stage upload");
        while job.progress().state == JobState::Preparing {
            job.tick(&mut session);
        }
        // Stopped, but its file is still on the controller.
        session.runtime.stop().unwrap();
        assert!(session.start_job(&sentinel, false).is_err());

        // Not on every poll.
        session.last_cleanup = Some(Instant::now());
        session.poll_between_jobs().unwrap();
        assert_eq!(session.runtime.phase(), RuidaRuntimePhase::Stopped);
        session.last_cleanup = Instant::now().checked_sub(RuidaRuntimeSession::CLEANUP_INTERVAL);
        session.poll_between_jobs().unwrap();
        session
            .start_job(&sentinel, false)
            .expect("the next job can start");
    }

    #[test]
    fn usb_emergency_stop_fails_closed_within_bounded_time_when_cts_stays_low() {
        let cts_ready = Arc::new(AtomicBool::new(true));
        let port = RuidaVirtualUsbPort::rdc6442s().with_cts_line(Arc::clone(&cts_ready));
        let transport = RuidaUsbTransport::new(port).with_write_timeout(Duration::from_millis(80));
        let mut session = RuidaRuntimeSession::connect_usb(transport, "/dev/ttyUSB0".to_string())
            .expect("connect virtual USB Ruida session");

        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
        let mut job = session.start_job(&sentinel, false).expect("stage upload");
        while job.progress().state == JobState::Preparing {
            job.tick(&mut session);
        }
        assert_eq!(job.progress().state, JobState::Running);

        // Permanently stall CTS and verify emergency_stop fails closed without
        // hanging. It retries for about two seconds first.
        cts_ready.store(false, Ordering::Release);
        let started = Instant::now();
        let err = session
            .emergency_stop()
            .expect_err("emergency_stop must fail closed when CTS stays low");
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(4),
            "emergency_stop hung on permanently low CTS: {elapsed:?}"
        );
        assert!(
            err.contains("timed out waiting for CTS"),
            "unexpected emergency_stop error: {err}"
        );
    }
}
