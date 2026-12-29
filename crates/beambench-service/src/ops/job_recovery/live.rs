//! What the live job path calls to record a job, so `machine.rs` only holds
//! a few calls.
//!
//! Lock rule: `ctx.job_recovery` is taken last and briefly. Nothing here
//! waits for `ctx.job` or `ctx.session` while holding it, and the functions
//! that callers use while holding those locks never touch the disk.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{MutexGuard, PoisonError};
use std::time::Instant;

use beambench_common::machine::{JobProgress, JobState, MachinePosition, MachineStatus};
use beambench_core::{MachineProfile, Project};
use beambench_grbl::{GcodeConfig, GrblSession, GrblSettingId, GrblSettings};
use beambench_planner::ExecutionPlan;
use beambench_streamer::JobController;
use chrono::Utc;
use uuid::Uuid;

use super::recorder::{JobRecoveryRecorder, LineMap, stop_caused_by_job_content};
use super::store::{self, FORMAT_VERSION, GCODE_FILE, JobRecoveryRecord};
use super::{ContinueBlocker, EligibilityFacts, job_recovery_eligibility};
use crate::context::ServiceContext;
use crate::ops::planning;
use crate::runtime::MachineSessionHandle;
use crate::{ServiceError, ServiceResult};

/// Controller settings that must still match before a stopped job continues.
const RECORDED_SETTINGS: [GrblSettingId; 14] =
    [13, 22, 23, 24, 25, 26, 27, 30, 31, 32, 100, 101, 130, 131];

/// The recorded settings as the controller reported them. A setting it
/// never reported is left out.
pub(crate) fn controller_settings_snapshot(session: &GrblSession) -> BTreeMap<String, String> {
    let settings = session.settings();
    RECORDED_SETTINGS
        .iter()
        .filter_map(|&id| {
            settings
                .get(id)
                .map(|value| (format!("${id}"), value.to_string()))
        })
        .chain(
            (session.raster_cluster_limit() != 0)
                .then(|| ("CLUSTER".into(), session.raster_cluster_limit().to_string())),
        )
        .collect()
}

/// Millimetres per unit of the positions the controller reports, from `$13`.
/// Never guessed: any other value, or none, is `None`.
pub(crate) fn report_scale_mm(settings: &GrblSettings) -> Option<f64> {
    match settings.get(13) {
        Some(0.0) => Some(1.0),
        Some(1.0) => Some(25.4),
        _ => None,
    }
}

/// A reported position in millimetres.
pub(crate) fn position_in_mm(position: MachinePosition, scale: f64) -> MachinePosition {
    MachinePosition {
        x: position.x * scale,
        y: position.y * scale,
        z: position.z * scale,
    }
}

/// What recording a GRBL job needs from the connected session, read while
/// the session lock is held.
pub(crate) struct GrblRecoveryFacts {
    controller_homing_on: bool,
    coordinates_valid: bool,
    homed_position: Option<MachinePosition>,
    work_offset: Option<MachinePosition>,
    controller_settings: BTreeMap<String, String>,
    /// The offset the Preview uses to show the job in machine coordinates.
    work_to_machine_offset: Option<(f64, f64)>,
}

impl GrblRecoveryFacts {
    pub(crate) fn read(
        session: &GrblSession,
        coordinates_valid: bool,
        work_to_machine_offset: Option<(f64, f64)>,
    ) -> Self {
        Self {
            controller_homing_on: session.settings().homing_enabled(),
            coordinates_valid,
            homed_position: session.homed_position(),
            // Recorded in millimetres. Without a known unit the job is not
            // recorded.
            work_offset: report_scale_mm(session.settings())
                .zip(session.last_work_coordinate_offset())
                .map(|(scale, offset)| position_in_mm(offset, scale)),
            controller_settings: controller_settings_snapshot(session),
            work_to_machine_offset,
        }
    }
}

