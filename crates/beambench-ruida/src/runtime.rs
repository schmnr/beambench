use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use thiserror::Error;

use crate::{
    MACHINE_STATUS_JOB_RUNNING, MACHINE_STATUS_MOVING, MACHINE_STATUS_PART_END,
    MEMORY_ROTATE_DIAMETER, MEMORY_ROTATE_PULSE, MEMORY_SYSTEM_SETTINGS, MEMORY_U_AXIS_CONTROL,
    RuidaCompatibilityTarget, RuidaCompiledJob, RuidaJogAxis, RuidaPositionMicrometres,
    RuidaProcessAction, RuidaRotaryAxisChannel, RuidaRotaryReadback, RuidaRotarySettings,
    RuidaSettingValue, RuidaStorageClient, RuidaStoredFile, RuidaTransferConfig,
    RuidaTransferError, RuidaTransport, RuidaUploadProgress, RuidaUploadReceipt,
    SYSTEM_SETTINGS_ROTARY_ENABLE_BIT, U_AXIS_CONTROL_ENABLE_BIT, absolute_move_command,
    home_xy_command, jog_speed_command, process_control_command, relative_jog_command,
    transport::{RuidaUploadCursor, RuidaUploadStep},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuidaRuntimeConfig {
    pub status_confirmation_attempts: u8,
    pub status_confirmation_delay: Duration,
    /// How long a controller may leave status questions unanswered before the
    /// connection counts as lost. A busy one can be silent for a few seconds.
    pub answer_patience: Duration,
    /// The same while homing, which some controllers finish before they answer.
    pub homing_answer_patience: Duration,
    /// How long one [`RuidaRuntime::stop`] call waits for the laser to stop.
    pub stop_wait: Duration,
    /// How often Stop is sent again to a laser that has not confirmed it.
    pub stop_repeat: Duration,
    /// How long an unconfirmed Stop is followed up by later polls.
    pub stop_patience: Duration,
}

impl Default for RuidaRuntimeConfig {
    fn default() -> Self {
        Self {
            status_confirmation_attempts: 20,
            status_confirmation_delay: Duration::from_millis(100),
            answer_patience: Duration::from_secs(10),
            homing_answer_patience: Duration::from_secs(90),
            stop_wait: Duration::from_secs(2),
            stop_repeat: Duration::from_secs(1),
            stop_patience: Duration::from_secs(15),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RuidaRuntimePhase {
    #[default]
    Disconnected,
    Ready,
    BusyUnowned,
    Uploading,
    Uploaded,
    Queued,
    Starting,
    Running,
    Pausing,
    Paused,
    Resuming,
    CompletionVerifying,
    Completed,
    ManualMotion,
    Stopping,
    Stopped,
    RecoveryRequired,
}

impl RuidaRuntimePhase {
    const fn owns_active_job(self) -> bool {
        matches!(
            self,
            Self::Starting
                | Self::Running
                | Self::Pausing
                | Self::Paused
                | Self::Resuming
                | Self::CompletionVerifying
                | Self::Stopping
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuidaRecoveryReason {
    AmbiguousCommand { action: &'static str },
    StatusUnavailable,
    UnknownStatusBits { raw: u64, unknown: u64 },
    UnexpectedIdle,
    UnexpectedControllerActivity,
    ConfirmationTimeout { action: &'static str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuidaRuntimeSnapshot {
    pub phase: RuidaRuntimePhase,
    pub controller_card_id: Option<u64>,
    pub raw_machine_status: Option<u64>,
    pub position_micrometres: Option<RuidaPositionMicrometres>,
    pub file: Option<RuidaStoredFile>,
    /// True while controller-native state says an owned job may still emit.
    /// This deliberately does not claim the tube is firing at this instant and
    /// remains true when a previously issued start has no confirmed terminal state.
    pub output_may_be_active: bool,
    pub completion_confirmed: bool,
    pub stop_confirmed: bool,
    pub recovery_reason: Option<RuidaRecoveryReason>,
}

#[derive(Debug, Error)]
pub enum RuidaRuntimeError {
    #[error(transparent)]
    Transfer(#[from] RuidaTransferError),
    #[error("Ruida runtime status_confirmation_attempts must be at least one")]
    InvalidConfirmationLimit,
    #[error("Ruida cannot {action} while its runtime phase is {phase:?}")]
    InvalidPhase {
        action: &'static str,
        phase: RuidaRuntimePhase,
    },
    #[error("Ruida controller returned unknown machine-status bits {unknown:#x} in {raw:#x}")]
    UnknownStatusBits { raw: u64, unknown: u64 },
    #[error("Ruida controller became idle without a part-end or requested stop transition")]
    UnexpectedIdle,
    #[error("Ruida controller became active before Beam Bench issued a start command")]
    UnexpectedControllerActivity,
    #[error("Ruida controller did not confirm {action} within the bounded status window")]
    ConfirmationTimeout { action: &'static str },
    #[error("Ruida controller already contains a file named {0}")]
    DuplicateFile(String),
    #[error("Ruida controller file at index {index} was not found")]
    FileNotFound { index: u16 },
    #[error("Ruida jog requires a finite non-zero motion distance")]
    InvalidJogVector,
    #[error("Ruida absolute move requires finite positive bed dimensions")]
    InvalidBedDimensions,
    #[error(
        "Ruida absolute move target ({x_mm:.2} mm, {y_mm:.2} mm) is outside the bed bounds (0..={bed_width_mm:.2} mm, 0..={bed_height_mm:.2} mm)"
    )]
    PositionOutOfBounds {
        x_mm: f64,
        y_mm: f64,
        bed_width_mm: f64,
        bed_height_mm: f64,
    },
    #[error(
        "The absolute table move requires a Z or U target within the controller's known travel range"
    )]
    InvalidTableTarget,
    #[error("Ruida rotary settings invalid: {reason}")]
    InvalidRotarySettings { reason: &'static str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RuidaJobOwnership {
    /// Ephemeral `BB*` slot uploaded for immediate Start/Frame; auto-deleted on
    /// terminal completion/cancel.
    Ephemeral(RuidaUploadReceipt),
    /// Persistent file stored on controller flash; NEVER auto-deleted.
    StoredFile(RuidaStoredFile),
}

#[derive(Debug)]
pub struct RuidaRuntime<I> {
    storage: RuidaStorageClient<I>,
    config: RuidaRuntimeConfig,
    phase: RuidaRuntimePhase,
    raw_machine_status: Option<u64>,
    position_micrometres: Option<RuidaPositionMicrometres>,
    ownership: Option<RuidaJobOwnership>,
    observed_active: bool,
    observed_part_end: bool,
    owned_output_unresolved: bool,
    recovery_reason: Option<RuidaRecoveryReason>,
    active_upload: Option<ActiveUpload>,
    /// Since when status questions have gone unanswered.
    silent_since: Option<Instant>,
    homing: bool,
    stop_request: Option<StopRequest>,
    /// Why the laser could not be asked whether it has stopped.
    stop_error: Option<RuidaTransferError>,
}

/// A Stop that the laser has not confirmed yet.
#[derive(Debug, Clone, Copy)]
struct StopRequest {
    since: Instant,
    last_sent: Option<Instant>,
    /// The laser took the command. Without this an idle laser proves nothing:
    /// it may have taken a Start that it has not begun to carry out.
    taken: bool,
}

#[derive(Debug)]
struct ActiveUpload {
    job: RuidaCompiledJob,
    cursor: RuidaUploadCursor,
}

/// Acknowledged data chunks per [`RuidaRuntime::advance_upload`] call. Each
/// chunk is one stop-and-wait exchange, so this bounds how long one advance
/// (and therefore one service tick holding the session lock) can take.
const UPLOAD_CHUNKS_PER_ADVANCE: usize = 2;

impl<I: RuidaTransport> RuidaRuntime<I> {
    pub fn new(
        io: I,
        transfer_config: RuidaTransferConfig,
        runtime_config: RuidaRuntimeConfig,
    ) -> Result<Self, RuidaRuntimeError> {
        if runtime_config.status_confirmation_attempts == 0 {
            return Err(RuidaRuntimeError::InvalidConfirmationLimit);
        }
        Ok(Self {
            storage: RuidaStorageClient::new(io, transfer_config)?,
            config: runtime_config,
            phase: RuidaRuntimePhase::Disconnected,
            raw_machine_status: None,
            position_micrometres: None,
            ownership: None,
            observed_active: false,
            observed_part_end: false,
            owned_output_unresolved: false,
            recovery_reason: None,
            active_upload: None,
            silent_since: None,
            homing: false,
            stop_request: None,
            stop_error: None,
        })
    }

    pub fn into_inner(self) -> I {
        self.storage.into_inner()
    }

    pub fn io(&self) -> &I {
        self.storage.io()
    }

    pub fn io_mut(&mut self) -> &mut I {
        self.storage.io_mut()
    }

    pub fn transport_stop_flag(&self) -> Option<Arc<AtomicBool>> {
        self.storage.io().stop_flag()
    }

    pub fn request_transport_stop(&self) {
        self.storage.io().request_stop();
    }

    pub fn clear_transport_stop(&self) {
        self.storage.io().clear_stop();
    }

    pub const fn phase(&self) -> RuidaRuntimePhase {
        self.phase
    }

    pub const fn compatibility_target(&self) -> Option<RuidaCompatibilityTarget> {
        self.storage.verified_target()
    }

    pub fn identity_probe(&self) -> Option<&crate::RuidaIdentityProbe> {
        self.storage.identity_probe()
    }

    pub fn receipt(&self) -> Option<&RuidaUploadReceipt> {
        match &self.ownership {
            Some(RuidaJobOwnership::Ephemeral(receipt)) => Some(receipt),
            _ => None,
        }
    }

    /// True when the active or terminal job is an ephemeral `BB*` upload that
    /// should be auto-deleted on completion or cancel. False for persistent
    /// controller files started via [`Self::run_stored_file`].
    pub const fn is_active_job_ephemeral(&self) -> bool {
        matches!(self.ownership, Some(RuidaJobOwnership::Ephemeral(_)))
    }

    pub fn snapshot(&self) -> RuidaRuntimeSnapshot {
        let output_may_be_active = self.owned_output_unresolved
            || self
                .raw_machine_status
                .is_some_and(|status| status & MACHINE_STATUS_JOB_RUNNING != 0);
        let file = match &self.ownership {
            Some(RuidaJobOwnership::Ephemeral(receipt)) => Some(receipt.file().clone()),
            Some(RuidaJobOwnership::StoredFile(file)) => Some(file.clone()),
            None => None,
        };
        RuidaRuntimeSnapshot {
            phase: self.phase,
            controller_card_id: self.storage.verified_card_id(),
            raw_machine_status: self.raw_machine_status,
            position_micrometres: self.position_micrometres,
            file,
            output_may_be_active,
            completion_confirmed: self.phase == RuidaRuntimePhase::Completed,
            stop_confirmed: self.phase == RuidaRuntimePhase::Stopped,
            recovery_reason: self.recovery_reason.clone(),
        }
    }

    pub fn connect(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("connect", &[RuidaRuntimePhase::Disconnected])?;
        self.storage.connect()?;
        let raw = self.read_status()?;
        validate_known_status(raw, self.known_machine_status_bits())?;
        self.phase = if machine_is_active(raw) || machine_is_part_end(raw) {
            RuidaRuntimePhase::BusyUnowned
        } else {
            RuidaRuntimePhase::Ready
        };
        self.refresh_position_nonfatal()?;
        Ok(self.snapshot())
    }

    pub fn upload_job(
        &mut self,
        job: &RuidaCompiledJob,
    ) -> Result<RuidaUploadReceipt, RuidaRuntimeError> {
        self.upload_job_with_progress(job, |_| {})
    }

    pub fn upload_job_with_progress(
        &mut self,
        job: &RuidaCompiledJob,
        progress: impl FnMut(RuidaUploadProgress),
    ) -> Result<RuidaUploadReceipt, RuidaRuntimeError> {
        self.require_phase("upload", &[RuidaRuntimePhase::Ready])?;
        match self.storage.upload_job_with_progress(job, progress) {
            Ok(receipt) => {
                self.ownership = Some(RuidaJobOwnership::Ephemeral(receipt.clone()));
                self.phase = RuidaRuntimePhase::Uploaded;
                Ok(receipt)
            }
            Err(error) => {
                if self.storage.recovery_required() {
                    self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand { action: "upload" });
                }
                Err(error.into())
            }
        }
    }

    /// Validate and stage a resumable upload. Nothing is sent until
    /// [`Self::advance_upload`] is called, so a tick loop can drive the
    /// transfer and keep stop/cancel/status reachable between ticks.
    pub fn begin_upload(
        &mut self,
        job: &RuidaCompiledJob,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("upload", &[RuidaRuntimePhase::Ready])?;
        let cursor = self.storage.begin_upload(job)?;
        self.phase = RuidaRuntimePhase::Uploading;
        self.active_upload = Some(ActiveUpload {
            job: job.clone(),
            cursor,
        });
        Ok(self.snapshot())
    }

    /// Progress of the staged upload as (acknowledged, total) chunks.
    pub fn upload_progress(&self) -> Option<(usize, usize)> {
        self.active_upload.as_ref().map(|active| {
            (
                active.cursor.packets_acknowledged(),
                active.cursor.total_packets(),
            )
        })
    }

    /// Advance the staged upload by a bounded number of chunk exchanges. On
    /// completion the runtime enters Uploaded exactly like the synchronous
    /// path; error ambiguity rules match it too.
    pub fn advance_upload(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("advance an upload", &[RuidaRuntimePhase::Uploading])?;
        let Some(active) = self.active_upload.as_mut() else {
            return Err(RuidaRuntimeError::InvalidPhase {
                action: "advance an upload",
                phase: self.phase,
            });
        };
        let result =
            self.storage
                .advance_upload(&active.job, &mut active.cursor, UPLOAD_CHUNKS_PER_ADVANCE);
        match result {
            Ok(RuidaUploadStep::Pending) => Ok(self.snapshot()),
            Ok(RuidaUploadStep::Complete(receipt)) => {
                self.active_upload = None;
                self.ownership = Some(RuidaJobOwnership::Ephemeral(receipt));
                self.phase = RuidaRuntimePhase::Uploaded;
                Ok(self.snapshot())
            }
            Err(error) if self.aborted_by_stop(&error) && !self.storage.recovery_required() => {
                Ok(self.snapshot())
            }
            Err(error) => {
                self.active_upload = None;
                if self.storage.recovery_required() {
                    self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand { action: "upload" });
                } else {
                    // Nothing owned is executing: an upload never starts
                    // motion, so a failed upload returns to Ready.
                    self.phase = RuidaRuntimePhase::Ready;
                }
                Err(error.into())
            }
        }
    }

    /// Abort a staged upload. The upload never starts motion, so a verified
    /// abort (upload stream closed, truncated file confirmed deleted)
    /// returns the runtime to Ready. If the controller's upload state cannot
    /// be verified clean, the runtime fails closed into RecoveryRequired:
    /// while a transfer is pending the controller consumes every datagram as
    /// file data, so later commands would be silently swallowed.
    pub fn abort_upload(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("abort an upload", &[RuidaRuntimePhase::Uploading])?;
        let active = self
            .active_upload
            .take()
            .expect("uploading phase owns an active upload");
        match self.storage.abort_upload(&active.cursor) {
            Ok(()) => {
                self.phase = RuidaRuntimePhase::Ready;
                Ok(self.snapshot())
            }
            Err(error) => {
                self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand {
                    action: "abort upload",
                });
                Err(error.into())
            }
        }
    }

    pub fn queue_uploaded(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("queue", &[RuidaRuntimePhase::Uploaded])?;
        let Some(RuidaJobOwnership::Ephemeral(receipt)) = self.ownership.clone() else {
            return Err(RuidaRuntimeError::InvalidPhase {
                action: "queue",
                phase: self.phase,
            });
        };
        let file = self.storage.inspect_receipt(&receipt)?;
        if let Err(error) = self.storage.select_file(file.index) {
            self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand { action: "queue" });
            return Err(error.into());
        }
        // Selection must not itself start motion or output.
        if let Err(error) = self.poll_until_answered() {
            if self.phase != RuidaRuntimePhase::RecoveryRequired {
                self.mark_recovery(RuidaRecoveryReason::StatusUnavailable);
            }
            return Err(error);
        }
        if self.phase != RuidaRuntimePhase::Uploaded {
            self.mark_recovery(RuidaRecoveryReason::UnexpectedControllerActivity);
            return Err(RuidaRuntimeError::UnexpectedControllerActivity);
        }
        self.phase = RuidaRuntimePhase::Queued;
        Ok(self.snapshot())
    }

    /// List all files stored in Ruida controller flash memory.
    pub fn list_files(&mut self) -> Result<Vec<RuidaStoredFile>, RuidaRuntimeError> {
        self.require_phase("list controller files", &[RuidaRuntimePhase::Ready])?;
        self.storage.list_files().map_err(Into::into)
    }

    fn require_storage_upload_ready(
        &mut self,
        action: &'static str,
    ) -> Result<(), RuidaRuntimeError> {
        self.require_phase(action, &[RuidaRuntimePhase::Ready])
            .inspect_err(|_| {
                self.storage.clear_storage_stop();
            })
    }

    /// Cancel the next named file upload if a stop arrives during preparation
    /// or transfer, even when the controller session lock is held.
    pub fn watch_storage_stop(&mut self, generation: Arc<AtomicU64>, before: u64) {
        self.storage.watch_storage_stop(generation, before);
    }

    /// Send a compiled job to Ruida controller flash memory under a persistent
    /// 1–8 character filename without auto-starting it.
    ///
    /// Fails closed with [`RuidaRuntimeError::DuplicateFile`] when a file of
    /// the same name already exists and `overwrite` is `false`.
    pub fn send_job(
        &mut self,
        job: &RuidaCompiledJob,
        name: &str,
        overwrite: bool,
    ) -> Result<RuidaUploadReceipt, RuidaRuntimeError> {
        self.require_storage_upload_ready("send job to controller")?;
        match self.storage.upload_named_job(job, name, overwrite) {
            Ok(receipt) => Ok(receipt),
            Err(RuidaTransferError::DuplicateFilename(existing)) => {
                Err(RuidaRuntimeError::DuplicateFile(existing))
            }
            Err(error) => {
                if self.storage.recovery_required() {
                    self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand {
                        action: "send job",
                    });
                }
                Err(error.into())
            }
        }
    }

    /// Validate a swizzled `.rd` file (header, EOF, checksum, bounds) and
    /// upload it to controller flash memory under a persistent 1–8 character
    /// filename without auto-starting it.
    pub fn upload_rd_file(
        &mut self,
        rd_bytes: &[u8],
        name: &str,
        overwrite: bool,
        bed_bounds_mm: Option<(f64, f64)>,
    ) -> Result<RuidaUploadReceipt, RuidaRuntimeError> {
        self.require_storage_upload_ready("upload .rd file")?;
        match self
            .storage
            .upload_rd_file(rd_bytes, name, overwrite, bed_bounds_mm)
        {
            Ok(receipt) => Ok(receipt),
            Err(RuidaTransferError::DuplicateFilename(existing)) => {
                Err(RuidaRuntimeError::DuplicateFile(existing))
            }
            Err(error) => {
                if self.storage.recovery_required() {
                    self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand {
                        action: "upload .rd file",
                    });
                }
                Err(error.into())
            }
        }
    }

    /// Select and start an existing persistent controller file by 1-based
    /// index. The runtime tracks its execution until completion or stop without
    /// deleting the file afterwards.
    pub fn run_stored_file(
        &mut self,
        expected: &[RuidaStoredFile],
        index: u16,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("run stored file", &[RuidaRuntimePhase::Ready])?;
        let files = self.storage.list_files()?;
        if files != expected {
            return Err(RuidaTransferError::DirectoryChanged.into());
        }
        let Some(file) = files.into_iter().find(|entry| entry.index == index) else {
            return Err(RuidaRuntimeError::FileNotFound { index });
        };
        if let Err(error) = self.storage.select_file(file.index) {
            self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand {
                action: "select stored file",
            });
            return Err(error.into());
        }
        // Selection must not itself start motion or output.
        if let Err(error) = self.poll_until_answered() {
            if self.phase != RuidaRuntimePhase::RecoveryRequired {
                self.mark_recovery(RuidaRecoveryReason::StatusUnavailable);
            }
            return Err(error);
        }
        if self.phase != RuidaRuntimePhase::Ready {
            self.mark_recovery(RuidaRecoveryReason::UnexpectedControllerActivity);
            return Err(RuidaRuntimeError::UnexpectedControllerActivity);
        }
        self.ownership = Some(RuidaJobOwnership::StoredFile(file));
        self.phase = RuidaRuntimePhase::Queued;
        self.start()
    }

    /// Return to `Ready` after a persistent stored-file run completes or stops,
    /// leaving the stored file intact in controller flash memory.
    pub fn finish_stored_file_run(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase(
            "finish stored file run",
            &[
                RuidaRuntimePhase::Queued,
                RuidaRuntimePhase::Completed,
                RuidaRuntimePhase::Stopped,
            ],
        )?;
        if !matches!(self.ownership, Some(RuidaJobOwnership::StoredFile(_))) {
            return Err(RuidaRuntimeError::InvalidPhase {
                action: "finish stored file run",
                phase: self.phase,
            });
        }
        self.ownership = None;
        self.raw_machine_status = Some(0);
        self.observed_active = false;
        self.observed_part_end = false;
        self.owned_output_unresolved = false;
        self.phase = RuidaRuntimePhase::Ready;
        Ok(self.snapshot())
    }

    /// Delete multiple stored controller files in descending index order so
    /// controller directory compaction cannot shift remaining target indices.
    pub fn delete_stored_files_bottom_up(
        &mut self,
        expected: &[RuidaStoredFile],
        indices: &[u16],
    ) -> Result<Vec<u16>, RuidaRuntimeError> {
        self.require_phase("delete stored files", &[RuidaRuntimePhase::Ready])?;
        match self.storage.delete_files_bottom_up(indices, expected) {
            Ok(deleted) => Ok(deleted),
            Err(RuidaTransferError::FileNotFound { index }) => {
                Err(RuidaRuntimeError::FileNotFound { index })
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn start(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("start", &[RuidaRuntimePhase::Queued])?;
        self.phase = RuidaRuntimePhase::Starting;
        self.observed_active = false;
        self.observed_part_end = false;
        self.owned_output_unresolved = true;
        // Start is sent once. If its answer is missing, the laser may be
        // running all the same, and says so itself.
        let unanswered =
            match self.send_command(&process_control_command(RuidaProcessAction::Start)) {
                Ok(()) => None,
                Err(error) if error.is_unanswered() => Some(error),
                Err(error) => {
                    self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand { action: "start" });
                    return Err(error.into());
                }
            };
        let result = self.wait_for_phase("start", RuidaRuntimePhase::Running);
        match (result, unanswered) {
            (Err(_), Some(error)) => {
                self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand { action: "start" });
                Err(error.into())
            }
            (result, _) => result,
        }
    }

    pub fn pause(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("pause", &[RuidaRuntimePhase::Running])?;
        self.phase = RuidaRuntimePhase::Pausing;
        self.send_job_control(RuidaProcessAction::Pause, RuidaRuntimePhase::Running)?;
        self.wait_for_job_control(
            "pause",
            RuidaRuntimePhase::Paused,
            RuidaRuntimePhase::Running,
        )
    }

    pub fn resume(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("resume", &[RuidaRuntimePhase::Paused])?;
        self.phase = RuidaRuntimePhase::Resuming;
        self.send_job_control(RuidaProcessAction::Resume, RuidaRuntimePhase::Paused)?;
        self.wait_for_job_control(
            "resume",
            RuidaRuntimePhase::Running,
            RuidaRuntimePhase::Paused,
        )
    }

    /// Stop whatever the laser is doing and wait up to `stop_wait` for it.
    ///
    /// Sending Stop twice is harmless, so it goes out in every phase where the
    /// laser may still be working, also after an earlier Stop failed. On
    /// [`RuidaRuntimeError::ConfirmationTimeout`] the phase stays `Stopping`:
    /// [`Self::poll`] keeps asking, and sends Stop again to a laser that still
    /// works, until it stops or `stop_patience` runs out.
    pub fn stop(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase(
            "stop",
            &[
                // Work may have begun at the machine since the last poll.
                RuidaRuntimePhase::Ready,
                RuidaRuntimePhase::Uploaded,
                RuidaRuntimePhase::Queued,
                RuidaRuntimePhase::Completed,
                RuidaRuntimePhase::Stopped,
                RuidaRuntimePhase::BusyUnowned,
                RuidaRuntimePhase::Starting,
                RuidaRuntimePhase::Running,
                RuidaRuntimePhase::Pausing,
                RuidaRuntimePhase::Paused,
                RuidaRuntimePhase::Resuming,
                RuidaRuntimePhase::CompletionVerifying,
                RuidaRuntimePhase::ManualMotion,
                RuidaRuntimePhase::Stopping,
                RuidaRuntimePhase::RecoveryRequired,
            ],
        )?;
        // An interrupted upload swallows every command as file data.
        if self.storage.recovery_required() {
            return Err(RuidaTransferError::RecoveryRequired.into());
        }
        self.phase = RuidaRuntimePhase::Stopping;
        self.recovery_reason = None;
        self.stop_request = Some(StopRequest {
            since: Instant::now(),
            last_sent: None,
            taken: false,
        });
        self.stop_error = None;
        // Clear any prior transport stop flag used to abort a stalled read/write
        // so the Ruida Stop command itself can be transmitted cleanly.
        self.storage.io().clear_stop();
        self.wait_for_stop(self.config.stop_wait)
    }

    /// Wait up to `wait` for a Stop that was already sent.
    pub fn wait_for_stop(
        &mut self,
        wait: Duration,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        let deadline = Instant::now() + wait;
        loop {
            let snapshot = self.poll()?;
            if snapshot.phase != RuidaRuntimePhase::Stopping {
                return Ok(snapshot);
            }
            // Another Stop is waiting for this one to let go of the laser.
            if self.interrupted() || Instant::now() >= deadline {
                return Err(self.unconfirmed_stop());
            }
            std::thread::sleep(self.config.status_confirmation_delay);
        }
    }

    fn unconfirmed_stop(&mut self) -> RuidaRuntimeError {
        self.stop_error.take().map_or(
            RuidaRuntimeError::ConfirmationTimeout { action: "stop" },
            RuidaRuntimeError::from,
        )
    }

    /// One step of an unconfirmed Stop: send it if it is due, then look
    /// whether the laser has stopped.
    fn follow_stop(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        let now = Instant::now();
        let mut request = *self.stop_request.get_or_insert(StopRequest {
            since: now,
            last_sent: None,
            taken: false,
        });
        if now.duration_since(request.since) > self.config.stop_patience {
            self.mark_recovery(RuidaRecoveryReason::ConfirmationTimeout { action: "stop" });
            return Err(self.unconfirmed_stop());
        }
        // Once the job bit is clear the head may still be on its way back.
        let still_works = !request.taken
            || self.silent_since.is_some()
            || self
                .raw_machine_status
                .is_none_or(|raw| raw & MACHINE_STATUS_JOB_RUNNING != 0);
        let due = request
            .last_sent
            .is_none_or(|sent| still_works && now.duration_since(sent) >= self.config.stop_repeat);
        if self.storage.late_answers_possible() {
            // Do not wait for a slow laser before the first Stop. An
            // outstanding reply cannot prove this command arrived. Drain
            // the old answers before accepting a Stop ACK or idle sample.
            let first = request.last_sent.is_none();
            if first {
                let _ = self.send_command(&process_control_command(RuidaProcessAction::Stop));
            }
            if let Err(error) = self.storage.settle() {
                if due {
                    if !first {
                        let _ =
                            self.send_command(&process_control_command(RuidaProcessAction::Stop));
                    }
                    request.last_sent = Some(now);
                    self.stop_request = Some(request);
                }
                self.silent_since.get_or_insert(now);
                self.stop_error = Some(error);
                return Ok(self.snapshot());
            }
        }
        if due {
            match self.send_command(&process_control_command(RuidaProcessAction::Stop)) {
                Ok(()) => request.taken = true,
                Err(error) if self.aborted_by_stop(&error) => return Ok(self.snapshot()),
                Err(error) if error.is_unanswered() => {}
                Err(error) => {
                    self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand { action: "stop" });
                    return Err(error.into());
                }
            }
            request.last_sent = Some(now);
            self.stop_request = Some(request);
        }
        let raw = match self.storage.read_machine_status() {
            Ok(raw) => raw,
            Err(error) if self.aborted_by_stop(&error) => return Ok(self.snapshot()),
            Err(error) if error.is_unanswered() => {
                self.silent_since.get_or_insert(now);
                self.stop_error = Some(error);
                return Ok(self.snapshot());
            }
            Err(error) => {
                self.mark_recovery(RuidaRecoveryReason::StatusUnavailable);
                return Err(error.into());
            }
        };
        self.silent_since = None;
        self.stop_error = None;
        self.raw_machine_status = Some(raw);
        let unknown = raw & !self.known_machine_status_bits() != 0;
        if request.taken && !unknown && !machine_is_active(raw) && !machine_is_part_end(raw) {
            self.stop_request = None;
            self.homing = false;
            self.owned_output_unresolved = false;
            self.phase = if self.ownership.is_some() {
                RuidaRuntimePhase::Stopped
            } else {
                RuidaRuntimePhase::Ready
            };
        }
        // Whether the laser stopped does not depend on where it is.
        let _ = self.refresh_position_nonfatal();
        Ok(self.snapshot())
    }

    pub fn home_xy(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("home", &[RuidaRuntimePhase::Ready])?;
        self.phase = RuidaRuntimePhase::ManualMotion;
        self.homing = true;
        self.send_manual_command(&home_xy_command(), "home")?;
        Ok(self.snapshot())
    }

    pub fn jog(
        &mut self,
        x_mm: f64,
        y_mm: f64,
        speed_mm_min: f64,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("jog", &[RuidaRuntimePhase::Ready])?;
        if !x_mm.is_finite() || !y_mm.is_finite() || (x_mm == 0.0 && y_mm == 0.0) {
            return Err(RuidaRuntimeError::InvalidJogVector);
        }
        let speed = jog_speed_command(speed_mm_min).map_err(RuidaTransferError::from)?;
        let x = (x_mm != 0.0)
            .then(|| relative_jog_command(RuidaJogAxis::X, x_mm))
            .transpose()
            .map_err(RuidaTransferError::from)?;
        let y = (y_mm != 0.0)
            .then(|| relative_jog_command(RuidaJogAxis::Y, y_mm))
            .transpose()
            .map_err(RuidaTransferError::from)?;

        self.send_manual_command(&speed, "set jog speed")?;
        self.phase = RuidaRuntimePhase::ManualMotion;
        if let Some(command) = x {
            self.send_manual_command(&command, "jog X")?;
        }
        if let Some(command) = y {
            self.send_manual_command(&command, "jog Y")?;
        }
        Ok(self.snapshot())
    }

    /// Perform one bounded, output-disabled manual move on a single Ruida
    /// controller channel. Z and U are both used for lift tables in the field,
    /// so the machine profile chooses the correct channel.
    pub fn jog_axis(
        &mut self,
        axis: RuidaJogAxis,
        distance_mm: f64,
        speed_mm_min: f64,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("jog", &[RuidaRuntimePhase::Ready])?;
        if !distance_mm.is_finite() || distance_mm == 0.0 {
            return Err(RuidaRuntimeError::InvalidJogVector);
        }
        let speed = jog_speed_command(speed_mm_min).map_err(RuidaTransferError::from)?;
        let command = relative_jog_command(axis, distance_mm).map_err(RuidaTransferError::from)?;
        let label = match axis {
            RuidaJogAxis::X => "jog X",
            RuidaJogAxis::Y => "jog Y",
            RuidaJogAxis::Z => "jog Z",
            RuidaJogAxis::U => "jog U",
        };

        self.send_manual_command(&speed, "set jog speed")?;
        self.phase = RuidaRuntimePhase::ManualMotion;
        self.send_manual_command(&command, label)?;
        Ok(self.snapshot())
    }

    /// Perform a fail-closed, laser-off absolute rapid move (`0xD9 <axis> 0x00`)
    /// bounded strictly within `[0, bed_width_mm] x [0, bed_height_mm]`.
    pub fn move_to(
        &mut self,
        x_mm: f64,
        y_mm: f64,
        z_axis: Option<(RuidaJogAxis, f64)>,
        speed_mm_min: f64,
        bed_width_mm: f64,
        bed_height_mm: f64,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("move", &[RuidaRuntimePhase::Ready])?;
        if !bed_width_mm.is_finite()
            || !bed_height_mm.is_finite()
            || bed_width_mm <= 0.0
            || bed_height_mm <= 0.0
        {
            return Err(RuidaRuntimeError::InvalidBedDimensions);
        }
        if !x_mm.is_finite()
            || !y_mm.is_finite()
            || x_mm < 0.0
            || y_mm < 0.0
            || x_mm > bed_width_mm
            || y_mm > bed_height_mm
        {
            return Err(RuidaRuntimeError::PositionOutOfBounds {
                x_mm,
                y_mm,
                bed_width_mm,
                bed_height_mm,
            });
        }
        let speed = jog_speed_command(speed_mm_min).map_err(RuidaTransferError::from)?;
        let x_cmd =
            absolute_move_command(RuidaJogAxis::X, x_mm).map_err(RuidaTransferError::from)?;
        let y_cmd =
            absolute_move_command(RuidaJogAxis::Y, y_mm).map_err(RuidaTransferError::from)?;
        let z_cmd = match z_axis {
            Some((axis, pos_mm)) => {
                let register = match axis {
                    RuidaJogAxis::Z => crate::protocol::MEMORY_Z_MAX_TRAVEL,
                    RuidaJogAxis::U => crate::protocol::MEMORY_U_MAX_TRAVEL,
                    _ => return Err(RuidaRuntimeError::InvalidTableTarget),
                };
                let travel = self.storage.read_memory_register(register)?;
                if !pos_mm.is_finite()
                    || pos_mm < 0.0
                    || travel == 0
                    || travel > i32::MAX as u64
                    || pos_mm * 1000.0 > travel as f64
                {
                    return Err(RuidaRuntimeError::InvalidTableTarget);
                }
                let cmd = absolute_move_command(axis, pos_mm).map_err(RuidaTransferError::from)?;
                Some((axis, cmd))
            }
            None => None,
        };

        self.send_manual_command(&speed, "set move speed")?;
        self.phase = RuidaRuntimePhase::ManualMotion;
        self.send_manual_command(&x_cmd, "move X")?;
        self.send_manual_command(&y_cmd, "move Y")?;
        if let Some((axis, cmd)) = z_cmd {
            let label = match axis {
                RuidaJogAxis::X => "move X",
                RuidaJogAxis::Y => "move Y",
                RuidaJogAxis::Z => "move Z",
                RuidaJogAxis::U => "move U",
            };
            self.send_manual_command(&cmd, label)?;
        }
        Ok(self.snapshot())
    }

    /// Strict table read for host-sequenced focus jobs. The ordinary XY
    /// status path tolerates missing optional axes by returning zero. Never
    /// use such a fallback as the reference for an automatic move.
    pub fn verified_lift(&mut self, axis: RuidaJogAxis) -> Result<(i32, i32), RuidaRuntimeError> {
        self.require_phase(
            "verify lift",
            &[
                RuidaRuntimePhase::Ready,
                RuidaRuntimePhase::Uploaded,
                RuidaRuntimePhase::Queued,
            ],
        )?;
        self.storage.settle()?;
        let (position, travel) = match axis {
            RuidaJogAxis::Z => (
                crate::protocol::MEMORY_POSITION_Z,
                crate::protocol::MEMORY_Z_MAX_TRAVEL,
            ),
            RuidaJogAxis::U => (
                crate::protocol::MEMORY_POSITION_U,
                crate::protocol::MEMORY_U_MAX_TRAVEL,
            ),
            _ => return Err(RuidaRuntimeError::InvalidTableTarget),
        };
        if self.storage.read_memory_register(MEMORY_SYSTEM_SETTINGS)?
            & SYSTEM_SETTINGS_ROTARY_ENABLE_BIT
            != 0
        {
            return Err(RuidaRuntimeError::InvalidRotarySettings {
                reason: "turn rotary mode off on the controller before using the lift",
            });
        }
        let limit = self.storage.read_memory_register(travel)?;
        let current = self.storage.read_memory_register(position)?;
        if limit == 0 || limit > i32::MAX as u64 || current > limit {
            return Err(RuidaRuntimeError::InvalidTableTarget);
        }
        let status = self.read_status()?;
        if machine_is_active(status)
            || machine_is_part_end(status)
            || status & !self.known_machine_status_bits() != 0
            || self.interrupted()
            || self.owned_output_unresolved
        {
            return Err(RuidaRuntimeError::UnexpectedControllerActivity);
        }
        Ok((current as i32, limit as i32))
    }

    /// Send one absolute, laser-off move on the selected table channel
    /// only. Acknowledgement is not arrival. Poll and verify before marking.
    pub fn move_lift(
        &mut self,
        axis: RuidaJogAxis,
        expected: i32,
        target: i32,
        speed_mm_min: f64,
    ) -> Result<(), RuidaRuntimeError> {
        self.require_phase("move lift", &[RuidaRuntimePhase::Ready])?;
        let (current, travel) = self.verified_lift(axis)?;
        if current != expected || !(0..=travel).contains(&target) {
            return Err(RuidaRuntimeError::InvalidTableTarget);
        }
        let speed = jog_speed_command(speed_mm_min).map_err(RuidaTransferError::from)?;
        let command = absolute_move_command(axis, f64::from(target) / 1000.)
            .map_err(RuidaTransferError::from)?;
        self.send_manual_command(&speed, "set lift speed")?;
        self.phase = RuidaRuntimePhase::ManualMotion;
        self.send_manual_command(&command, "move lift")?;
        Ok(())
    }

    /// An unanswered poll must never count as evidence of lift arrival.
    pub fn lift_arrived(
        &mut self,
        axis: RuidaJogAxis,
        from: i32,
    ) -> Result<bool, RuidaRuntimeError> {
        self.require_phase(
            "poll lift",
            &[RuidaRuntimePhase::ManualMotion, RuidaRuntimePhase::Ready],
        )?;
        let raw = self.read_status()?;
        self.apply_status(raw)?;
        self.require_phase(
            "poll lift",
            &[RuidaRuntimePhase::ManualMotion, RuidaRuntimePhase::Ready],
        )?;
        if self.phase != RuidaRuntimePhase::Ready {
            return Ok(false);
        }
        // Controllers can report an idle sample before the move starts.
        // Remain in manual motion until the channel changes, without ever
        // issuing the same move twice. The caller verifies the target.
        let (position, _) = self.verified_lift(axis)?;
        if position == from {
            self.phase = RuidaRuntimePhase::ManualMotion;
            return Ok(false);
        }
        Ok(true)
    }

    pub fn read_position(&mut self) -> Result<RuidaPositionMicrometres, RuidaRuntimeError> {
        self.require_phase(
            "read position",
            &[
                RuidaRuntimePhase::Ready,
                RuidaRuntimePhase::BusyUnowned,
                RuidaRuntimePhase::Uploaded,
                RuidaRuntimePhase::Queued,
                RuidaRuntimePhase::Starting,
                RuidaRuntimePhase::Running,
                RuidaRuntimePhase::Pausing,
                RuidaRuntimePhase::Paused,
                RuidaRuntimePhase::Resuming,
                RuidaRuntimePhase::CompletionVerifying,
                RuidaRuntimePhase::Completed,
                RuidaRuntimePhase::ManualMotion,
                RuidaRuntimePhase::Stopping,
                RuidaRuntimePhase::Stopped,
            ],
        )?;
        self.position_micrometres = None;
        let position = self.storage.read_position_micrometres()?;
        self.position_micrometres = Some(position);
        Ok(position)
    }

    pub fn read_settings(&mut self) -> Result<Vec<RuidaSettingValue>, RuidaRuntimeError> {
        self.require_phase(
            "read settings",
            &[
                RuidaRuntimePhase::Ready,
                RuidaRuntimePhase::Uploaded,
                RuidaRuntimePhase::Queued,
                RuidaRuntimePhase::Completed,
                RuidaRuntimePhase::Stopped,
            ],
        )?;
        Ok(self.storage.read_settings()?)
    }

    pub fn write_setting(&mut self, address: u16, raw: u64) -> Result<u64, RuidaRuntimeError> {
        self.require_phase("write setting", &[RuidaRuntimePhase::Ready])?;
        Ok(self.storage.write_setting(address, raw)?)
    }

    /// Read the controller's current rotary EEPROM registers without mutating state.
    pub fn read_rotary_settings(&mut self) -> Result<RuidaRotaryReadback, RuidaRuntimeError> {
        self.require_phase("read rotary settings", &[RuidaRuntimePhase::Ready])?;
        let system_settings = self.storage.read_memory_register(MEMORY_SYSTEM_SETTINGS)?;
        let steps_raw = self.storage.read_memory_register(MEMORY_ROTATE_PULSE)?;
        let diameter_um = self.storage.read_memory_register(MEMORY_ROTATE_DIAMETER)?;
        let u_axis_control = self.storage.read_memory_register(MEMORY_U_AXIS_CONTROL)?;
        let axis = if u_axis_control & U_AXIS_CONTROL_ENABLE_BIT != 0 {
            RuidaRotaryAxisChannel::U
        } else {
            RuidaRotaryAxisChannel::Y
        };
        Ok(RuidaRotaryReadback {
            enabled: system_settings & SYSTEM_SETTINGS_ROTARY_ENABLE_BIT != 0,
            axis,
            steps_per_rotation: u32::try_from(steps_raw).unwrap_or(u32::MAX),
            diameter_mm: diameter_um as f64 / 1_000.0,
            system_settings_raw: system_settings,
            u_axis_control_raw: Some(u_axis_control),
        })
    }

    /// Write Ruida rotary EEPROM registers (`0x021F` Rotate Pulse, `0x0221` Rotate D,
    /// `0x0200` System Settings via read-modify-write, plus `0x0050` U-axis control
    /// when switching axes) and read every written register back to verify persistence.
    pub fn apply_rotary_settings(
        &mut self,
        settings: RuidaRotarySettings,
    ) -> Result<RuidaRotaryReadback, RuidaRuntimeError> {
        self.write_rotary_configuration(settings, false)
    }

    /// Restore a saved calibration including the axis and dimensions even if
    /// rotary was switched off when the snapshot was taken.
    pub fn restore_rotary_settings(
        &mut self,
        settings: RuidaRotarySettings,
    ) -> Result<RuidaRotaryReadback, RuidaRuntimeError> {
        self.write_rotary_configuration(settings, true)
    }

    fn write_rotary_configuration(
        &mut self,
        settings: RuidaRotarySettings,
        restore: bool,
    ) -> Result<RuidaRotaryReadback, RuidaRuntimeError> {
        self.require_phase("apply rotary settings", &[RuidaRuntimePhase::Ready])?;
        // A flat-bed setup must not overwrite the controller's rotary
        // calibration with hidden (possibly uninitialized) draft fields.
        if !settings.enabled && !restore {
            let current = self.storage.read_memory_register(MEMORY_SYSTEM_SETTINGS)?;
            self.storage.write_rotary_register_verified(
                MEMORY_SYSTEM_SETTINGS,
                current & !SYSTEM_SETTINGS_ROTARY_ENABLE_BIT,
            )?;
            return self.read_rotary_settings();
        }
        if (settings.enabled && settings.steps_per_rotation == 0)
            || settings.steps_per_rotation > 1_000_000
        {
            return Err(RuidaRuntimeError::InvalidRotarySettings {
                reason: "steps per rotation must be between 1 and 1,000,000",
            });
        }
        if !settings.diameter_mm.is_finite()
            || settings.diameter_mm < 0.0
            || settings.diameter_mm > 1_000.0
        {
            return Err(RuidaRuntimeError::InvalidRotarySettings {
                reason: "rotary diameter must be a finite value between 0 and 1,000 mm",
            });
        }

        let diameter_um = (settings.diameter_mm * 1_000.0).round() as u64;
        if diameter_um == 0 && settings.enabled {
            return Err(RuidaRuntimeError::InvalidRotarySettings {
                reason: "rotary diameter must be at least 0.001 mm",
            });
        }

        // Change only the rotary enable flag in System Settings (0x0200).
        let current_system_settings = self.storage.read_memory_register(MEMORY_SYSTEM_SETTINGS)?;
        let current_u = self.storage.read_memory_register(MEMORY_U_AXIS_CONTROL)?;
        let updated_u = match settings.axis {
            RuidaRotaryAxisChannel::U => current_u | U_AXIS_CONTROL_ENABLE_BIT,
            RuidaRotaryAxisChannel::Y => current_u & !U_AXIS_CONTROL_ENABLE_BIT,
        };
        // Leave rotary off on a partial calibration or axis write.
        if current_system_settings & SYSTEM_SETTINGS_ROTARY_ENABLE_BIT != 0 {
            self.storage.write_rotary_register_verified(
                MEMORY_SYSTEM_SETTINGS,
                current_system_settings & !SYSTEM_SETTINGS_ROTARY_ENABLE_BIT,
            )?;
        }
        let verified_steps = self.storage.write_rotary_register_verified(
            MEMORY_ROTATE_PULSE,
            u64::from(settings.steps_per_rotation),
        )?;
        let verified_diameter_um = self
            .storage
            .write_rotary_register_verified(MEMORY_ROTATE_DIAMETER, diameter_um)?;
        let verified_u_axis = if updated_u != current_u {
            self.storage
                .write_rotary_register_verified(MEMORY_U_AXIS_CONTROL, updated_u)?
        } else {
            current_u
        };
        let verified_system_settings = self.storage.write_rotary_register_verified(
            MEMORY_SYSTEM_SETTINGS,
            if settings.enabled {
                current_system_settings | SYSTEM_SETTINGS_ROTARY_ENABLE_BIT
            } else {
                current_system_settings & !SYSTEM_SETTINGS_ROTARY_ENABLE_BIT
            },
        )?;
        Ok(RuidaRotaryReadback {
            enabled: verified_system_settings & SYSTEM_SETTINGS_ROTARY_ENABLE_BIT != 0,
            axis: settings.axis,
            steps_per_rotation: verified_steps as u32,
            diameter_mm: verified_diameter_um as f64 / 1_000.0,
            system_settings_raw: verified_system_settings,
            u_axis_control_raw: Some(verified_u_axis),
        })
    }

    /// Perform a laser-off 360° rotary test turn (+1 circumference then return to
    /// start) on the selected `Y` or `U` controller axis using `0xC9 0x02` speed
    /// and `0xD9 <axis> 0x02` output-disabled relative rapid moves.
    pub fn rotary_test_turn_360(
        &mut self,
        axis: RuidaRotaryAxisChannel,
        diameter_mm: f64,
        reverse: bool,
        speed_mm_min: f64,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase("run rotary test turn", &[RuidaRuntimePhase::Ready])?;
        if !diameter_mm.is_finite() || diameter_mm <= 0.0 || diameter_mm > 1_000.0 {
            return Err(RuidaRuntimeError::InvalidRotarySettings {
                reason: "rotary diameter must be a finite value between 0 and 1,000 mm",
            });
        }
        let circumference_mm = std::f64::consts::PI * diameter_mm;
        let signed_distance = if reverse {
            -circumference_mm
        } else {
            circumference_mm
        };
        let jog_axis = axis.jog_axis();
        let speed = jog_speed_command(speed_mm_min).map_err(RuidaTransferError::from)?;
        let forward =
            relative_jog_command(jog_axis, signed_distance).map_err(RuidaTransferError::from)?;
        let back =
            relative_jog_command(jog_axis, -signed_distance).map_err(RuidaTransferError::from)?;

        self.send_manual_command(&speed, "set rotary test speed")?;
        self.phase = RuidaRuntimePhase::ManualMotion;
        self.send_manual_command(&forward, "rotary test 360 forward")?;
        self.send_manual_command(&back, "rotary test 360 return")?;
        Ok(self.snapshot())
    }
    /// Ask the laser what it is doing. While it is silent, but not yet for
    /// long enough to count as lost, this returns what was known before.
    pub fn poll(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        if self.phase == RuidaRuntimePhase::Stopping {
            return self.follow_stop();
        }
        let Some(raw) = self.read_status_patiently()? else {
            return Ok(self.snapshot());
        };
        self.apply_status(raw)?;
        if self.phase != RuidaRuntimePhase::ManualMotion {
            self.homing = false;
        }
        if !matches!(
            self.phase,
            RuidaRuntimePhase::Disconnected
                | RuidaRuntimePhase::Uploading
                | RuidaRuntimePhase::RecoveryRequired
        ) {
            self.refresh_position_nonfatal()?;
        }
        Ok(self.snapshot())
    }

    pub fn delete_uploaded(&mut self) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        self.require_phase(
            "delete uploaded job",
            &[
                RuidaRuntimePhase::Uploaded,
                RuidaRuntimePhase::Queued,
                RuidaRuntimePhase::Completed,
                RuidaRuntimePhase::Stopped,
            ],
        )?;
        // Ephemeral cleanup may ONLY delete an ephemeral BB* upload receipt,
        // never a persistent stored controller file.
        let Some(RuidaJobOwnership::Ephemeral(receipt)) = self.ownership.clone() else {
            return Err(RuidaRuntimeError::InvalidPhase {
                action: "delete uploaded job",
                phase: self.phase,
            });
        };
        self.storage.delete_receipt(&receipt)?;
        self.ownership = None;
        self.raw_machine_status = Some(0);
        self.observed_active = false;
        self.observed_part_end = false;
        self.owned_output_unresolved = false;
        self.phase = RuidaRuntimePhase::Ready;
        Ok(self.snapshot())
    }

    fn refresh_position_nonfatal(&mut self) -> Result<(), RuidaRuntimeError> {
        self.position_micrometres = None;
        match self.storage.read_position_micrometres() {
            Ok(position) => {
                self.position_micrometres = Some(position);
                Ok(())
            }
            Err(RuidaTransferError::Io(io_err))
                if io_err.kind() == io::ErrorKind::Interrupted
                    && self
                        .storage
                        .io()
                        .stop_flag()
                        .is_some_and(|flag| flag.load(Ordering::Acquire)) =>
            {
                Err(RuidaTransferError::Io(io_err).into())
            }
            Err(_) => Ok(()),
        }
    }

    fn read_status(&mut self) -> Result<u64, RuidaRuntimeError> {
        match self.read_status_within(Duration::ZERO)? {
            Some(raw) => Ok(raw),
            None => Err(RuidaTransferError::ReplyTimeout.into()),
        }
    }

    /// The user pressed Stop while this question was waiting for its answer.
    fn aborted_by_stop(&self, error: &RuidaTransferError) -> bool {
        matches!(
            error,
            RuidaTransferError::Io(io_err) if io_err.kind() == io::ErrorKind::Interrupted
        ) && self.interrupted()
    }

    /// Someone is waiting to send Stop and has cut off every exchange.
    fn interrupted(&self) -> bool {
        self.storage
            .io()
            .stop_flag()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    }

    fn read_status_patiently(&mut self) -> Result<Option<u64>, RuidaRuntimeError> {
        self.read_status_within(if self.homing {
            self.config.homing_answer_patience
        } else {
            self.config.answer_patience
        })
    }

    /// `None` when the laser did not answer, but has been silent for less
    /// than `patience`.
    fn read_status_within(&mut self, patience: Duration) -> Result<Option<u64>, RuidaRuntimeError> {
        match self.storage.read_machine_status() {
            Ok(raw) => {
                self.silent_since = None;
                self.raw_machine_status = Some(raw);
                Ok(Some(raw))
            }
            Err(error)
                if error.is_unanswered()
                    && self.silent_since.get_or_insert_with(Instant::now).elapsed() < patience =>
            {
                Ok(None)
            }
            Err(error) => {
                if !self.aborted_by_stop(&error)
                    && (self.phase.owns_active_job()
                        || self.phase == RuidaRuntimePhase::ManualMotion)
                {
                    self.mark_recovery(RuidaRecoveryReason::StatusUnavailable);
                }
                Err(error.into())
            }
        }
    }

    fn apply_status(&mut self, raw: u64) -> Result<(), RuidaRuntimeError> {
        let unknown = raw & !self.known_machine_status_bits();
        if unknown != 0 {
            self.mark_recovery(RuidaRecoveryReason::UnknownStatusBits { raw, unknown });
            return Err(RuidaRuntimeError::UnknownStatusBits { raw, unknown });
        }

        if machine_is_part_end(raw) {
            if self.phase == RuidaRuntimePhase::ManualMotion {
                self.mark_recovery(RuidaRecoveryReason::UnexpectedControllerActivity);
                return Err(RuidaRuntimeError::UnexpectedControllerActivity);
            }
            if self.phase.owns_active_job() {
                self.observed_part_end = true;
                self.phase = RuidaRuntimePhase::CompletionVerifying;
            } else if self.phase != RuidaRuntimePhase::RecoveryRequired {
                self.phase = RuidaRuntimePhase::BusyUnowned;
            }
            return Ok(());
        }

        if machine_is_active(raw) {
            match self.phase {
                RuidaRuntimePhase::Starting | RuidaRuntimePhase::Resuming
                    if raw & MACHINE_STATUS_MOVING != 0 =>
                {
                    self.observed_active = true;
                    self.phase = RuidaRuntimePhase::Running;
                }
                RuidaRuntimePhase::Starting | RuidaRuntimePhase::Resuming => {}
                RuidaRuntimePhase::Running if raw & MACHINE_STATUS_MOVING == 0 => {
                    self.phase = RuidaRuntimePhase::Paused;
                }
                RuidaRuntimePhase::Running => {
                    self.observed_active = true;
                }
                RuidaRuntimePhase::Pausing
                    if raw & MACHINE_STATUS_JOB_RUNNING != 0
                        && raw & MACHINE_STATUS_MOVING == 0 =>
                {
                    self.phase = RuidaRuntimePhase::Paused;
                }
                // `follow_stop` reads the status itself while stopping.
                RuidaRuntimePhase::Pausing | RuidaRuntimePhase::Stopping => {}
                RuidaRuntimePhase::ManualMotion if raw & MACHINE_STATUS_JOB_RUNNING == 0 => {}
                RuidaRuntimePhase::ManualMotion => {
                    self.mark_recovery(RuidaRecoveryReason::UnexpectedControllerActivity);
                    return Err(RuidaRuntimeError::UnexpectedControllerActivity);
                }
                RuidaRuntimePhase::Paused if raw & MACHINE_STATUS_MOVING == 0 => {}
                RuidaRuntimePhase::Paused => {
                    self.phase = RuidaRuntimePhase::Running;
                }
                RuidaRuntimePhase::Disconnected
                | RuidaRuntimePhase::Ready
                | RuidaRuntimePhase::BusyUnowned
                | RuidaRuntimePhase::Completed
                | RuidaRuntimePhase::Stopped => {
                    self.phase = RuidaRuntimePhase::BusyUnowned;
                }
                RuidaRuntimePhase::Uploading
                | RuidaRuntimePhase::Uploaded
                | RuidaRuntimePhase::Queued
                | RuidaRuntimePhase::CompletionVerifying => {
                    self.mark_recovery(RuidaRecoveryReason::UnexpectedControllerActivity);
                    return Err(RuidaRuntimeError::UnexpectedControllerActivity);
                }
                RuidaRuntimePhase::RecoveryRequired => {}
            }
            return Ok(());
        }

        match self.phase {
            RuidaRuntimePhase::BusyUnowned => self.phase = RuidaRuntimePhase::Ready,
            RuidaRuntimePhase::ManualMotion => self.phase = RuidaRuntimePhase::Ready,
            RuidaRuntimePhase::CompletionVerifying
                if self.observed_active && self.observed_part_end =>
            {
                self.owned_output_unresolved = false;
                self.phase = RuidaRuntimePhase::Completed;
            }
            RuidaRuntimePhase::Starting => {}
            phase if phase.owns_active_job() => {
                self.mark_recovery(RuidaRecoveryReason::UnexpectedIdle);
                return Err(RuidaRuntimeError::UnexpectedIdle);
            }
            _ => {}
        }
        Ok(())
    }

    /// An answer to a command ends the laser's silence like any other.
    fn send_command(&mut self, command: &[u8]) -> Result<(), RuidaTransferError> {
        self.storage.send_acknowledged_command(command)?;
        self.silent_since = None;
        Ok(())
    }

    /// Send Pause or Resume. One that got no answer may still have arrived, so
    /// the laser's own state decides. One that failed changes nothing: the job
    /// goes on as it was.
    fn send_job_control(
        &mut self,
        action: RuidaProcessAction,
        before: RuidaRuntimePhase,
    ) -> Result<(), RuidaRuntimeError> {
        match self.send_command(&process_control_command(action)) {
            Err(error) if !error.is_unanswered() => {
                self.phase = before;
                Err(error.into())
            }
            _ => Ok(()),
        }
    }

    fn wait_for_job_control(
        &mut self,
        action: &'static str,
        expected: RuidaRuntimePhase,
        before: RuidaRuntimePhase,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        let waiting = self.phase;
        match self.poll_for_phase(expected)? {
            Some(snapshot) => Ok(snapshot),
            // The job reached its end first.
            None if self.phase != waiting => Ok(self.snapshot()),
            None => {
                self.phase = before;
                Err(RuidaRuntimeError::ConfirmationTimeout { action })
            }
        }
    }

    fn send_manual_command(
        &mut self,
        command: &[u8],
        label: &'static str,
    ) -> Result<(), RuidaRuntimeError> {
        if let Err(error) = self.send_command(command) {
            self.mark_recovery(RuidaRecoveryReason::AmbiguousCommand { action: label });
            return Err(error.into());
        }
        Ok(())
    }

    fn wait_for_phase(
        &mut self,
        action: &'static str,
        expected: RuidaRuntimePhase,
    ) -> Result<RuidaRuntimeSnapshot, RuidaRuntimeError> {
        if let Some(snapshot) = self.poll_for_phase(expected)? {
            return Ok(snapshot);
        }
        self.mark_recovery(RuidaRecoveryReason::ConfirmationTimeout { action });
        Err(RuidaRuntimeError::ConfirmationTimeout { action })
    }

    /// Poll until the laser answers, for as long as any other confirmation.
    fn poll_until_answered(&mut self) -> Result<(), RuidaRuntimeError> {
        // File selection just succeeded. Earlier silence does not count
        // against the new status confirmation window.
        self.silent_since = None;
        let deadline = Instant::now()
            + self.config.status_confirmation_delay
                * u32::from(self.config.status_confirmation_attempts);
        loop {
            self.poll()?;
            if self.silent_since.is_none() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(RuidaTransferError::ReplyTimeout.into());
            }
            std::thread::sleep(self.config.status_confirmation_delay);
        }
    }

    /// Poll a bounded number of times until the laser reaches `expected`.
    fn poll_for_phase(
        &mut self,
        expected: RuidaRuntimePhase,
    ) -> Result<Option<RuidaRuntimeSnapshot>, RuidaRuntimeError> {
        let attempts = self.config.status_confirmation_attempts;
        let deadline = Instant::now() + self.config.status_confirmation_delay * u32::from(attempts);
        for attempt in 1..=attempts {
            let snapshot = self.poll()?;
            if snapshot.phase == expected {
                return Ok(Some(snapshot));
            }
            // An unanswered question takes longer than an answered one.
            if self.silent_since.is_some() && Instant::now() >= deadline {
                break;
            }
            if attempt < attempts {
                std::thread::sleep(self.config.status_confirmation_delay);
            }
        }
        Ok(None)
    }

    fn require_phase(
        &self,
        action: &'static str,
        allowed: &[RuidaRuntimePhase],
    ) -> Result<(), RuidaRuntimeError> {
        if allowed.contains(&self.phase) {
            Ok(())
        } else {
            Err(RuidaRuntimeError::InvalidPhase {
                action,
                phase: self.phase,
            })
        }
    }

    fn mark_recovery(&mut self, reason: RuidaRecoveryReason) {
        self.phase = RuidaRuntimePhase::RecoveryRequired;
        self.recovery_reason = Some(reason);
    }

    fn known_machine_status_bits(&self) -> u64 {
        self.storage
            .verified_target()
            .expect("Ruida status is read only after target verification")
            .known_machine_status_bits
    }
}

fn validate_known_status(raw: u64, known_bits: u64) -> Result<(), RuidaRuntimeError> {
    let unknown = raw & !known_bits;
    if unknown == 0 {
        Ok(())
    } else {
        Err(RuidaRuntimeError::UnknownStatusBits { raw, unknown })
    }
}

const fn machine_is_active(raw: u64) -> bool {
    raw & (MACHINE_STATUS_MOVING | MACHINE_STATUS_JOB_RUNNING) != 0
}

const fn machine_is_part_end(raw: u64) -> bool {
    raw & MACHINE_STATUS_PART_END != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RuidaCompilationConfig, RuidaVirtualExecutionState, RuidaVirtualFault, RuidaVirtualIo,
        compile_ruida_storage_sentinel,
    };

    fn runtime() -> RuidaRuntime<RuidaVirtualIo> {
        RuidaRuntime::new(
            RuidaVirtualIo::rdc6442s(),
            RuidaTransferConfig::default(),
            RuidaRuntimeConfig {
                status_confirmation_attempts: 2,
                status_confirmation_delay: Duration::ZERO,
                stop_wait: Duration::from_millis(20),
                ..RuidaRuntimeConfig::default()
            },
        )
        .unwrap()
    }

    fn queued_runtime() -> RuidaRuntime<RuidaVirtualIo> {
        let mut runtime = runtime();
        assert_eq!(runtime.connect().unwrap().phase, RuidaRuntimePhase::Ready);
        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
        runtime.upload_job(&sentinel).unwrap();
        runtime.queue_uploaded().unwrap();
        runtime
    }

    fn multi_chunk_job() -> crate::RuidaCompiledJob {
        use beambench_common::{Bounds, Point2D};
        use beambench_planner::{ExecutionPlan, PlanSegment};
        // Enough vertices that clear_bytes spans several UDP chunks.
        let polyline: Vec<Point2D> = (0..600)
            .map(|i| {
                let step = f64::from(i);
                Point2D::new(1.0 + (step % 97.0), 1.0 + ((step * 7.0) % 97.0))
            })
            .collect();
        let plan = ExecutionPlan {
            id: Default::default(),
            project_id: Default::default(),
            revision_hash: "ruida-multi-chunk-test".to_string(),
            created_at: Default::default(),
            bounds: Bounds::new(Point2D::new(1.0, 1.0), Point2D::new(98.0, 98.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments: vec![PlanSegment::Vector {
                wait: Default::default(),
                polyline,
                closed: false,
                power_percent: 40.0,
                speed_mm_min: 1_200.0,
                layer_id: "layer-1".to_string(),
                cut_entry_id: "cut-1".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            }],
            layer_order: vec!["layer-1".to_string()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        };
        crate::compile_ruida_job(&plan, &RuidaCompilationConfig::default()).unwrap()
    }

    #[test]
    fn upload_is_resumable_and_abortable_for_stop_availability() {
        let mut runtime = runtime();
        runtime.connect().unwrap();
        let job = multi_chunk_job();
        assert!(
            job.clear_bytes.len() > 2 * crate::protocol::MAX_UDP_PAYLOAD_SIZE,
            "test needs a multi-chunk job, got {} bytes",
            job.clear_bytes.len()
        );

        let snapshot = runtime.begin_upload(&job).unwrap();
        assert_eq!(snapshot.phase, RuidaRuntimePhase::Uploading);

        // One bounded advance must not upload the whole file: the synchronous
        // upload held the service session lock for the full transfer.
        let snapshot = runtime.advance_upload().unwrap();
        assert_eq!(snapshot.phase, RuidaRuntimePhase::Uploading);

        // Abort between ticks must verifiably close the controller's upload
        // state: no pending upload, no leftover file, and later commands must
        // not be swallowed as file data.
        let aborted = runtime.abort_upload().unwrap();
        assert_eq!(aborted.phase, RuidaRuntimePhase::Ready);
        assert!(
            !runtime.io().controller().has_pending_upload(),
            "abort must close the controller's pending upload"
        );
        assert!(runtime.io().controller().files().is_empty());
        runtime.poll().unwrap();

        // The controller must accept a fresh upload after the abort.
        runtime.begin_upload(&job).unwrap();
        let mut guard = 0;
        while runtime.phase() == RuidaRuntimePhase::Uploading {
            runtime.advance_upload().unwrap();
            guard += 1;
            assert!(guard < 10_000, "post-abort upload did not complete");
        }
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Uploaded);
    }

    #[test]
    fn resumable_upload_completes_with_a_valid_receipt() {
        let mut runtime = runtime();
        runtime.connect().unwrap();
        let job = multi_chunk_job();
        runtime.begin_upload(&job).unwrap();
        let mut guard = 0;
        while runtime.phase() == RuidaRuntimePhase::Uploading {
            runtime.advance_upload().unwrap();
            guard += 1;
            assert!(guard < 10_000, "upload did not complete");
        }
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Uploaded);
        let receipt = runtime.receipt().expect("uploaded phase owns a receipt");
        assert_eq!(receipt.clear_byte_len(), job.clear_bytes.len());

        // The staged upload plugs into the existing native lifecycle.
        runtime.queue_uploaded().unwrap();
        assert_eq!(runtime.start().unwrap().phase, RuidaRuntimePhase::Running);
    }

    #[test]
    fn virtual_runtime_requires_controller_native_lifecycle_transitions() {
        let mut runtime = queued_runtime();
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Queued);
        assert_eq!(
            runtime.io().controller().execution_state(),
            RuidaVirtualExecutionState::Idle
        );

        let running = runtime.start().unwrap();
        assert_eq!(running.phase, RuidaRuntimePhase::Running);
        assert!(running.output_may_be_active);
        assert!(!running.completion_confirmed);

        let paused = runtime.pause().unwrap();
        assert_eq!(paused.phase, RuidaRuntimePhase::Paused);
        assert!(!runtime.io().controller().output_active());

        let resumed = runtime.resume().unwrap();
        assert_eq!(resumed.phase, RuidaRuntimePhase::Running);
        assert!(runtime.io_mut().controller_mut().complete_execution());
        assert_eq!(
            runtime.poll().unwrap().phase,
            RuidaRuntimePhase::CompletionVerifying
        );
        assert!(runtime.io_mut().controller_mut().settle_completion());
        let completed = runtime.poll().unwrap();
        assert_eq!(completed.phase, RuidaRuntimePhase::Completed);
        assert!(completed.completion_confirmed);
        assert!(!completed.output_may_be_active);

        assert_eq!(
            runtime.delete_uploaded().unwrap().phase,
            RuidaRuntimePhase::Ready
        );
        assert!(runtime.io().controller().files().is_empty());
    }

    #[test]
    fn requested_stop_is_confirmed_but_never_reported_as_completion() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        let stopped = runtime.stop().unwrap();
        assert_eq!(stopped.phase, RuidaRuntimePhase::Stopped);
        assert!(stopped.stop_confirmed);
        assert!(!stopped.completion_confirmed);
        assert!(!stopped.output_may_be_active);
        assert!(!runtime.io().controller().output_active());
    }

    #[test]
    fn a_running_job_survives_missed_and_late_answers() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        runtime.io_mut().drop_next_sends(3);
        for _ in 0..3 {
            assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Running);
        }
        // A late answer belongs to the question that was given up on. The job
        // pauses at the machine meanwhile, and the next answer says so.
        runtime.io_mut().answer_late(1);
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Running);
        runtime
            .io_mut()
            .controller_mut()
            .set_machine_status(MACHINE_STATUS_JOB_RUNNING);
        let paused = runtime.poll().unwrap();
        assert_eq!(paused.phase, RuidaRuntimePhase::Paused);
        assert!(paused.position_micrometres.is_some());
    }

    #[test]
    fn a_laser_silent_for_too_long_is_lost_but_can_still_be_stopped() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        runtime.config.answer_patience = Duration::ZERO;
        runtime.io_mut().drop_next_sends(1);
        assert!(runtime.poll().is_err());
        let lost = runtime.snapshot();
        assert_eq!(lost.phase, RuidaRuntimePhase::RecoveryRequired);
        assert_eq!(
            lost.recovery_reason,
            Some(RuidaRecoveryReason::StatusUnavailable)
        );
        assert!(runtime.io().controller().output_active());

        let stopped = runtime.stop().unwrap();
        assert_eq!(stopped.phase, RuidaRuntimePhase::Stopped);
        assert_eq!(stopped.recovery_reason, None);
        assert!(!runtime.io().controller().output_active());
        assert_eq!(
            runtime.delete_uploaded().unwrap().phase,
            RuidaRuntimePhase::Ready
        );
    }

    #[test]
    fn a_stop_that_got_lost_is_sent_again() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        runtime.config.stop_repeat = Duration::ZERO;
        // Stop, the question after it, and the second Stop.
        runtime.io_mut().drop_next_sends(3);
        assert_eq!(runtime.stop().unwrap().phase, RuidaRuntimePhase::Stopped);
        assert!(!runtime.io().controller().output_active());
    }

    #[test]
    fn a_laser_slow_to_answer_stop_is_confirmed_by_a_later_poll() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        runtime.io_mut().answer_late(usize::MAX);
        assert!(matches!(
            runtime.stop(),
            Err(RuidaRuntimeError::Transfer(error)) if error.is_unanswered()
        ));
        // It did stop, but nothing has said so yet.
        assert!(!runtime.io().controller().output_active());
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Stopping);
        assert!(runtime.snapshot().output_may_be_active);

        runtime.io_mut().answer_on_time();
        runtime.config.stop_repeat = Duration::ZERO;
        let stopped = runtime.poll().unwrap();
        assert_eq!(stopped.phase, RuidaRuntimePhase::Stopped);
        assert!(!stopped.output_may_be_active);
    }

    #[test]
    fn a_stop_that_is_never_confirmed_is_reported_and_can_be_repeated() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        runtime.config.stop_wait = Duration::from_millis(5);
        runtime.config.stop_patience = Duration::from_millis(20);
        runtime.io_mut().drop_next_sends(usize::MAX);
        assert!(runtime.stop().is_err());
        std::thread::sleep(Duration::from_millis(25));
        assert!(runtime.poll().is_err());
        assert_eq!(runtime.phase(), RuidaRuntimePhase::RecoveryRequired);
        assert_eq!(
            runtime.snapshot().recovery_reason,
            Some(RuidaRecoveryReason::ConfirmationTimeout { action: "stop" })
        );

        runtime.io_mut().answer_on_time();
        assert_eq!(runtime.stop().unwrap().phase, RuidaRuntimePhase::Stopped);
        assert!(!runtime.io().controller().output_active());
    }

    fn stop_was_taken(runtime: &mut RuidaRuntime<RuidaVirtualIo>) {
        runtime.phase = RuidaRuntimePhase::Stopping;
        runtime.stop_request = Some(StopRequest {
            since: Instant::now(),
            last_sent: Some(Instant::now()),
            taken: true,
        });
    }

    #[test]
    fn a_head_on_its_way_back_after_stop_is_not_sent_another_stop() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        stop_was_taken(&mut runtime);
        runtime
            .io_mut()
            .controller_mut()
            .set_machine_status(MACHINE_STATUS_MOVING);
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Stopping);
        runtime.config.stop_repeat = Duration::ZERO;
        for _ in 0..3 {
            assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Stopping);
        }
        // Another Stop would have cleared the simulator's moving bit.
        assert_eq!(
            runtime.io().controller().machine_status(),
            MACHINE_STATUS_MOVING
        );
        runtime.io_mut().controller_mut().set_machine_status(0);
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Stopped);
    }

    #[test]
    fn work_started_elsewhere_and_manual_moves_can_be_stopped() {
        let mut busy = runtime();
        busy.io_mut()
            .controller_mut()
            .set_machine_status(MACHINE_STATUS_MOVING | MACHINE_STATUS_JOB_RUNNING);
        assert_eq!(
            busy.connect().unwrap().phase,
            RuidaRuntimePhase::BusyUnowned
        );
        assert_eq!(busy.stop().unwrap().phase, RuidaRuntimePhase::Ready);
        assert_eq!(busy.io().controller().machine_status(), 0);

        let mut homing = runtime();
        homing.connect().unwrap();
        homing.home_xy().unwrap();
        homing.config.answer_patience = Duration::ZERO;
        // Some controllers finish homing before they answer.
        homing.io_mut().drop_next_sends(1);
        assert_eq!(
            homing.poll().unwrap().phase,
            RuidaRuntimePhase::ManualMotion
        );
        assert_eq!(homing.stop().unwrap().phase, RuidaRuntimePhase::Ready);
        assert_eq!(homing.io().controller().machine_status(), 0);
        homing.io_mut().drop_next_sends(1);
        assert!(homing.poll().is_err(), "homing is over");
    }

    #[test]
    fn a_pause_without_an_answer_leaves_the_job_as_the_laser_has_it() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        // Taken, but its answer was late.
        runtime.io_mut().answer_late(1);
        assert_eq!(runtime.pause().unwrap().phase, RuidaRuntimePhase::Paused);
        // Never arrived: the job stays paused and can be resumed again.
        runtime.io_mut().drop_next_sends(1);
        assert!(matches!(
            runtime.resume(),
            Err(RuidaRuntimeError::ConfirmationTimeout { action: "resume" })
        ));
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Paused);
        assert_eq!(runtime.resume().unwrap().phase, RuidaRuntimePhase::Running);
    }

    #[test]
    fn a_job_that_ends_while_a_pause_is_asked_for_is_completed() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        // The Pause got lost, and the job ends before it is sent again.
        runtime.io_mut().drop_next_sends(1);
        assert!(runtime.io_mut().controller_mut().complete_execution());
        assert_eq!(
            runtime.pause().unwrap().phase,
            RuidaRuntimePhase::CompletionVerifying
        );
        assert!(runtime.io_mut().controller_mut().settle_completion());
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Completed);
    }

    #[test]
    fn a_stop_that_never_arrived_is_not_confirmed_by_an_idle_laser() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        // The laser took Start but has not begun to move yet.
        runtime.phase = RuidaRuntimePhase::RecoveryRequired;
        runtime.io_mut().controller_mut().set_machine_status(0);
        runtime.config.stop_wait = Duration::ZERO;
        runtime.io_mut().drop_next_sends(1);
        assert!(runtime.stop().is_err());
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Stopping);

        runtime.config.stop_repeat = Duration::ZERO;
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Stopped);
    }

    #[test]
    fn a_lost_stop_is_sent_again_while_the_laser_homes() {
        let mut runtime = runtime();
        runtime.connect().unwrap();
        runtime.home_xy().unwrap();
        runtime
            .io_mut()
            .controller_mut()
            .set_machine_status(MACHINE_STATUS_MOVING);
        runtime.config.stop_wait = Duration::ZERO;
        runtime.io_mut().drop_next_sends(1);
        assert!(runtime.stop().is_err());
        assert_eq!(
            runtime.io().controller().machine_status(),
            MACHINE_STATUS_MOVING
        );

        runtime.config.stop_repeat = Duration::ZERO;
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Ready);
        assert_eq!(runtime.io().controller().machine_status(), 0);
    }

    #[test]
    fn a_job_ending_by_itself_does_not_hide_that_contact_was_lost() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        runtime.config.answer_patience = Duration::ZERO;
        runtime.io_mut().drop_next_sends(1);
        assert!(runtime.poll().is_err());
        assert!(runtime.io_mut().controller_mut().complete_execution());
        assert_eq!(
            runtime.poll().unwrap().phase,
            RuidaRuntimePhase::RecoveryRequired
        );
        assert!(runtime.io_mut().controller_mut().settle_completion());
        assert_eq!(
            runtime.poll().unwrap().phase,
            RuidaRuntimePhase::RecoveryRequired
        );
        assert_eq!(runtime.stop().unwrap().phase, RuidaRuntimePhase::Stopped);
    }

    #[test]
    fn an_earlier_silence_does_not_shorten_the_patience_with_a_new_command() {
        let mut runtime = runtime();
        runtime.connect().unwrap();
        runtime.silent_since = Instant::now().checked_sub(Duration::from_secs(600));
        runtime.home_xy().unwrap();
        runtime.io_mut().drop_next_sends(1);
        assert_eq!(
            runtime.poll().unwrap().phase,
            RuidaRuntimePhase::ManualMotion
        );
    }

    #[test]
    fn a_job_file_that_is_already_gone_counts_as_removed() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        runtime.stop().unwrap();
        // The laser deletes the file, but the check after it fails.
        for question in 3..9 {
            runtime
                .io_mut()
                .fault_after(question, RuidaVirtualFault::Lost);
        }
        assert!(runtime.delete_uploaded().is_err());
        runtime.io_mut().answer_on_time();
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Stopped);
        assert!(runtime.io().controller().files().is_empty());
        assert_eq!(
            runtime.delete_uploaded().unwrap().phase,
            RuidaRuntimePhase::Ready
        );
    }

    #[test]
    fn part_end_observed_while_stopping_cannot_become_completion() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        stop_was_taken(&mut runtime);
        assert!(runtime.io_mut().controller_mut().complete_execution());

        let part_end = runtime.poll().unwrap();
        assert_eq!(part_end.phase, RuidaRuntimePhase::Stopping);
        assert!(!part_end.completion_confirmed);

        assert!(runtime.io_mut().controller_mut().settle_completion());
        let stopped = runtime.poll().unwrap();
        assert_eq!(stopped.phase, RuidaRuntimePhase::Stopped);
        assert!(stopped.stop_confirmed);
        assert!(!stopped.completion_confirmed);
    }

    #[test]
    fn unexpected_idle_after_running_requires_recovery() {
        let mut runtime = queued_runtime();
        runtime.start().unwrap();
        runtime.io_mut().controller_mut().set_machine_status(0);
        assert!(matches!(
            runtime.poll(),
            Err(RuidaRuntimeError::UnexpectedIdle)
        ));
        assert_eq!(runtime.phase(), RuidaRuntimePhase::RecoveryRequired);
        assert!(runtime.snapshot().output_may_be_active);
        assert_eq!(
            runtime.snapshot().recovery_reason,
            Some(RuidaRecoveryReason::UnexpectedIdle)
        );
    }

    #[test]
    fn ambiguous_start_timeout_is_not_retried_or_reported_running() {
        let mut runtime = queued_runtime();
        runtime.io_mut().drop_next_sends(1);
        assert!(matches!(
            runtime.start(),
            Err(RuidaRuntimeError::Transfer(
                RuidaTransferError::AcknowledgementTimeout { attempts: 1 }
            ))
        ));
        assert_eq!(runtime.phase(), RuidaRuntimePhase::RecoveryRequired);
        assert!(!runtime.snapshot().completion_confirmed);
        assert!(runtime.snapshot().output_may_be_active);
        assert_eq!(
            runtime.io().controller().execution_state(),
            RuidaVirtualExecutionState::Idle
        );
    }

    #[test]
    fn a_job_starts_when_only_the_answers_to_select_and_start_were_missed() {
        for fault in [
            RuidaVirtualFault::Lost,
            RuidaVirtualFault::AnswerLost,
            RuidaVirtualFault::AnswerLate,
            RuidaVirtualFault::AnswerVeryLate,
        ] {
            let mut runtime = runtime();
            runtime.connect().unwrap();
            let sentinel =
                compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
            let receipt = runtime.upload_job(&sentinel).unwrap();
            // Receipt inspection uses two sends.
            runtime.io_mut().fault_after(2, fault);
            runtime.queue_uploaded().unwrap();
            let selected = runtime.io().controller().selected_file().unwrap();
            assert_eq!(selected.name, receipt.file().name);

            // Start is sent once. If it arrived, the laser says so itself.
            if fault != RuidaVirtualFault::Lost {
                runtime.config.status_confirmation_delay = Duration::from_millis(5);
                runtime.io_mut().fault_after(0, fault);
                assert_eq!(runtime.start().unwrap().phase, RuidaRuntimePhase::Running);
            }
        }
    }

    #[test]
    fn a_job_is_only_ready_to_start_when_the_laser_really_chose_it() {
        for delay in [0, 90, 240, 260, 430, 610, 900, 1_100, 1_600].map(Duration::from_millis) {
            for lost in 0..12 {
                let mut runtime = runtime();
                runtime.config.status_confirmation_delay = Duration::from_millis(1);
                runtime.connect().unwrap();
                let sentinel =
                    compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
                let receipt = runtime.upload_job(&sentinel).unwrap();
                runtime.io_mut().delay_answers(delay);
                runtime.io_mut().fault_after(lost, RuidaVirtualFault::Lost);
                if runtime.queue_uploaded().is_ok() {
                    let selected = runtime.io().controller().selected_file();
                    assert_eq!(selected.unwrap().name, receipt.file().name);
                }
            }
        }
    }

    #[test]
    fn unknown_status_bits_and_unowned_activity_never_become_ready() {
        let mut busy = runtime();
        busy.io_mut()
            .controller_mut()
            .set_machine_status(MACHINE_STATUS_MOVING);
        assert_eq!(
            busy.connect().unwrap().phase,
            RuidaRuntimePhase::BusyUnowned
        );
        assert!(!busy.snapshot().output_may_be_active);

        let mut unknown = runtime();
        unknown.io_mut().controller_mut().set_machine_status(0x40);
        assert!(matches!(
            unknown.connect(),
            Err(RuidaRuntimeError::UnknownStatusBits {
                raw: 0x40,
                unknown: 0x40
            })
        ));
        assert_eq!(unknown.phase(), RuidaRuntimePhase::Disconnected);

        let mut active = queued_runtime();
        active.start().unwrap();
        active.io_mut().controller_mut().set_machine_status(0x40);
        assert!(matches!(
            active.poll(),
            Err(RuidaRuntimeError::UnknownStatusBits {
                raw: 0x40,
                unknown: 0x40
            })
        ));
        assert_eq!(active.phase(), RuidaRuntimePhase::RecoveryRequired);
        assert!(active.snapshot().output_may_be_active);
    }

    #[test]
    fn queue_requires_a_post_selection_status_confirmation() {
        let mut runtime = runtime();
        runtime.connect().unwrap();
        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
        runtime.upload_job(&sentinel).unwrap();
        // Receipt inspection uses two sends, selection uses one, and the
        // scheduled fault drops the following machine-status query.
        runtime.io_mut().drop_send_after(3);

        assert!(matches!(
            runtime.queue_uploaded(),
            Err(RuidaRuntimeError::Transfer(
                RuidaTransferError::ReplyTimeout
            ))
        ));
        assert_eq!(runtime.phase(), RuidaRuntimePhase::RecoveryRequired);
        assert_eq!(
            runtime.snapshot().recovery_reason,
            Some(RuidaRecoveryReason::StatusUnavailable)
        );
    }

    #[test]
    fn explicit_start_nak_can_be_retried_but_status_lag_is_bounded() {
        let mut runtime = queued_runtime();
        runtime.io_mut().nak_next_sends(1);
        assert_eq!(runtime.start().unwrap().phase, RuidaRuntimePhase::Running);

        runtime.phase = RuidaRuntimePhase::Resuming;
        runtime
            .io_mut()
            .controller_mut()
            .set_machine_status(MACHINE_STATUS_JOB_RUNNING);
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Resuming);

        runtime.phase = RuidaRuntimePhase::Starting;
        runtime.io_mut().controller_mut().set_machine_status(0);
        assert!(matches!(
            runtime.wait_for_phase("start", RuidaRuntimePhase::Running),
            Err(RuidaRuntimeError::ConfirmationTimeout { action: "start" })
        ));
        assert_eq!(runtime.phase(), RuidaRuntimePhase::RecoveryRequired);
        assert!(runtime.snapshot().output_may_be_active);
    }

    #[test]
    fn home_and_jog_require_acknowledged_output_disabled_manual_motion() {
        let mut runtime = runtime();
        runtime.connect().unwrap();

        let home = runtime.home_xy().unwrap();
        assert_eq!(home.phase, RuidaRuntimePhase::ManualMotion);
        assert!(!home.output_may_be_active);
        assert_eq!(
            runtime.io().controller().execution_state(),
            RuidaVirtualExecutionState::ManualMotion
        );
        assert!(runtime.io_mut().controller_mut().settle_manual_motion());
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Ready);

        let jog = runtime.jog(2.5, -3.0, 6_000.0).unwrap();
        assert_eq!(jog.phase, RuidaRuntimePhase::ManualMotion);
        assert!(!jog.output_may_be_active);
        assert_eq!(
            runtime.io().controller().position_micrometres(),
            (2_500, -3_000)
        );
        assert_eq!(
            runtime.io().controller().jog_speed_micrometres_per_second(),
            Some(100_000)
        );
        assert!(runtime.io_mut().controller_mut().settle_manual_motion());
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Ready);
        assert!(!runtime.io().controller().output_active());
    }

    #[test]
    fn z_and_u_table_jogs_use_bounded_output_disabled_moves() {
        let mut runtime = runtime();
        runtime.connect().unwrap();

        let z = runtime.jog_axis(RuidaJogAxis::Z, 1.25, 300.0).unwrap();
        assert_eq!(z.phase, RuidaRuntimePhase::ManualMotion);
        assert!(!z.output_may_be_active);
        assert_eq!(
            runtime.io().controller().table_position_micrometres(),
            (1_250, 0)
        );
        assert!(runtime.io_mut().controller_mut().settle_manual_motion());
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Ready);

        let u = runtime.jog_axis(RuidaJogAxis::U, -2.0, 300.0).unwrap();
        assert_eq!(u.phase, RuidaRuntimePhase::ManualMotion);
        assert!(!u.output_may_be_active);
        assert_eq!(
            runtime.io().controller().table_position_micrometres(),
            (1_250, -2_000)
        );
        assert!(!runtime.io().controller().output_active());
    }

    #[test]
    fn invalid_or_partially_delivered_jog_never_claims_ready() {
        let mut runtime = runtime();
        runtime.connect().unwrap();
        assert!(matches!(
            runtime.jog(0.0, 0.0, 1_000.0),
            Err(RuidaRuntimeError::InvalidJogVector)
        ));
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Ready);

        // Speed and X are acknowledged; the Y acknowledgement is lost.
        runtime.io_mut().drop_send_after(2);
        assert!(matches!(
            runtime.jog(1.0, 1.0, 1_000.0),
            Err(RuidaRuntimeError::Transfer(
                RuidaTransferError::AcknowledgementTimeout { attempts: 1 }
            ))
        ));
        assert_eq!(runtime.phase(), RuidaRuntimePhase::RecoveryRequired);
        assert_eq!(runtime.io().controller().position_micrometres(), (1_000, 0));
        assert_eq!(
            runtime.snapshot().recovery_reason,
            Some(RuidaRecoveryReason::AmbiguousCommand { action: "jog Y" })
        );
    }

    #[test]
    fn usb_runtime_supports_lift_table_upload_pause_resume_stop_and_cleanup() {
        let mut port = crate::RuidaVirtualUsbPort::rdc6442s();
        port.set_max_read_chunk(1);
        let mut runtime = RuidaRuntime::new(
            crate::RuidaUsbTransport::new(port),
            RuidaTransferConfig {
                acknowledgement_timeout: Duration::from_millis(20),
                reply_timeout: Duration::from_millis(20),
                max_attempts: 2,
                storage_verification_attempts: 2,
                storage_verification_delay: Duration::ZERO,
                upload_patience: Duration::from_millis(1),
            },
            RuidaRuntimeConfig {
                status_confirmation_attempts: 2,
                status_confirmation_delay: Duration::ZERO,
                ..RuidaRuntimeConfig::default()
            },
        )
        .unwrap();

        let connected = runtime.connect().unwrap();
        assert_eq!(connected.phase, RuidaRuntimePhase::Ready);
        assert_eq!(
            runtime.compatibility_target().unwrap().transport,
            crate::RUIDA_TRANSPORT_USB_SERIAL
        );

        // Z/U lift table moves over USB.
        assert_eq!(
            runtime.jog_axis(RuidaJogAxis::Z, 2.5, 300.0).unwrap().phase,
            RuidaRuntimePhase::ManualMotion
        );
        assert!(
            runtime
                .io_mut()
                .port_mut()
                .controller_mut()
                .settle_manual_motion()
        );
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Ready);
        assert_eq!(
            runtime
                .jog_axis(RuidaJogAxis::U, -1.5, 300.0)
                .unwrap()
                .phase,
            RuidaRuntimePhase::ManualMotion
        );
        assert_eq!(
            runtime
                .io()
                .port()
                .controller()
                .table_position_micrometres(),
            (2_500, -1_500)
        );
        assert!(
            runtime
                .io_mut()
                .port_mut()
                .controller_mut()
                .settle_manual_motion()
        );
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Ready);

        // Multi-chunk resumable upload, queue, start, pause, resume, stop, and cleanup.
        let job = multi_chunk_job();
        assert_eq!(
            runtime.begin_upload(&job).unwrap().phase,
            RuidaRuntimePhase::Uploading
        );
        while runtime.phase() == RuidaRuntimePhase::Uploading {
            runtime.advance_upload().unwrap();
        }
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Uploaded);
        assert_eq!(
            runtime.queue_uploaded().unwrap().phase,
            RuidaRuntimePhase::Queued
        );
        assert_eq!(runtime.start().unwrap().phase, RuidaRuntimePhase::Running);
        assert_eq!(runtime.pause().unwrap().phase, RuidaRuntimePhase::Paused);
        assert_eq!(runtime.resume().unwrap().phase, RuidaRuntimePhase::Running);
        let stopped = runtime.stop().unwrap();
        assert_eq!(stopped.phase, RuidaRuntimePhase::Stopped);
        assert!(stopped.stop_confirmed);
        assert!(!stopped.output_may_be_active);
        assert_eq!(
            runtime.delete_uploaded().unwrap().phase,
            RuidaRuntimePhase::Ready
        );
        assert!(runtime.io().port().controller().files().is_empty());

        // Disconnect (EOF) while running must enter RecoveryRequired and keep output_may_be_active.
        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
        runtime.upload_job(&sentinel).unwrap();
        runtime.queue_uploaded().unwrap();
        runtime.start().unwrap();
        runtime.io_mut().port_mut().set_drop_replies(true);
        runtime.io_mut().port_mut().set_eof_on_read(true);
        assert!(matches!(
            runtime.poll(),
            Err(RuidaRuntimeError::Transfer(RuidaTransferError::Io(_)))
        ));
        let recovery = runtime.snapshot();
        assert_eq!(recovery.phase, RuidaRuntimePhase::RecoveryRequired);
        assert!(recovery.output_may_be_active);
        assert_eq!(
            recovery.recovery_reason,
            Some(RuidaRecoveryReason::StatusUnavailable)
        );
    }

    #[test]
    fn persistent_send_run_overwrite_and_bottom_up_delete_are_isolated_from_ephemeral_bb_runs() {
        let mut runtime = runtime();
        runtime.connect().unwrap();
        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();

        // 1. Filename normalization accepts 1-8 ASCII alphanumeric/_/- chars.
        assert_eq!(crate::normalize_controller_filename(" a ").unwrap(), "A");
        assert_eq!(
            crate::normalize_controller_filename("job_01-x").unwrap(),
            "JOB_01-X"
        );
        assert!(crate::normalize_controller_filename("").is_err());
        assert!(crate::normalize_controller_filename("TOOLONG99").is_err());
        assert!(crate::normalize_controller_filename("BAD NAME").is_err());
        assert!(crate::normalize_upload_filename("SIGN1").is_err());

        // 2. Send persistent files without starting them.
        let r1 = runtime.send_job(&sentinel, "sign1", false).unwrap();
        let _r2 = runtime.send_job(&sentinel, "sign2", false).unwrap();
        let _r3 = runtime.send_job(&sentinel, "sign3", false).unwrap();
        let r4 = runtime.send_job(&sentinel, "sign4", false).unwrap();
        assert_eq!(r1.file().name, "SIGN1");
        assert_eq!(r4.file().index, 4);
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Ready);
        assert_eq!(
            runtime.io().controller().execution_state(),
            RuidaVirtualExecutionState::Idle
        );

        // 3. Duplicate name fails closed unless overwrite == true.
        assert!(matches!(
            runtime.send_job(&sentinel, "SIGN2", false),
            Err(RuidaRuntimeError::DuplicateFile(ref name)) if name == "SIGN2"
        ));
        let overwritten = runtime.send_job(&sentinel, "sign2", true).unwrap();
        assert_eq!(overwritten.file().name, "SIGN2");
        assert_eq!(runtime.list_files().unwrap().len(), 4);

        // 4. Running a stored file tracks completion and NEVER deletes it.
        let directory = runtime.list_files().unwrap();
        let mut stale = directory.clone();
        stale[0].name = "OTHER".into();
        assert!(runtime.run_stored_file(&stale, 1).is_err());
        assert!(
            runtime
                .delete_stored_files_bottom_up(&stale, &[1, 2])
                .is_err()
        );
        assert_eq!(runtime.list_files().unwrap(), directory);
        let running = runtime.run_stored_file(&directory, 1).unwrap();
        assert_eq!(running.phase, RuidaRuntimePhase::Running);
        assert!(!runtime.is_active_job_ephemeral());
        assert!(runtime.io_mut().controller_mut().complete_execution());
        assert_eq!(
            runtime.poll().unwrap().phase,
            RuidaRuntimePhase::CompletionVerifying
        );
        assert!(runtime.io_mut().controller_mut().settle_completion());
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Completed);

        // Ephemeral delete_uploaded MUST refuse to delete a persistent stored file!
        assert!(matches!(
            runtime.delete_uploaded(),
            Err(RuidaRuntimeError::InvalidPhase { .. })
        ));
        assert_eq!(
            runtime.finish_stored_file_run().unwrap().phase,
            RuidaRuntimePhase::Ready
        );
        assert_eq!(runtime.list_files().unwrap().len(), 4);

        // 5. An ephemeral BB* upload + run + delete_uploaded cleans ONLY the BB* slot.
        let bb = runtime.upload_job(&sentinel).unwrap();
        assert!(crate::is_ephemeral_upload_filename(&bb.file().name));
        assert!(runtime.is_active_job_ephemeral());
        runtime.queue_uploaded().unwrap();
        runtime.start().unwrap();
        runtime.stop().unwrap();
        runtime.delete_uploaded().unwrap();
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Ready);
        let names_after_ephemeral: Vec<String> = runtime
            .list_files()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(
            names_after_ephemeral,
            vec!["SIGN1", "SIGN3", "SIGN4", "SIGN2"]
        );

        // 6. Bottom-up multi-delete sorts descending so indices do not shift.
        let deleted = runtime
            .delete_stored_files_bottom_up(&directory, &[1, 3, 1])
            .unwrap();
        assert_eq!(deleted, vec![3, 1]);
        let remaining: Vec<String> = runtime
            .list_files()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(remaining, vec!["SIGN3", "SIGN2"]);

        // A single deletion needs the current listing just like a batch.
        assert!(
            runtime
                .delete_stored_files_bottom_up(&directory, &[2])
                .is_err()
        );
        let current = runtime.list_files().unwrap();
        runtime
            .delete_stored_files_bottom_up(&current, &[2])
            .unwrap();
        let remaining: Vec<String> = runtime
            .list_files()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(remaining, vec!["SIGN3"]);
    }

    #[test]
    fn upload_rd_file_validates_swizzled_header_checksum_and_bounds() {
        let mut runtime = runtime();
        runtime.connect().unwrap();
        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();

        // Valid swizzled .rd uploads cleanly within 100x100 bed.
        let receipt = runtime
            .upload_rd_file(
                &sentinel.rd_file_bytes,
                "RD_OK",
                false,
                Some((100.0, 100.0)),
            )
            .unwrap();
        assert_eq!(receipt.file().name, "RD_OK");
        assert_eq!(runtime.phase(), RuidaRuntimePhase::Ready);
        assert_eq!(
            runtime.io().controller().execution_state(),
            RuidaVirtualExecutionState::Idle
        );

        // Out-of-bounds .rd (sentinel is 1..2mm, bed is 1x1mm) is rejected fail-closed.
        assert!(matches!(
            runtime.upload_rd_file(&sentinel.rd_file_bytes, "RD_BIG", false, Some((1.0, 1.0))),
            Err(RuidaRuntimeError::Transfer(
                RuidaTransferError::InvalidRdFile { .. }
            ))
        ));

        // Plaintext / unswizzled payload is rejected fail-closed.
        assert!(matches!(
            runtime.upload_rd_file(&sentinel.clear_bytes, "UNSWIZ", false, Some((100.0, 100.0))),
            Err(RuidaRuntimeError::Transfer(
                RuidaTransferError::InvalidRdFile { .. }
            ))
        ));

        // Corrupted checksum in swizzled .rd is rejected fail-closed.
        let mut bad_sum = sentinel.rd_file_bytes.clone();
        bad_sum[10] ^= 0x10;
        assert!(matches!(
            runtime.upload_rd_file(&bad_sum, "BADSUM", false, Some((100.0, 100.0))),
            Err(RuidaRuntimeError::Transfer(
                RuidaTransferError::InvalidRdFile { .. }
            ))
        ));
    }

    #[test]
    fn failed_ruida_position_read_invalidates_the_last_sample() {
        let mut rt = runtime();
        rt.io_mut()
            .controller_mut()
            .set_position_micrometres(12345, 4321);
        assert!(rt.connect().unwrap().position_micrometres.is_some());
        rt.io_mut().drop_next_sends(50);
        rt.refresh_position_nonfatal().unwrap();
        assert_eq!(rt.snapshot().position_micrometres, None);
        assert!(rt.read_position().is_err());
        assert_eq!(rt.snapshot().position_micrometres, None);
    }

    #[test]
    fn live_position_readback_and_bounded_absolute_move_work_over_udp_and_usb() {
        let mut rt = runtime();
        rt.io_mut()
            .controller_mut()
            .set_position_micrometres(12_500, -4_250);
        rt.io_mut()
            .controller_mut()
            .set_table_position_micrometres(3_000, -1_500);

        let connected = rt.connect().unwrap();
        assert_eq!(
            connected.position_micrometres,
            Some(RuidaPositionMicrometres {
                x: 12_500,
                y: -4_250,
                z: 3_000,
                u: -1_500,
            })
        );

        // Out-of-bounds absolute moves must fail closed before sending anything.
        assert!(matches!(
            rt.move_to(-0.1, 10.0, None, 6_000.0, 500.0, 300.0),
            Err(RuidaRuntimeError::PositionOutOfBounds { .. })
        ));
        assert!(matches!(
            rt.move_to(500.1, 10.0, None, 6_000.0, 500.0, 300.0),
            Err(RuidaRuntimeError::PositionOutOfBounds { .. })
        ));
        assert!(matches!(
            rt.move_to(10.0, 300.1, None, 6_000.0, 500.0, 300.0),
            Err(RuidaRuntimeError::PositionOutOfBounds { .. })
        ));
        assert!(matches!(
            rt.move_to(10.0, 10.0, None, 6_000.0, 0.0, 300.0),
            Err(RuidaRuntimeError::InvalidBedDimensions)
        ));
        assert_eq!(rt.phase(), RuidaRuntimePhase::Ready);
        assert_eq!(
            rt.io().controller().position_micrometres(),
            (12_500, -4_250)
        );

        for table in [
            (RuidaJogAxis::Z, 50.001),
            (RuidaJogAxis::U, -0.1),
            (RuidaJogAxis::U, 101.),
            (RuidaJogAxis::X, 1.),
        ] {
            assert!(matches!(
                rt.move_to(1., 1., Some(table), 600., 500., 300.),
                Err(RuidaRuntimeError::InvalidTableTarget)
            ));
        }
        assert_eq!(
            rt.io().controller().position_micrometres(),
            (12_500, -4_250)
        );
        // Valid bounded absolute move updates controller coordinates with laser off.
        let moved = rt
            .move_to(
                125.5,
                80.25,
                Some((RuidaJogAxis::Z, 5.0)),
                6_000.0,
                500.0,
                300.0,
            )
            .unwrap();
        assert_eq!(moved.phase, RuidaRuntimePhase::ManualMotion);
        assert!(!moved.output_may_be_active);
        assert!(!rt.io().controller().output_active());
        assert_eq!(
            rt.io().controller().position_micrometres(),
            (125_500, 80_250)
        );
        assert_eq!(
            rt.io().controller().table_position_micrometres(),
            (5_000, -1_500)
        );
        assert!(rt.io_mut().controller_mut().settle_manual_motion());
        let polled = rt.poll().unwrap();
        assert_eq!(polled.phase, RuidaRuntimePhase::Ready);
        assert_eq!(
            polled.position_micrometres,
            Some(RuidaPositionMicrometres {
                x: 125_500,
                y: 80_250,
                z: 5_000,
                u: -1_500,
            })
        );

        // Verify the same live position & absolute Go path over USB VCP.
        let mut port = crate::RuidaVirtualUsbPort::rdc6442s();
        port.set_max_read_chunk(1);
        let mut usb_rt = RuidaRuntime::new(
            crate::RuidaUsbTransport::new(port),
            RuidaTransferConfig {
                acknowledgement_timeout: Duration::from_millis(20),
                reply_timeout: Duration::from_millis(20),
                max_attempts: 2,
                storage_verification_attempts: 2,
                storage_verification_delay: Duration::ZERO,
                upload_patience: Duration::from_millis(1),
            },
            RuidaRuntimeConfig {
                status_confirmation_attempts: 2,
                status_confirmation_delay: Duration::ZERO,
                ..RuidaRuntimeConfig::default()
            },
        )
        .unwrap();
        usb_rt.connect().unwrap();
        usb_rt
            .move_to(40.0, 22.5, None, 3_000.0, 500.0, 300.0)
            .unwrap();
        assert!(
            usb_rt
                .io_mut()
                .port_mut()
                .controller_mut()
                .settle_manual_motion()
        );
        let usb_polled = usb_rt.poll().unwrap();
        assert_eq!(
            usb_polled.position_micrometres,
            Some(RuidaPositionMicrometres {
                x: 40_000,
                y: 22_500,
                z: 0,
                u: 0,
            })
        );
    }

    #[test]
    fn udp_rotary_eeprom_write_and_readback_preserves_unrelated_system_bits_and_alt_magic() {
        let target = crate::RDC6442S_ETHERNET_TARGET.with_magic(0x11);
        let mut controller =
            crate::RuidaVirtualController::for_target(target, "RDC6445G-V15.01.30");
        controller.set_eeprom_register(MEMORY_SYSTEM_SETTINGS, 0x4000);
        let mut runtime = RuidaRuntime::new(
            RuidaVirtualIo::from_controller(controller),
            RuidaTransferConfig::default(),
            RuidaRuntimeConfig {
                status_confirmation_attempts: 2,
                status_confirmation_delay: Duration::ZERO,
                ..RuidaRuntimeConfig::default()
            },
        )
        .unwrap();

        assert_eq!(runtime.connect().unwrap().phase, RuidaRuntimePhase::Ready);
        assert_eq!(runtime.compatibility_target().unwrap().magic, 0x11);

        let readback = runtime
            .apply_rotary_settings(RuidaRotarySettings {
                enabled: true,
                axis: RuidaRotaryAxisChannel::Y,
                steps_per_rotation: 10_000,
                diameter_mm: 64.25,
            })
            .expect("apply rotary over UDP with 0x11 magic key");

        assert!(readback.enabled);
        assert_eq!(readback.axis, RuidaRotaryAxisChannel::Y);
        assert_eq!(readback.steps_per_rotation, 10_000);
        assert!((readback.diameter_mm - 64.25).abs() < 1e-6);
        assert_eq!(
            readback.system_settings_raw,
            0x4000 | SYSTEM_SETTINGS_ROTARY_ENABLE_BIT
        );
        assert_eq!(
            runtime
                .io()
                .controller()
                .eeprom_register(MEMORY_ROTATE_PULSE),
            Some(10_000)
        );
        assert_eq!(
            runtime
                .io()
                .controller()
                .eeprom_register(MEMORY_ROTATE_DIAMETER),
            Some(64_250)
        );

        // Disable rotary again and verify unrelated return-position bit (0x4000) remains intact.
        let disabled = runtime
            .apply_rotary_settings(RuidaRotarySettings {
                enabled: false,
                axis: RuidaRotaryAxisChannel::Y,
                steps_per_rotation: 10_000,
                diameter_mm: 64.25,
            })
            .expect("disable rotary");
        assert!(!disabled.enabled);
        assert_eq!(disabled.system_settings_raw, 0x4000);
        let restored = runtime
            .restore_rotary_settings(RuidaRotarySettings {
                enabled: false,
                axis: RuidaRotaryAxisChannel::Y,
                steps_per_rotation: 5000,
                diameter_mm: 32.125,
            })
            .unwrap();
        assert!(!restored.enabled);
        assert_eq!(restored.axis, RuidaRotaryAxisChannel::Y);
        assert_eq!(restored.steps_per_rotation, 5000);
        assert_eq!(restored.diameter_mm, 32.125);
        assert_eq!(restored.system_settings_raw, 0x4000);
    }

    #[test]
    fn rotary_eeprom_readback_mismatch_fails_closed() {
        let mut runtime = runtime();
        assert_eq!(runtime.connect().unwrap().phase, RuidaRuntimePhase::Ready);
        runtime
            .io_mut()
            .controller_mut()
            .set_corrupt_next_eeprom_write(true);

        let error = runtime
            .apply_rotary_settings(RuidaRotarySettings {
                enabled: true,
                axis: RuidaRotaryAxisChannel::U,
                steps_per_rotation: 12_000,
                diameter_mm: 50.0,
            })
            .expect_err("corrupted write must fail readback verification");
        assert!(matches!(
            error,
            RuidaRuntimeError::Transfer(RuidaTransferError::RegisterVerificationFailed {
                address: MEMORY_ROTATE_PULSE,
                expected: 12_000,
                ..
            })
        ));
    }

    #[test]
    fn rotary_test_turn_360_jogs_forward_and_returns_laser_off_on_y_and_u() {
        let mut runtime = runtime();
        assert_eq!(runtime.connect().unwrap().phase, RuidaRuntimePhase::Ready);

        // Test Y axis forward + return.
        let snapshot = runtime
            .rotary_test_turn_360(RuidaRotaryAxisChannel::Y, 50.0, false, 600.0)
            .expect("360 test turn on Y");
        assert_eq!(snapshot.phase, RuidaRuntimePhase::ManualMotion);
        assert!(!snapshot.output_may_be_active);
        let expected_um = (std::f64::consts::PI * 50.0 * 1_000.0).round() as i32;
        assert_eq!(
            runtime.io().controller().recorded_manual_moves(),
            &[
                (RuidaJogAxis::Y, expected_um),
                (RuidaJogAxis::Y, -expected_um)
            ]
        );
        // Net Y displacement after forward + return is zero.
        assert_eq!(runtime.io().controller().position_micrometres(), (0, 0));

        assert!(runtime.io_mut().controller_mut().settle_manual_motion());
        assert_eq!(runtime.poll().unwrap().phase, RuidaRuntimePhase::Ready);

        // Test U axis reversed + return.
        runtime
            .rotary_test_turn_360(RuidaRotaryAxisChannel::U, 40.0, true, 600.0)
            .expect("360 test turn on U");
        let expected_u_um = (std::f64::consts::PI * 40.0 * 1_000.0).round() as i32;
        assert_eq!(
            &runtime.io().controller().recorded_manual_moves()[2..],
            &[
                (RuidaJogAxis::U, -expected_u_um),
                (RuidaJogAxis::U, expected_u_um)
            ]
        );
        assert_eq!(
            runtime.io().controller().table_position_micrometres(),
            (0, 0)
        );
    }

    #[test]
    fn settings_read_and_allowlisted_write_enforce_bounds_and_idle_phase() {
        use crate::{
            MEMORY_IDLE_SPEED, MEMORY_X_STEP_LENGTH, RUIDA_SETTING_ALLOWLIST, RuidaSettingsError,
            memory_write_command, parse_memory_write_command,
        };

        // Wire codec verifies duplicate-copy integrity on 0xDA 0x01 writes.
        let mut cmd = memory_write_command(MEMORY_IDLE_SPEED, 250_000).unwrap();
        assert_eq!(cmd.len(), 14);
        assert_eq!(&cmd[..2], &[0xDA, 0x01]);
        assert_eq!(parse_memory_write_command(&cmd).unwrap().value, 250_000);
        cmd[13] ^= 0x01;
        assert!(parse_memory_write_command(&cmd).is_err());

        let mut rt = runtime();
        rt.connect().unwrap();

        use crate::{
            MEMORY_LASER1_MAX_POWER, MEMORY_LASER1_MIN_POWER, MEMORY_SYSTEM_CONTROL_MODE,
            MEMORY_SYSTEM_SETTINGS, MEMORY_X_AXIS_CONTROL,
        };
        rt.io_mut()
            .controller_mut()
            .set_eeprom_register(MEMORY_SYSTEM_SETTINGS, 2);
        rt.io_mut()
            .controller_mut()
            .set_eeprom_register(MEMORY_SYSTEM_CONTROL_MODE, 0x123);
        assert_eq!(
            rt.write_setting(MEMORY_SYSTEM_CONTROL_MODE, 0x8000)
                .unwrap(),
            0x8123
        );
        assert_eq!(
            rt.io().controller().eeprom_register(MEMORY_SYSTEM_SETTINGS),
            Some(2)
        );
        rt.io_mut()
            .controller_mut()
            .set_setting_raw(MEMORY_X_AXIS_CONTROL, 0x4080);
        assert_eq!(
            rt.write_setting(MEMORY_X_AXIS_CONTROL, 0x08 | 1).unwrap(),
            0x4001
        );
        rt.write_setting(MEMORY_LASER1_MIN_POWER, 40).unwrap();
        assert!(rt.write_setting(MEMORY_LASER1_MAX_POWER, 39).is_err());
        let initial = rt.read_settings().unwrap();
        assert_eq!(initial.len(), RUIDA_SETTING_ALLOWLIST.len());
        let idle = initial
            .iter()
            .find(|s| s.address == MEMORY_IDLE_SPEED)
            .unwrap();
        assert_eq!(idle.raw_value, 200_000);

        // Allowlisted write persists and passes readback verification.
        let confirmed = rt.write_setting(MEMORY_IDLE_SPEED, 320_000).unwrap();
        assert_eq!(confirmed, 320_000);
        assert_eq!(
            rt.io().controller().setting_raw(MEMORY_IDLE_SPEED),
            Some(320_000)
        );
        let confirmed_step = rt.write_setting(MEMORY_X_STEP_LENGTH, 6_250).unwrap();
        assert_eq!(confirmed_step, 6_250);

        // Unallowlisted or out-of-bounds writes fail closed before transmission.
        assert!(matches!(
            rt.write_setting(0x057E, 0x1234),
            Err(RuidaRuntimeError::Transfer(RuidaTransferError::Settings(
                RuidaSettingsError::AddressNotAllowlisted { address: 0x057E }
            )))
        ));
        assert!(matches!(
            rt.write_setting(MEMORY_X_STEP_LENGTH, 10),
            Err(RuidaRuntimeError::Transfer(RuidaTransferError::Settings(
                RuidaSettingsError::ValueOutOfBounds { .. }
            )))
        ));

        // Writes are refused while a job is running.
        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
        rt.upload_job(&sentinel).unwrap();
        rt.queue_uploaded().unwrap();
        rt.start().unwrap();
        assert!(matches!(
            rt.write_setting(MEMORY_IDLE_SPEED, 200_000),
            Err(RuidaRuntimeError::InvalidPhase {
                action: "write setting",
                phase: RuidaRuntimePhase::Running,
            })
        ));
    }

    #[test]
    fn usb_wrong_magic_key_never_auto_brute_forces() {
        let controller = crate::RuidaVirtualController::for_target(
            crate::RDC6442S_USB_TARGET.with_magic(0x11),
            "RDC6442S",
        );
        let port = crate::RuidaVirtualUsbPort::from_controller(controller);
        // Host configured with standard 0x88 talking to a 0x11 USB device must fail cleanly
        // with only a single card-ID probe frame (never iterating over other magic keys).
        let transport = crate::RuidaUsbTransport::with_magic(port, crate::DEFAULT_MAGIC);
        let mut runtime = RuidaRuntime::new(
            transport,
            RuidaTransferConfig {
                acknowledgement_timeout: Duration::from_millis(20),
                reply_timeout: Duration::from_millis(20),
                max_attempts: 1,
                storage_verification_attempts: 1,
                storage_verification_delay: Duration::ZERO,
                upload_patience: Duration::from_millis(1),
            },
            RuidaRuntimeConfig {
                status_confirmation_attempts: 1,
                status_confirmation_delay: Duration::ZERO,
                ..RuidaRuntimeConfig::default()
            },
        )
        .unwrap();

        assert!(runtime.connect().is_err());
        assert_eq!(
            runtime.io().port().written_frames().len(),
            1,
            "USB probe must send only one card-ID query with the configured magic key"
        );
    }
}