/// A GRBL job about to be built.
pub(crate) struct NewGrblJob<'a> {
    /// The plan as planned, which `output_plan` was made from.
    pub plan: &'a ExecutionPlan,
    /// The plan in the coordinates the controller receives.
    pub output_plan: &'a ExecutionPlan,
    pub project: &'a Project,
    pub profile: &'a MachineProfile,
    pub config: &'a GcodeConfig,
    /// The serial texts the job engraves.
    pub advancing_text_ids: &'a [Uuid],
}

/// The recorder of a job that is being started. Dropping it before the job
/// is installed removes the set of a new job, which is only kept for a job
/// that started. A continuation never removes the set it continues.
pub(crate) struct NewJobRecording {
    pub(crate) raster_cluster_limit: u8,
    recorder: Option<JobRecoveryRecorder>,
    discard_on_drop: bool,
    /// The job continues the saved set from a restart point, at the feed and
    /// spindle override it was stopped with.
    continuation: Option<(u8, u8)>,
    /// Why a job that is not recorded cannot be continued.
    refused: Option<ContinueBlocker>,
}

impl NewJobRecording {
    pub(crate) fn none() -> Self {
        Self {
            raster_cluster_limit: 0,
            recorder: None,
            discard_on_drop: false,
            continuation: None,
            refused: None,
        }
    }

    /// A job that is not recorded because it cannot be continued.
    fn refused(blocker: ContinueBlocker) -> Self {
        Self {
            raster_cluster_limit: 0,
            recorder: None,
            discard_on_drop: false,
            continuation: None,
            refused: Some(blocker).filter(|b| *b != ContinueBlocker::NotGrbl),
        }
    }

    fn new_job(recorder: JobRecoveryRecorder) -> Self {
        Self {
            raster_cluster_limit: 0,
            recorder: Some(recorder),
            discard_on_drop: true,
            continuation: None,
            refused: None,
        }
    }

    /// The recorder of a job that continues the set already on disk. If the
    /// job does not start, the set stays as it was.
    pub(crate) fn continuation(recorder: JobRecoveryRecorder, overrides: (u8, u8)) -> Self {
        Self {
            raster_cluster_limit: 0,
            recorder: Some(recorder),
            discard_on_drop: false,
            continuation: Some(overrides),
            refused: None,
        }
    }

    /// The job continues a stopped job, so the launch checks the machine
    /// again right before anything is sent.
    pub(crate) fn is_continuation(&self) -> bool {
        self.continuation.is_some()
    }

    /// The feed and spindle override a continued job was stopped with.
    pub(crate) fn saved_overrides(&self) -> Option<(u8, u8)> {
        self.continuation
    }

    /// The job is in the job slot: keep its set and record its ticks. Call
    /// while holding `ctx.job`, so no tick runs before the recorder is in place.
    pub(crate) fn install(mut self, ctx: &ServiceContext) {
        if let Some(blocker) = self.refused.take() {
            *blocker_slot(ctx) = Some(blocker);
        }
        let Some(recorder) = self.recorder.take() else {
            return;
        };
        if let Some(stale) = slot(ctx).replace(recorder) {
            finish_in_background(stale);
        }
    }
}

impl Drop for NewJobRecording {
    fn drop(&mut self) {
        if let Some(recorder) = self.recorder.take() {
            let job_id = recorder.job_id();
            recorder.finish();
            if self.discard_on_drop {
                log_failure(
                    "remove the set of a job that did not start",
                    store::discard_job(job_id),
                );
            }
        }
    }
}

/// A new job passed its checks: the previous job's set goes before this
/// job's output is built.
pub(crate) fn discard_for_new_job(ctx: &ServiceContext) {
    clear_refusal(ctx);
    clear_last_check(ctx);
    if let Some(recorder) = take_recorder(ctx) {
        recorder.finish();
    }
    log_failure("remove the previous job's recovery files", store::discard());
}

/// Build a GRBL job, saving what it takes to continue it when it is eligible.
/// Recording never stops a job from starting: a problem is logged and the
/// job is built without it.
pub(crate) fn prepare_grbl_job(
    job: &NewGrblJob<'_>,
    facts: GrblRecoveryFacts,
) -> ServiceResult<(JobController, NewJobRecording)> {
    let eligibility = job_recovery_eligibility(
        job.profile,
        job.config,
        &EligibilityFacts {
            is_grbl: true,
            controller_homing_on: facts.controller_homing_on,
            coordinates_valid: facts.coordinates_valid,
        },
    );
    let mut refusal = None;
    match eligibility {
        Ok(()) => match prepare_recorded(job, facts) {
            Ok(prepared) => return Ok(prepared),
            Err(error) => {
                tracing::warn!(%error, "this job cannot be continued after a stop")
            }
        },
        Err(blocker) => {
            tracing::info!(?blocker, "this job cannot be continued after a stop");
            refusal = Some(blocker);
        }
    }
    let controller = JobController::prepare(job.output_plan, job.config)
        .map_err(|e| ServiceError::machine(format!("Job prepare failed: {e}")))?;
    let recording = match refusal {
        Some(blocker) => NewJobRecording::refused(blocker),
        None => NewJobRecording::none(),
    };
    Ok((controller, recording))
}

/// An error means nothing was built and the caller builds the job without
/// recording. Once the job file is written the job is kept, even when its
/// record cannot be saved.
fn prepare_recorded(
    job: &NewGrblJob<'_>,
    facts: GrblRecoveryFacts,
) -> ServiceResult<(JobController, NewJobRecording)> {
    let homed = facts
        .homed_position
        .ok_or_else(|| ServiceError::invalid_state("no homed position was measured"))?;
    let offset = facts
        .work_offset
        .ok_or_else(|| ServiceError::invalid_state("the controller has not reported its WCO"))?;
    let dir = store::recovery_dir()?;
    // The plan the Preview draws, from the same plan as the job.
    let preview_plan =
        planning::plan_in_machine_coordinates(job.plan, job.project, facts.work_to_machine_offset)
            .into_owned();
    let (controller, saved) =
        JobController::prepare_recoverable(job.output_plan, job.config, &dir.join(GCODE_FILE))
            .map_err(|e| ServiceError::machine(format!("Job prepare failed: {e}")))?;

    let job_id = Uuid::new_v4();
    let mut controller_settings = facts.controller_settings;
    if job.config.raster_cluster_limit == 0 {
        controller_settings.remove("CLUSTER");
    }
    let record = JobRecoveryRecord {
        format_version: FORMAT_VERSION,
        job_id,
        started_at: Utc::now(),
        project_id: *job.project.metadata.project_id.as_uuid(),
        project_name: job.project.metadata.project_name.clone(),
        profile_id: job.profile.id.to_string(),
        controller_settings,
        homed_position: [homed.x, homed.y, homed.z],
        work_offset: [offset.x, offset.y, offset.z],
        gcode_sha256: saved.sha256,
        line_count: saved.line_count,
        index: saved.index,
        estimated_duration_secs: job.output_plan.estimated_duration_secs,
        gcode_prefix: job.config.gcode_prefix.clone(),
        air_assist_on_gcode: job.config.air_assist_on_gcode.clone(),
        air_assist_on_delay_ms: job.config.air_assist_on_delay_ms,
        segment_preview_sequence: beambench_preview::segment_preview_sequences(&preview_plan),
        advancing_text_ids: job.advancing_text_ids.to_vec(),
    };
    if record.segment_preview_sequence.len() != record.index.segment_first_line.len() {
        tracing::warn!(
            preview_segments = record.segment_preview_sequence.len(),
            gcode_segments = record.index.segment_first_line.len(),
            "the Preview and the G-code disagree; this job cannot be continued after a stop"
        );
        return Ok((controller, NewJobRecording::none()));
    }
    if let Err(error) = store::begin(&record) {
        tracing::warn!(%error, "could not save the job record; this job cannot be continued after a stop");
        log_failure("remove a partly saved job record", store::discard());
        return Ok((controller, NewJobRecording::none()));
    }
    spawn_preview_writer(dir.clone(), job_id, preview_plan);
    let recorder = JobRecoveryRecorder::new(
        job_id,
        LineMap {
            preamble_len: 0,
            first_original_line: 0,
        },
        dir,
    );
    Ok((controller, NewJobRecording::new_job(recorder)))
}

/// Distill and save the Preview on a thread of its own, so Start never waits
/// for it.
fn spawn_preview_writer(dir: PathBuf, job_id: Uuid, plan: ExecutionPlan) {
    let spawned = std::thread::Builder::new()
        .name("job-recovery-preview".into())
        .spawn(move || {
            let preview = beambench_preview::distill_preview(&plan);
            log_failure(
                "save the job recovery preview",
                store::write_preview_in(&dir, job_id, &preview),
            );
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start saving the job recovery preview");
    }
}

/// After a job tick, while `ctx.job` and `ctx.session` are held. Hands the
/// bookmark over without touching the disk.
pub(crate) fn note_tick(
    ctx: &ServiceContext,
    progress: &JobProgress,
    session: Option<&MachineSessionHandle>,
) {
    if !matches!(progress.state, JobState::Running | JobState::Paused) {
        return;
    }
    if let Some(recorder) = slot(ctx).as_mut() {
        recorder.on_tick(
            progress.acknowledged_lines,
            machine_status(session).as_ref(),
            Instant::now(),
        );
    }
}

enum JobEnd {
    Completed,
    Stopped { by_job_content: bool },
}

/// The recorder of a job that ended, taken while the machine locks are held
/// and closed with `close` after they are released.
pub(crate) struct EndedRecording {
    recorder: JobRecoveryRecorder,
    end: JobEnd,
    acked_run_lines: usize,
    status: Option<MachineStatus>,
}

impl EndedRecording {
    /// A completed job removes its set; a stopped one saves its final
    /// bookmark. Does disk I/O: call after the job and session locks are
    /// released.
    pub(crate) fn close(self) {
        match self.end {
            JobEnd::Completed => {
                // Only this job's set: the next job may already have begun
                // its own while this one was being closed.
                let job_id = self.recorder.job_id();
                self.recorder.finish();
                log_failure(
                    "remove a completed job's recovery files",
                    store::discard_job(job_id),
                );
            }
            JobEnd::Stopped { by_job_content } => log_failure(
                "save the stopped job's bookmark",
                self.recorder
                    .on_stop(self.acked_run_lines, self.status.as_ref(), by_job_content),
            ),
        }
    }
}

/// For a job whose final progress is `progress`. `None` when the job did not
/// end or was not recorded.
pub(crate) fn take_ended(
    ctx: &ServiceContext,
    progress: &JobProgress,
    session: Option<&MachineSessionHandle>,
) -> Option<EndedRecording> {
    let end = match progress.state {
        JobState::Completed => JobEnd::Completed,
        JobState::Failed | JobState::Cancelled => JobEnd::Stopped {
            by_job_content: stop_caused_by_job_content(progress),
        },
        _ => return None,
    };
    if matches!(end, JobEnd::Completed) && !ctx_job_is_frame(ctx) {
        clear_refusal(ctx);
    }
    take_with(ctx, end, progress, session)
}

fn ctx_job_is_frame(ctx: &ServiceContext) -> bool {
    ctx.job_resources
        .lock()
        .map(|resources| resources.is_frame)
        .unwrap_or(false)
}

/// For a job the user cancelled.
pub(crate) fn take_cancelled(
    ctx: &ServiceContext,
    progress: &JobProgress,
    session: Option<&MachineSessionHandle>,
) -> Option<EndedRecording> {
    let end = JobEnd::Stopped {
        by_job_content: false,
    };
    take_with(ctx, end, progress, session)
}

fn take_with(
    ctx: &ServiceContext,
    end: JobEnd,
    progress: &JobProgress,
    session: Option<&MachineSessionHandle>,
) -> Option<EndedRecording> {
    let recorder = take_recorder(ctx)?;
    Some(EndedRecording {
        recorder,
        end,
        acked_run_lines: progress.acknowledged_lines,
        status: machine_status(session),
    })
}

/// Take the recorder out. Holds `ctx.job_recovery` only for the take.
pub(crate) fn take_recorder(ctx: &ServiceContext) -> Option<JobRecoveryRecorder> {
    slot(ctx).take()
}

/// The job slot was cleared on a path without its own recovery hook
/// (Disconnect, quitting, a frame that failed). The set keeps its last
/// bookmark. Called while holding `ctx.job`, so the writer thread is stopped
/// on a thread of its own and the caller never waits for the disk.
pub(crate) fn release_after_job_cleared(ctx: &ServiceContext) {
    if let Some(recorder) = take_recorder(ctx) {
        finish_in_background(recorder);
    }
}

fn finish_in_background(recorder: JobRecoveryRecorder) {
    // If the thread cannot start, the recorder is dropped here, which
    // finishes it on this thread instead.
    let spawned = std::thread::Builder::new()
        .name("job-recovery-finish".into())
        .spawn(move || recorder.finish());
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not finish the job recovery bookmark in the background");
    }
}

fn blocker_slot(ctx: &ServiceContext) -> MutexGuard<'_, Option<ContinueBlocker>> {
    ctx.job_recovery_blocker
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Forget why the last job could not be continued.
pub(crate) fn clear_refusal(ctx: &ServiceContext) {
    *blocker_slot(ctx) = None;
}

/// Forget how the last check, start or frame of a continuation ended, so
/// bug reports never show it for another job's set.
pub(crate) fn clear_last_check(ctx: &ServiceContext) {
    *ctx.job_recovery_last_check
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
}

/// Why the last job, which was not recorded, cannot be continued.
pub(crate) fn refusal(ctx: &ServiceContext) -> Option<ContinueBlocker> {
    *blocker_slot(ctx)
}

fn slot(ctx: &ServiceContext) -> MutexGuard<'_, Option<JobRecoveryRecorder>> {
    ctx.job_recovery
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The status of a GRBL session whose machine position is known, with the
/// position in millimetres. `None` when the unit is not known.
fn machine_status(session: Option<&MachineSessionHandle>) -> Option<MachineStatus> {
    match session {
        Some(MachineSessionHandle::Grbl(grbl)) if grbl.machine_position_valid() => {
            let scale = report_scale_mm(grbl.settings())?;
            let mut status = grbl.last_status().clone();
            status.machine_position = position_in_mm(status.machine_position, scale);
            Some(status)
        }
        _ => None,
    }
}

fn log_failure(what: &str, result: ServiceResult<()>) {
    if let Err(error) = result {
        tracing::warn!(%error, "could not {what}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::job_recovery::store::tests::{record, write_gcode};
    use crate::test_support::PersistTestGuard;

    #[test]
    fn closing_a_completed_job_leaves_the_next_jobs_set() {
        let _guard = PersistTestGuard::new();
        let dir = store::recovery_dir().unwrap();
        write_gcode();
        let job_a = record(Uuid::new_v4());
        store::begin(&job_a).unwrap();
        let ended = EndedRecording {
            recorder: JobRecoveryRecorder::new(
                job_a.job_id,
                LineMap {
                    preamble_len: 0,
                    first_original_line: 0,
                },
                dir.clone(),
            ),
            end: JobEnd::Completed,
            acked_run_lines: 1,
            status: None,
        };

        // Job B starts after A ended and before A is closed.
        store::discard().unwrap();
        write_gcode();
        let job_b = record(Uuid::new_v4());
        store::begin(&job_b).unwrap();

        ended.close();

        let saved = store::load().unwrap().expect("job B's set survives");
        assert_eq!(saved.record.job_id, job_b.job_id);
    }
}
