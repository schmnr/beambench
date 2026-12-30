//! Continuing a stopped job: report its recovery set, check that the
//! machine is still the same machine in the same place, and stream the rest
//! of the saved G-code from a restart point. The job is never regenerated
//! from the drawing.
//!
//! Lock rule: the session is read in short steps and dropped. The G-code
//! file is hashed and scanned with no `ctx.job`, `ctx.session` or
//! `ctx.job_recovery` held, one line at a time in a single pass, so a large
//! job is never held in memory. Nothing here takes `ctx.job` or
//! `ctx.session` while holding `ctx.job_recovery`. Every refusal happens
//! before anything is sent to the machine and leaves the recovery set as it
//! was. Only "nothing left to burn" removes it.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::{JobProgress, MachinePosition};
use beambench_core::MachineProfile;
use beambench_grbl::resume::{
    AirAssistOn, ResumeScan, choose_restart_point, rebuilt_start_from, scan_saved_job,
};
use beambench_grbl::{GcodeSpool, GrblError, RestartPoint};
use beambench_preview::PreviewData;
use beambench_streamer::JobController;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use super::ContinueBlocker;
use super::live::{
    NewJobRecording, clear_last_check, clear_refusal, controller_settings_snapshot, position_in_mm,
    refusal, report_scale_mm,
};
use super::recorder::{JobRecoveryRecorder, LineMap};
use super::store::{self, JobRecoveryRecord, LoadedRecovery};
use crate::context::ServiceContext;
use crate::ops::machine;
use crate::runtime::MachineSessionHandle;
use crate::{ServiceError, ServiceResult};

/// How far the homing endpoint may differ from the one recorded.
const POSITION_TOLERANCE_MM: f64 = 0.2;
/// How far the work offset may differ from the one recorded.
const OFFSET_TOLERANCE_MM: f64 = 0.01;
/// How long to wait for a work offset reported after homing. The controller
/// sends it in the first report after a reset and again every few reports.
const OFFSET_WAIT: Duration = Duration::from_secs(10);
const OFFSET_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Raster rows to back up so the first row of the continuation is a full one.
const RASTER_MARGIN_ROWS: usize = 2;

#[derive(Debug, Clone, Serialize)]
pub struct JobRecoverySummary {
    pub job_id: Option<Uuid>,
    pub project_name: Option<String>,
    pub percent_done: Option<u8>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub blocker: Option<ContinueBlocker>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestartPointView {
    pub line: usize,
    pub sequence: usize,
    pub fraction: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobContinuePlan {
    pub preview: PreviewData,
    pub restart_points: Vec<RestartPointView>,
    pub suggested: usize,
}

fn refuse(blocker: ContinueBlocker, message: &str) -> ServiceError {
    ServiceError::invalid_state(message).with_details(json!({ "blocker": blocker }))
}

fn needs_home() -> ServiceError {
    ServiceError::invalid_state("Home the machine before continuing the job.")
        .with_details(json!({ "needs_home": true }))
}

/// Right before a continuation sends anything, with the session lock held:
/// the position must still be trusted and the controller idle, by the
/// status the session already holds. Checking the saved file takes seconds,
/// and an alarm in that time would otherwise reach the job's first line.
pub(crate) fn recheck_at_launch(
    ctx: &ServiceContext,
    session: Option<&MachineSessionHandle>,
) -> ServiceResult<()> {
    let session = session.ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    if !ctx.machine_coordinates_valid.load(Ordering::Acquire) {
        return Err(needs_home());
    }
    machine::require_idle_ready_for_motion(session, "Continue")
}

/// Keep a short note of how the latest check, start or frame ended, for bug
/// reports: ok, the blocker, needs_home, nothing_left or error. Never a path,
/// a name or G-code.
fn note_last_check<T>(
    ctx: &ServiceContext,
    what: &str,
    result: ServiceResult<T>,
) -> ServiceResult<T> {
    let outcome = match &result {
        Ok(_) => "ok".to_owned(),
        Err(error) => {
            let details = error.details.as_ref();
            if let Some(blocker) = details
                .and_then(|d| d.get("blocker"))
                .and_then(|b| b.as_str())
            {
                format!("blocked ({blocker})")
            } else if details.and_then(|d| d.get("needs_home")).is_some() {
                "needs_home".to_owned()
            } else if error.message == "Nothing is left to burn." {
                "nothing_left".to_owned()
            } else {
                "error".to_owned()
            }
        }
    };
    *ctx.job_recovery_last_check
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(format!("{what}: {outcome}"));
    result
}

/// One line for bug reports about the recovery set: the job id, the blocker,
/// the suggested restart line, how far it got and the last check. With no
/// set, why the last job cannot be continued, or `None` when there is no
/// such reason. No names, paths or G-code.
pub fn report_line(ctx: &ServiceContext) -> Option<String> {
    let last_check = ctx
        .job_recovery_last_check
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| "none".to_owned());
    let loaded = match store::load() {
        Ok(None) => {
            return refusal(ctx).map(|blocker| {
                format!(
                    "Job recovery: no set, last job cannot continue: blocker {}",
                    blocker_name(blocker)
                )
            });
        }
        Ok(Some(loaded)) => loaded,
        Err(blocker) => {
            return Some(format!(
                "Job recovery: set unusable, blocker {}, last check: {last_check}",
                blocker_name(blocker)
            ));
        }
    };
    let summary = get_job_recovery(ctx).ok().flatten();
    let blocker = summary.as_ref().and_then(|s| s.blocker).map_or_else(
        || "can continue".to_owned(),
        |b| format!("blocker {}", blocker_name(b)),
    );
    let percent = summary
        .as_ref()
        .and_then(|s| s.percent_done)
        .map_or_else(|| "unknown".to_owned(), |p| format!("{p}%"));
    let restart = choose_restart_point(
        &loaded.record.index.restart_points,
        loaded.bookmark.acked_line,
        RASTER_MARGIN_ROWS,
    )
    .map_or_else(
        || "none".to_owned(),
        |index| loaded.record.index.restart_points[index].line.to_string(),
    );
    Some(format!(
        "Job recovery: set present, job {}, {percent} done, {blocker}, suggested restart line {restart}, last check: {last_check}",
        loaded.record.job_id
    ))
}

fn blocker_name(blocker: ContinueBlocker) -> String {
    serde_json::to_value(blocker)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_owned())
}

fn refuse_loaded(blocker: ContinueBlocker) -> ServiceError {
    let message = match blocker {
        ContinueBlocker::UnsupportedVersion => {
            "The saved job was made by a different version of Beam Bench."
        }
        _ => "The saved job is damaged and cannot be continued.",
    };
    refuse(blocker, message)
}

fn active_profile_id(ctx: &ServiceContext) -> ServiceResult<Option<String>> {
    let settings = ctx
        .settings
        .lock()
        .map_err(|e| ServiceError::internal(format!("settings lock poisoned: {e}")))?;
    Ok(settings.active_profile_id.map(|id| id.to_string()))
}

/// What the stopped job left behind, and whether it can be continued.
pub fn get_job_recovery(ctx: &ServiceContext) -> ServiceResult<Option<JobRecoverySummary>> {
    let loaded = match store::load() {
        // No set: a job that was not recorded may say why.
        Ok(None) => {
            return Ok(refusal(ctx).map(|blocker| JobRecoverySummary {
                job_id: None,
                project_name: None,
                percent_done: None,
                stopped_at: None,
                blocker: Some(blocker),
            }));
        }
        Ok(Some(loaded)) => loaded,
        // Unusable files: nothing to show, but the set can still be discarded.
        Err(blocker) => {
            return Ok(Some(JobRecoverySummary {
                job_id: None,
                project_name: None,
                percent_done: None,
                stopped_at: None,
                blocker: Some(blocker),
            }));
        }
    };
    let LoadedRecovery {
        record, bookmark, ..
    } = loaded;
    let blocker = if active_profile_id(ctx)?.as_deref() != Some(record.profile_id.as_str()) {
        Some(ContinueBlocker::DifferentMachine)
    } else if bookmark.stopped_by_job_content {
        Some(ContinueBlocker::JobContent)
    } else {
        None
    };
    let percent_done = (bookmark.acked_line.saturating_mul(100) / record.line_count.max(1)).min(99);
    Ok(Some(JobRecoverySummary {
        job_id: Some(record.job_id),
        project_name: Some(record.project_name),
        percent_done: Some(percent_done as u8),
        stopped_at: Some(bookmark.written_at),
        blocker,
    }))
}

pub fn discard_job_recovery(ctx: &ServiceContext) -> ServiceResult<()> {
    clear_refusal(ctx);
    clear_last_check(ctx);
    store::discard()
}

/// What the session says right now.
struct SessionFacts {
    epoch: u64,
    homed: MachinePosition,
    /// In millimetres, from a status report received after the latest homing.
    offset: Option<MachinePosition>,
    settings: BTreeMap<String, String>,
}

/// Read the session. The position must be trusted and the machine idle.
fn read_session(ctx: &ServiceContext) -> ServiceResult<SessionFacts> {
    // Brings the session up to date, including a homing that just finished.
    machine::machine_status(ctx)?;
    let session_lock = ctx
        .session
        .lock()
        .map_err(|e| ServiceError::internal(format!("session lock poisoned: {e}")))?;
    let epoch = ctx.session_epoch.load(Ordering::Acquire);
    let session = session_lock
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Grbl(grbl) = session else {
        return Err(refuse(
            ContinueBlocker::NotGrbl,
            "Only a GRBL machine can continue a stopped job.",
        ));
    };
    if !ctx.machine_coordinates_valid.load(Ordering::Acquire) {
        return Err(needs_home());
    }
    machine::require_idle_ready_for_motion(session, "Continue")?;
    let homed = grbl.homed_position().ok_or_else(needs_home)?;
    Ok(SessionFacts {
        epoch,
        homed,
        // In millimetres, like the record. Without a known unit there is no
        // offset to compare.
        offset: report_scale_mm(grbl.settings())
            .zip(grbl.work_offset_since_homing())
            .map(|(scale, offset)| position_in_mm(offset, scale)),
        settings: {
            let mut settings = controller_settings_snapshot(grbl);
            if grbl.experimental_mode()
                || grbl.driver() != beambench_common::controller_choice::ControllerDriverId::Grbl
            {
                settings.remove("CLUSTER");
            }
            settings
        },
    })
}

/// The work offset reported after the latest homing, asking the controller
/// for status until one arrives or `wait` is over.
fn offset_after_homing(
    ctx: &ServiceContext,
    mut facts: SessionFacts,
    wait: Duration,
) -> ServiceResult<(SessionFacts, MachinePosition)> {
    let deadline = Instant::now() + wait;
    loop {
        if let Some(offset) = facts.offset {
            return Ok((facts, offset));
        }
        if Instant::now() >= deadline {
            return Err(refuse(
                ContinueBlocker::OffsetChanged,
                "The controller did not report its work offset after homing, so it cannot be confirmed.",
            ));
        }
        std::thread::sleep(OFFSET_POLL_INTERVAL);
        let epoch = facts.epoch;
        facts = read_session(ctx)?;
        if facts.epoch != epoch {
            return Err(ServiceError::invalid_state(
                "The machine connection changed. Check the job again.",
            ));
        }
    }
}

/// A set that passed every check against the machine that is connected now.
struct Verified {
    loaded: LoadedRecovery,
    /// What the pass over the saved file found, including the state after
    /// the restart line and the box still to burn when one was asked for.
    scan: ResumeScan,
    epoch: u64,
    cluster_limit: u8,
    profile: MachineProfile,
    lower_bound: usize,
}

fn differs(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() > tolerance
}

/// Run every check, in order, without sending anything to the machine.
/// With `restart_line`, the same pass over the file also keeps the state
/// after that line and the box of the moves still to burn from it.
fn verify(
    ctx: &ServiceContext,
    offset_wait: Duration,
    restart_line: Option<usize>,
) -> ServiceResult<Verified> {
    let loaded = match store::load() {
        Ok(Some(loaded)) => loaded,
        Ok(None) => {
            return Err(ServiceError::not_found(
                "There is no stopped job to continue.",
            ));
        }
        Err(blocker) => return Err(refuse_loaded(blocker)),
    };
    let record = &loaded.record;
    let mut facts = read_session(ctx)?;
    if !record.controller_settings.contains_key("CLUSTER") {
        facts.settings.remove("CLUSTER");
    }

    let profile = machine::active_profile(ctx)?;
    if profile.id.to_string() != record.profile_id {
        return Err(refuse(
            ContinueBlocker::DifferentMachine,
            "This job was started on a different machine profile.",
        ));
    }
    if loaded.bookmark.stopped_by_job_content {
        return Err(refuse(
            ContinueBlocker::JobContent,
            "The controller refused this job, so continuing it would stop it again.",
        ));
    }
    if record.controller_settings.contains_key("CLUSTER")
        && (!profile.grbl_raster_clustering || profile.firmware_type != "grbl")
    {
        return Err(refuse(
            ContinueBlocker::SettingsChanged,
            "This job requires GRBL raster clustering on the original profile.",
        ));
    }
    if facts.settings != record.controller_settings {
        return Err(refuse(
            ContinueBlocker::SettingsChanged,
            "The controller settings changed since the job stopped.",
        ));
    }
    if differs(
        facts.homed.x,
        record.homed_position[0],
        POSITION_TOLERANCE_MM,
    ) || differs(
        facts.homed.y,
        record.homed_position[1],
        POSITION_TOLERANCE_MM,
    ) {
        return Err(refuse(
            ContinueBlocker::PositionMismatch,
            "The machine homed to a different place than when the job started.",
        ));
    }
    let (facts, offset) = offset_after_homing(ctx, facts, offset_wait)?;
    if differs(offset.x, record.work_offset[0], OFFSET_TOLERANCE_MM)
        || differs(offset.y, record.work_offset[1], OFFSET_TOLERANCE_MM)
    {
        return Err(refuse(
            ContinueBlocker::OffsetChanged,
            "The work origin changed since the job stopped.",
        ));
    }

    // No lock is held while the file is read, once, a line at a time.
    let damaged = || refuse_loaded(ContinueBlocker::FileDamaged);
    let last_work_xy = loaded
        .bookmark
        .last_machine_xy
        .map(|[x, y]| (x - offset.x, y - offset.y));
    let mut scan = ResumeScan::new(loaded.bookmark.acked_line, last_work_xy)
        .position_seen_at(loaded.bookmark.position_acked_line);
    if let Some(line) = restart_line {
        scan = scan
            .keep_state_after(line)
            .keep_move_bounds(line.saturating_add(1), record.index.body_end_line);
    }
    let scanned = std::fs::File::open(&loaded.gcode_path)
        .and_then(|file| scan_saved_job(file, scan))
        .map_err(|_| damaged())?;
    if !scanned.sha256.eq_ignore_ascii_case(&record.gcode_sha256)
        || scanned.line_count != record.line_count
    {
        return Err(damaged());
    }
    let scan = scanned.scan;
    let cluster_limit = match record.controller_settings.get("CLUSTER") {
        Some(limit) => limit
            .parse::<u8>()
            .ok()
            .filter(|n| (2..=16).contains(n))
            .ok_or_else(damaged)?,
        None => 0,
    };
    if scan.max_cluster_samples() > usize::from(cluster_limit) {
        return Err(damaged());
    }
    let lower_bound = scan.lower_bound();
    if lower_bound >= record.index.body_end_line {
        // Everything that burns was already done.
        if let Err(error) = store::discard_job(record.job_id) {
            tracing::warn!(%error, "could not remove the recovery set of a finished job");
        }
        return Err(ServiceError::invalid_state("Nothing is left to burn.")
            .with_details(json!({ "nothing_left": true })));
    }
    Ok(Verified {
        epoch: facts.epoch,
        cluster_limit,
        loaded,
        scan,
        profile,
        lower_bound,
    })
}

/// The preview sequence of a plan segment. A segment the Preview does not
/// draw takes the nearest drawn one before it.
fn preview_sequence(sequences: &[Option<usize>], segment: usize) -> usize {
    sequences
        .get(segment)
        .copied()
        .flatten()
        .or_else(|| sequences.iter().take(segment).rev().find_map(|s| *s))
        .or_else(|| sequences.iter().skip(segment).find_map(|s| *s))
        .unwrap_or(0)
}

impl Verified {
    /// The restart points that may be chosen: up to the one holding the
    /// running-line lower bound. Later ones may have been buffered by the
    /// controller and never run.
    fn offered_points(&self) -> &[RestartPoint] {
        let points = &self.loaded.record.index.restart_points;
        let last = points
            .iter()
            .rposition(|point| point.line <= self.lower_bound)
            .unwrap_or(0);
        &points[..points.len().min(last + 1)]
    }

    /// The offered restart point at `restart_line`, or why there is none.
    /// Refuses before anything is sent.
    fn offered_point(&self, restart_line: usize) -> ServiceResult<&RestartPoint> {
        self.offered_points()
            .iter()
            .find(|point| point.line == restart_line)
            .ok_or_else(|| {
                ServiceError::invalid_input("That line is not a place where the job can restart.")
            })
    }
}

fn restart_point_views(
    record: &JobRecoveryRecord,
    offered: usize,
    suggested: usize,
) -> Vec<RestartPointView> {
    let index = &record.index;
    let reached = offered.max(suggested + 1);
    index
        .restart_points
        .iter()
        .take(reached)
        .map(|point| {
            let first = index
                .segment_first_line
                .get(point.segment)
                .copied()
                .unwrap_or(point.line);
            let next = index
                .segment_first_line
                .get(point.segment + 1)
                .copied()
                .unwrap_or(index.body_end_line);
            let fraction = if next > first {
                ((point.line.saturating_sub(first)) as f64 / (next - first) as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            RestartPointView {
                line: point.line,
                sequence: preview_sequence(&record.segment_preview_sequence, point.segment),
                fraction,
            }
        })
        .collect()
}

/// Check that the stopped job can be continued on this machine now, and
/// offer where to restart. Sends nothing to the machine.
pub fn check_job_continue(ctx: &ServiceContext) -> ServiceResult<JobContinuePlan> {
    note_last_check(ctx, "check", check_job_continue_waiting(ctx, OFFSET_WAIT))
}

fn check_job_continue_waiting(
    ctx: &ServiceContext,
    offset_wait: Duration,
) -> ServiceResult<JobContinuePlan> {
    let verified = verify(ctx, offset_wait, None)?;
    let record = &verified.loaded.record;
    let suggested = choose_restart_point(
        &record.index.restart_points,
        verified.lower_bound,
        RASTER_MARGIN_ROWS,
    )
    .ok_or_else(|| refuse_loaded(ContinueBlocker::FileDamaged))?;
    let preview = store::load_preview(record.job_id)
        .map_err(|_| refuse_loaded(ContinueBlocker::FileDamaged))?;
    Ok(JobContinuePlan {
        preview,
        restart_points: restart_point_views(record, verified.offered_points().len(), suggested),
        suggested,
    })
}

/// Stream the rest of the stopped job from the restart point at
/// `restart_line`. The saved G-code is sent as it was; the open project is
/// never read.
pub fn start_job_continue(ctx: &ServiceContext, restart_line: usize) -> ServiceResult<JobProgress> {
    note_last_check(
        ctx,
        "start",
        start_job_continue_with(ctx, restart_line, &|| {}),
    )
}

/// `start_job_continue`, calling `between` once everything is checked and
/// before the job is launched.
fn start_job_continue_with(
    ctx: &ServiceContext,
    restart_line: usize,
    between: &dyn Fn(),
) -> ServiceResult<JobProgress> {
    let estop_generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let verified = verify(ctx, OFFSET_WAIT, Some(restart_line))?;
    let record = &verified.loaded.record;
    let point = verified.offered_point(restart_line)?;
    let air_assist = point.air_assist_on.then(|| AirAssistOn {
        gcode: &record.air_assist_on_gcode,
        delay_ms: record.air_assist_on_delay_ms,
    });
    let preamble = verified
        .scan
        .state_after()
        .and_then(|state| rebuilt_start_from(state, &record.gcode_prefix, air_assist))
        .ok_or_else(|| refuse_loaded(ContinueBlocker::FileDamaged))?;
    // Hashes the file again: it must be the one that was checked.
    let spool = GcodeSpool::open_continuation(
        &verified.loaded.gcode_path,
        &record.gcode_sha256,
        &preamble,
        restart_line + 1,
    )
    .map_err(|error| match error {
        GrblError::GcodeError(_) => refuse_loaded(ContinueBlocker::FileDamaged),
        other => ServiceError::machine(format!("Could not prepare the saved job: {other}")),
    })?;
    let job = JobController::from_continuation(spool, verified.profile.transfer_mode);
    // The folder is resolved here, on the calling thread.
    let recorder = JobRecoveryRecorder::new(
        record.job_id,
        LineMap {
            preamble_len: preamble.len(),
            first_original_line: restart_line + 1,
        },
        store::recovery_dir()?,
    );
    let bookmark = &verified.loaded.bookmark;
    let mut recording = NewJobRecording::continuation(
        recorder,
        (bookmark.feed_override, bookmark.spindle_override),
    );

    recording.raster_cluster_limit = verified.cluster_limit;
    between();
    let gate = machine::begin_job_launch(ctx, estop_generation)?;
    machine::launch_grbl_job(
        ctx,
        gate,
        job,
        verified.epoch,
        None,
        &verified.profile,
        recording,
        // Finishing a stopped job finishes its part.
        machine::run_record_for(ctx, record.project_id, record.advancing_text_ids.clone()),
        &|| true,
    )
}

/// Trace, laser off, a rectangle around the part of the saved job that is
/// still to burn from the restart point at `restart_line`, so the operator can
/// check that the material has not moved. Runs every check `start_job_continue`
/// does and sends nothing when one refuses. The rectangle is worked out from
/// the saved G-code, which is already in the controller's work coordinates, so
/// the open project is never read. The recovery set is left as it was.
pub fn frame_job_continue_remainder(
    ctx: &ServiceContext,
    restart_line: usize,
) -> ServiceResult<JobProgress> {
    note_last_check(
        ctx,
        "frame",
        frame_job_continue_remainder_with(ctx, restart_line, &|| {}),
    )
}

/// `frame_job_continue_remainder`, calling `between` once everything is
/// checked and before the frame is started.
fn frame_job_continue_remainder_with(
    ctx: &ServiceContext,
    restart_line: usize,
    between: &dyn Fn(),
) -> ServiceResult<JobProgress> {
    let estop_generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let verified = verify(ctx, OFFSET_WAIT, Some(restart_line))?;
    verified.offered_point(restart_line)?;
    let (min_x, min_y, max_x, max_y) = verified
        .scan
        .move_bounds()
        .ok_or_else(|| ServiceError::invalid_state("Nothing is left to burn."))?;
    let bounds = Bounds::new(Point2D::new(min_x, min_y), Point2D::new(max_x, max_y));
    between();
    machine::start_grbl_frame_in_work_coordinates(ctx, &bounds, estop_generation, verified.epoch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::machine::tests::{
        INCH_IDLE, INCH_RUN, INCH_STOPPED, RECOVERY_IDLE, RECOVERY_RUN, RECOVERY_STOPPED,
        RecordingTransportState, ack_and_tick, cancel_job_for_cleanup, cancelled_recorded_job,
        cancelled_recorded_job_reporting, homed_grbl_context, homed_grbl_context_reporting,
        run_job_to_completion,
    };
    use crate::test_support::PersistTestGuard;
    use beambench_common::machine::JobState;
    use beambench_core::{MachineProfile, Project};
    use beambench_grbl::resume::rebuilt_start;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    type Wire = Arc<Mutex<RecordingTransportState>>;

    struct Stopped {
        _guard: PersistTestGuard,
        ctx: Arc<ServiceContext>,
        wire: Wire,
        saved: store::LoadedRecovery,
    }

    /// An eligible job that ran a little and was cancelled; the machine was
    /// homed again afterwards and its position is trusted.
    fn stopped_job() -> Stopped {
        let guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        let (saved, _running) = cancelled_recorded_job(&ctx, &wire);
        wait_for_preview(saved.record.job_id);
        Stopped {
            _guard: guard,
            ctx,
            wire,
            saved,
        }
    }

    fn wait_for_preview(job_id: Uuid) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while store::load_preview(job_id).is_err() {
            assert!(Instant::now() < deadline, "the preview was never saved");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Home again and let the controller report `report` when it finishes.
    fn rehome_reporting(stopped: &Stopped, report: &str) {
        let mut lock = stopped.ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(session)) = lock.as_mut() else {
            panic!("a connected GRBL session");
        };
        session.home().unwrap();
        stopped
            .wire
            .lock()
            .unwrap()
            .rx
            .extend(["ok", report].map(String::from));
        session.poll().unwrap();
        assert!(session.homed_position().is_some());
    }

    /// What the machine has been sent so far.
    fn wire_mark(wire: &Wire) -> (usize, usize) {
        let state = wire.lock().unwrap();
        (state.lines.len(), state.bytes.len())
    }

    /// Nothing but status queries went out since `mark`.
    fn assert_nothing_sent(wire: &Wire, mark: (usize, usize)) {
        let state = wire.lock().unwrap();
        assert_eq!(state.lines.len(), mark.0, "a line was sent");
        for bytes in &state.bytes[mark.1..] {
            assert_eq!(bytes.as_slice(), b"?", "a realtime or motion byte was sent");
        }
    }

    fn file_lines(saved: &store::LoadedRecovery) -> Vec<String> {
        std::fs::read_to_string(&saved.gcode_path)
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
    }

    fn blocker_of(error: &ServiceError) -> Option<ContinueBlocker> {
        serde_json::from_value(error.details.as_ref()?.get("blocker")?.clone()).ok()
    }

    fn expect_blocker(result: ServiceResult<impl std::fmt::Debug>, blocker: ContinueBlocker) {
        let error = result.expect_err("the continuation should be refused");
        assert_eq!(blocker_of(&error), Some(blocker), "{error}");
    }

    fn set_bookmark(stopped: &Stopped, change: impl FnOnce(&mut store::Bookmark)) {
        let mut bookmark = stopped.saved.bookmark.clone();
        change(&mut bookmark);
        store::write_bookmark(&bookmark).unwrap();
    }

    fn set_record(stopped: &Stopped, change: impl FnOnce(&mut store::JobRecoveryRecord)) {
        let mut record = stopped.saved.record.clone();
        change(&mut record);
        let dir = store::recovery_dir().unwrap();
        store::write_atomic(
            &dir.join("record.json"),
            &serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
    }

    /// The set on disk is exactly what it was after the stop.
    fn assert_set_untouched(stopped: &Stopped) {
        let after = store::load().unwrap().expect("the set is still there");
        assert_eq!(after.record, stopped.saved.record);
        assert_eq!(after.bookmark, stopped.saved.bookmark);
        assert_eq!(
            std::fs::read(&after.gcode_path).unwrap(),
            std::fs::read(&stopped.saved.gcode_path).unwrap()
        );
    }

    /// The lines a continuation from `restart_line` has to send.
    fn expected_stream(saved: &store::LoadedRecovery, restart_line: usize) -> Vec<String> {
        let lines = file_lines(saved);
        let point = saved
            .record
            .index
            .restart_points
            .iter()
            .find(|p| p.line == restart_line)
            .unwrap();
        let air = point
            .air_assist_on
            .then(|| beambench_grbl::resume::AirAssistOn {
                gcode: &saved.record.air_assist_on_gcode,
                delay_ms: saved.record.air_assist_on_delay_ms,
            });
        let mut expected =
            rebuilt_start(&lines, restart_line, "", air).expect("a restartable line");
        expected.extend(lines[restart_line + 1..].iter().cloned());
        expected
    }

    #[test]
    fn summary_reports_progress_and_no_blocker() {
        let stopped = stopped_job();

        let summary = get_job_recovery(&stopped.ctx).unwrap().expect("a set");

        let record = &stopped.saved.record;
        assert_eq!(summary.job_id, Some(record.job_id));
        assert_eq!(summary.project_name.as_deref(), Some("Frame"));
        let expected = (stopped.saved.bookmark.acked_line * 100 / record.line_count).min(99);
        assert_eq!(summary.percent_done, Some(expected as u8));
        assert_eq!(summary.stopped_at, Some(stopped.saved.bookmark.written_at));
        assert_eq!(summary.blocker, None);
    }

    #[test]
    fn inch_controller_is_recorded_and_checked_in_millimetres() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context_reporting(true, true);
        let (saved, _running) =
            cancelled_recorded_job_reporting(&ctx, &wire, [INCH_IDLE, INCH_RUN, INCH_STOPPED]);
        wait_for_preview(saved.record.job_id);

        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(close(saved.record.work_offset[0], 5.08));
        assert!(close(saved.record.work_offset[1], 2.54));
        let xy = saved.bookmark.last_machine_xy.expect("a last position");
        assert!(close(xy[0], 0.22 * 25.4), "{xy:?}");
        assert!(close(xy[1], 0.26 * 25.4), "{xy:?}");

        // The machine is unchanged: the check accepts it.
        let plan = check_job_continue(&ctx).unwrap();
        assert!(!plan.restart_points.is_empty());
    }

    fn only_the_reason(summary: &JobRecoverySummary, blocker: ContinueBlocker) {
        assert_eq!(summary.blocker, Some(blocker));
        assert_eq!(summary.job_id, None);
        assert_eq!(summary.project_name, None);
        assert_eq!(summary.percent_done, None);
        assert_eq!(summary.stopped_at, None);
    }

    /// A job on a machine without home switches runs but is not recorded;
    /// it is started and then cancelled.
    fn cancelled_ineligible_job() -> (PersistTestGuard, Arc<ServiceContext>, Wire) {
        let guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let started = crate::ops::machine::start_job(&ctx).unwrap();
        let running = ack_and_tick(&ctx, &wire, &started, RECOVERY_RUN);
        assert_eq!(running.state, JobState::Running);
        wire.lock()
            .unwrap()
            .status_on_query
            .push_back(RECOVERY_STOPPED.into());
        cancel_job_for_cleanup(&ctx);
        // The stop reset the controller; home it again for the next job.
        {
            let mut lock = ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(session)) = lock.as_mut() else {
                panic!("a connected GRBL session");
            };
            session.mark_ready().unwrap();
            session.home().unwrap();
            wire.lock().unwrap().rx.extend(
                [
                    "ok",
                    RECOVERY_IDLE,
                    "<Idle|MPos:1,1,0|FS:0,0>",
                    RECOVERY_IDLE,
                ]
                .map(String::from),
            );
            session.poll().unwrap();
        }
        ctx.machine_coordinates_valid
            .store(true, std::sync::atomic::Ordering::Release);
        (guard, ctx, wire)
    }

    #[test]
    fn ineligible_stopped_job_reports_why() {
        let (_guard, ctx, _wire) = cancelled_ineligible_job();

        let summary = get_job_recovery(&ctx).unwrap().expect("a reason");

        only_the_reason(&summary, ContinueBlocker::NoHomeSwitches);
    }

    #[test]
    fn ineligible_completed_job_reports_nothing() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let started = crate::ops::machine::start_job(&ctx).unwrap();

        run_job_to_completion(&ctx, &wire, started);

        assert!(get_job_recovery(&ctx).unwrap().is_none());
    }

    #[test]
    fn discard_clears_ineligible_reason() {
        let (_guard, ctx, _wire) = cancelled_ineligible_job();
        assert!(get_job_recovery(&ctx).unwrap().is_some());

        discard_job_recovery(&ctx).unwrap();

        assert!(get_job_recovery(&ctx).unwrap().is_none());
    }

    #[test]
    fn next_job_clears_ineligible_reason() {
        let (_guard, ctx, wire) = cancelled_ineligible_job();
        assert!(get_job_recovery(&ctx).unwrap().is_some());
        // The machine now has home switches, so the next job is recorded.
        ctx.settings.lock().unwrap().machine_profiles[0].homing_enabled = true;

        crate::ops::machine::start_job(&ctx).unwrap();

        assert!(ctx.job_recovery_blocker.lock().unwrap().is_none());
        cancel_job_for_cleanup(&ctx);
        let _ = wire;
    }

    #[test]
    fn frame_leaves_ineligible_reason() {
        let (_guard, ctx, wire) = cancelled_ineligible_job();

        let framed =
            crate::ops::machine::frame_job(&ctx, "rectangular", &[], false, Some(1000.0)).unwrap();
        run_job_to_completion(&ctx, &wire, framed);

        let summary = get_job_recovery(&ctx).unwrap().expect("a reason");
        only_the_reason(&summary, ContinueBlocker::NoHomeSwitches);
    }

    #[test]
    fn summary_without_a_set_is_none() {
        let _guard = PersistTestGuard::new();
        let (ctx, _wire) = homed_grbl_context(true);

        assert!(get_job_recovery(&ctx).unwrap().is_none());
    }

    #[test]
    fn summary_reports_different_machine() {
        let stopped = stopped_job();
        {
            let mut settings = stopped.ctx.settings.lock().unwrap();
            let other = MachineProfile::default();
            settings.active_profile_id = Some(other.id);
            settings.machine_profiles.push(other);
        }

        let summary = get_job_recovery(&stopped.ctx).unwrap().expect("a set");

        assert_eq!(summary.blocker, Some(ContinueBlocker::DifferentMachine));
        assert_eq!(summary.job_id, Some(stopped.saved.record.job_id));
    }

    #[test]
    fn summary_reports_a_job_that_stopped_itself() {
        let stopped = stopped_job();
        set_bookmark(&stopped, |b| b.stopped_by_job_content = true);

        let summary = get_job_recovery(&stopped.ctx).unwrap().expect("a set");

        assert_eq!(summary.blocker, Some(ContinueBlocker::JobContent));
    }

    #[test]
    fn summary_for_unreadable_set_offers_only_discard() {
        let stopped = stopped_job();
        std::fs::write(
            store::recovery_dir().unwrap().join("record.json"),
            b"{ not json",
        )
        .unwrap();

        let summary = get_job_recovery(&stopped.ctx).unwrap().expect("a set");

        assert_eq!(summary.job_id, None);
        assert_eq!(summary.project_name, None);
        assert_eq!(summary.percent_done, None);
        assert_eq!(summary.stopped_at, None);
        assert_eq!(summary.blocker, Some(ContinueBlocker::FileDamaged));
        discard_job_recovery(&stopped.ctx).unwrap();
        assert!(get_job_recovery(&stopped.ctx).unwrap().is_none());
    }

    #[test]
    fn check_requires_homing_first() {
        let stopped = stopped_job();
        {
            let mut lock = stopped.ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(session)) = lock.as_mut() else {
                panic!("a connected GRBL session");
            };
            // The homing was never acted on: the position is not trusted.
            session.take_homing_completed();
        }
        stopped
            .ctx
            .machine_coordinates_valid
            .store(false, std::sync::atomic::Ordering::Release);
        let mark = wire_mark(&stopped.wire);

        let error = check_job_continue(&stopped.ctx).expect_err("homing comes first");

        assert_eq!(error.details.as_ref().unwrap()["needs_home"], true);
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
    }

    #[test]
    fn check_refuses_position_mismatch() {
        let stopped = stopped_job();
        rehome_reporting(
            &stopped,
            "<Idle|MPos:0.500,0.000,0.000|WCO:0.000,0.000,0.000|FS:0,0|Ov:100,100,100>",
        );
        let mark = wire_mark(&stopped.wire);

        expect_blocker(
            check_job_continue(&stopped.ctx),
            ContinueBlocker::PositionMismatch,
        );

        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
    }

    #[test]
    fn check_refuses_changed_offset() {
        let stopped = stopped_job();
        rehome_reporting(
            &stopped,
            "<Idle|MPos:0.000,0.000,0.000|WCO:0.500,0.000,0.000|FS:0,0|Ov:100,100,100>",
        );
        let mark = wire_mark(&stopped.wire);

        expect_blocker(
            check_job_continue(&stopped.ctx),
            ContinueBlocker::OffsetChanged,
        );

        assert_nothing_sent(&stopped.wire, mark);
    }

    #[test]
    fn check_refuses_an_offset_older_than_the_homing() {
        let stopped = stopped_job();
        // The report that ends homing carries no offset; the cached one is
        // from before. Nothing later arrives, so the check cannot confirm it.
        rehome_reporting(&stopped, "<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        let mark = wire_mark(&stopped.wire);

        let started = Instant::now();
        let result = check_job_continue_waiting(&stopped.ctx, Duration::from_millis(300));

        expect_blocker(result, ContinueBlocker::OffsetChanged);
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert_nothing_sent(&stopped.wire, mark);
    }

    #[test]
    fn check_accepts_an_offset_reported_after_the_homing() {
        let stopped = stopped_job();
        rehome_reporting(&stopped, "<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        stopped
            .wire
            .lock()
            .unwrap()
            .status_on_query
            .push_back(RECOVERY_IDLE.into());

        check_job_continue_waiting(&stopped.ctx, Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn check_refuses_changed_controller_settings() {
        let stopped = stopped_job();
        {
            let mut lock = stopped.ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(session)) = lock.as_mut() else {
                panic!("a connected GRBL session");
            };
            stopped
                .wire
                .lock()
                .unwrap()
                .rx
                .push_back("$30=900".to_string());
            session.poll().unwrap();
            assert!(session.homed_position().is_some());
        }
        let mark = wire_mark(&stopped.wire);

        expect_blocker(
            check_job_continue(&stopped.ctx),
            ContinueBlocker::SettingsChanged,
        );

        assert_nothing_sent(&stopped.wire, mark);
    }

    #[test]
    fn check_refuses_different_machine() {
        let stopped = stopped_job();
        {
            let mut settings = stopped.ctx.settings.lock().unwrap();
            let other = MachineProfile::default();
            settings.active_profile_id = Some(other.id);
            settings.machine_profiles.push(other);
        }

        expect_blocker(
            check_job_continue(&stopped.ctx),
            ContinueBlocker::DifferentMachine,
        );
    }

    #[test]
    fn check_refuses_checksum_mismatch() {
        let stopped = stopped_job();
        let mut bytes = std::fs::read(&stopped.saved.gcode_path).unwrap();
        bytes.extend_from_slice(b"G1 X1 Y1\n");
        std::fs::write(&stopped.saved.gcode_path, bytes).unwrap();
        let mark = wire_mark(&stopped.wire);

        expect_blocker(
            check_job_continue(&stopped.ctx),
            ContinueBlocker::FileDamaged,
        );

        assert_nothing_sent(&stopped.wire, mark);
    }

    #[test]
    fn check_suggests_restart_before_stop() {
        let stopped = stopped_job();

        let plan = check_job_continue(&stopped.ctx).unwrap();

        let suggested = &plan.restart_points[plan.suggested];
        assert!(
            suggested.line <= stopped.saved.bookmark.acked_line,
            "{} vs {}",
            suggested.line,
            stopped.saved.bookmark.acked_line
        );
        assert!((0.0..=1.0).contains(&suggested.fraction));
        assert_eq!(
            plan.preview.stats.segment_count,
            stopped.saved.record.segment_preview_sequence.len()
        );
        assert!(
            plan.restart_points
                .windows(2)
                .all(|w| w[0].line < w[1].line)
        );
    }

    #[test]
    fn continue_streams_rebuilt_start_then_tail() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        // The set goes when the job finishes, so work this out first.
        let expected = expected_stream(&stopped.saved, restart_line);
        let mark = wire_mark(&stopped.wire);

        let progress = start_job_continue(&stopped.ctx, restart_line).unwrap();
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);

        let sent: Vec<String> = stopped.wire.lock().unwrap().lines[mark.0..].to_vec();
        assert_eq!(sent, expected);
        assert!(sent[..3] == ["G90", "G21", "M5"]);
        // The job finished: its set goes, as for any finished job.
        assert!(store::load().unwrap().is_none());
    }

    #[test]
    fn continue_ignores_edited_project() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        *stopped.ctx.project.lock().unwrap() = Some(Project::new("Something else"));
        let expected = expected_stream(&stopped.saved, restart_line);
        let mark = wire_mark(&stopped.wire);

        let progress = start_job_continue(&stopped.ctx, restart_line).unwrap();
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);

        let sent: Vec<String> = stopped.wire.lock().unwrap().lines[mark.0..].to_vec();
        assert_eq!(sent, expected);
    }

    #[test]
    fn second_stop_maps_back_to_original_lines() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let preamble_len = {
            let lines = file_lines(&stopped.saved);
            let point = stopped
                .saved
                .record
                .index
                .restart_points
                .iter()
                .find(|p| p.line == restart_line)
                .unwrap();
            let air = point
                .air_assist_on
                .then(|| beambench_grbl::resume::AirAssistOn {
                    gcode: &stopped.saved.record.air_assist_on_gcode,
                    delay_ms: stopped.saved.record.air_assist_on_delay_ms,
                });
            rebuilt_start(&lines, restart_line, "", air).unwrap().len()
        };

        let started = start_job_continue(&stopped.ctx, restart_line).unwrap();
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_some());
        let running = ack_and_tick(&stopped.ctx, &stopped.wire, &started, RECOVERY_RUN);
        assert_eq!(running.state, JobState::Running);
        assert!(running.acknowledged_lines > preamble_len);
        stopped
            .wire
            .lock()
            .unwrap()
            .status_on_query
            .push_back(RECOVERY_STOPPED.into());
        cancel_job_for_cleanup(&stopped.ctx);

        let after = store::load()
            .unwrap()
            .expect("the second stop keeps the set");
        assert_eq!(after.record, stopped.saved.record);
        let expected = restart_line + (running.acknowledged_lines - preamble_len);
        assert_eq!(after.bookmark.acked_line, expected + 1);
        assert!(after.bookmark.acked_line >= restart_line);
        assert_eq!(after.bookmark.last_machine_xy, Some([5.5, 6.5]));
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn nothing_left_discards_recovery() {
        let stopped = stopped_job();
        // Everything that burns was acknowledged.
        set_record(&stopped, |r| r.index.body_end_line = 1);
        set_bookmark(&stopped, |b| {
            b.acked_line = 300;
            b.position_acked_line = Some(300);
        });
        let mark = wire_mark(&stopped.wire);

        let error = check_job_continue(&stopped.ctx).expect_err("nothing is left");

        assert_eq!(error.details.as_ref().unwrap()["nothing_left"], true);
        assert!(store::load().unwrap().is_none());
        assert!(!store::recovery_dir().unwrap().join("job.gcode").exists());
        assert_nothing_sent(&stopped.wire, mark);
    }

    #[test]
    fn refused_continue_keeps_the_set() {
        let stopped = stopped_job();
        rehome_reporting(
            &stopped,
            "<Idle|MPos:0.500,0.000,0.000|WCO:0.000,0.000,0.000|FS:0,0|Ov:100,100,100>",
        );
        let restart_line = stopped.saved.record.index.restart_points[0].line;
        let mark = wire_mark(&stopped.wire);

        expect_blocker(
            check_job_continue(&stopped.ctx),
            ContinueBlocker::PositionMismatch,
        );
        expect_blocker(
            start_job_continue(&stopped.ctx, restart_line),
            ContinueBlocker::PositionMismatch,
        );

        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn start_requires_homing_first() {
        let stopped = stopped_job();
        {
            let mut lock = stopped.ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(session)) = lock.as_mut() else {
                panic!("a connected GRBL session");
            };
            session.take_homing_completed();
        }
        stopped
            .ctx
            .machine_coordinates_valid
            .store(false, std::sync::atomic::Ordering::Release);
        let restart_line = stopped.saved.record.index.restart_points[0].line;
        let mark = wire_mark(&stopped.wire);

        let error = start_job_continue(&stopped.ctx, restart_line).expect_err("home first");

        assert_eq!(error.details.as_ref().unwrap()["needs_home"], true);
        assert_eq!(
            stopped
                .ctx
                .job_recovery_last_check
                .lock()
                .unwrap()
                .as_deref(),
            Some("start: needs_home")
        );
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
    }

    /// The stopped job with restart points at lines 3, 5 and 7, stopped
    /// with line 9 acknowledged while the head was on line 5, the move from
    /// (0, 400) to (10, 400). Lines 6 to 8 were buffered, not run.
    fn stopped_on_line_five() -> Stopped {
        let mut stopped = stopped_job();
        set_record(&stopped, |record| {
            let first = record.index.restart_points[0];
            record.index.restart_points = [3, 5, 7]
                .into_iter()
                .map(|line| beambench_grbl::RestartPoint { line, ..first })
                .collect();
        });
        set_bookmark(&stopped, |bookmark| {
            bookmark.acked_line = 9;
            bookmark.last_machine_xy = Some([5.0, 400.0]);
        });
        stopped.saved = store::load().unwrap().unwrap();
        stopped
    }

    #[test]
    fn check_offers_no_restart_point_past_the_running_line() {
        let stopped = stopped_on_line_five();

        let plan = check_job_continue(&stopped.ctx).unwrap();

        let lines: Vec<usize> = plan.restart_points.iter().map(|p| p.line).collect();
        assert_eq!(lines, vec![3, 5], "line 7 may not have run yet");
        assert_eq!(plan.restart_points[plan.suggested].line, 5);
    }

    #[test]
    fn start_refuses_a_restart_point_past_the_running_line() {
        let stopped = stopped_on_line_five();
        let mark = wire_mark(&stopped.wire);

        assert!(start_job_continue(&stopped.ctx, 7).is_err());

        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn frame_refuses_a_restart_point_past_the_running_line() {
        let stopped = stopped_on_line_five();
        let mark = wire_mark(&stopped.wire);

        assert!(frame_job_continue_remainder(&stopped.ctx, 7).is_err());

        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn start_accepts_the_restart_point_holding_the_running_line() {
        let stopped = stopped_on_line_five();
        let expected = expected_stream(&stopped.saved, 5);
        let mark = wire_mark(&stopped.wire);

        let progress = start_job_continue(&stopped.ctx, 5).unwrap();
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);

        let sent: Vec<String> = stopped.wire.lock().unwrap().lines[mark.0..].to_vec();
        assert_eq!(sent, expected);
    }

    #[test]
    fn start_refuses_a_line_that_is_not_a_restart_point() {
        let stopped = stopped_job();
        let points = &stopped.saved.record.index.restart_points;
        let not_a_point = (0..stopped.saved.record.line_count)
            .find(|line| points.iter().all(|p| p.line != *line))
            .unwrap();
        let mark = wire_mark(&stopped.wire);

        assert!(start_job_continue(&stopped.ctx, not_a_point).is_err());

        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
    }

    /// The X/Y points of the moves in `lines`, with a missing axis carried.
    fn moved_points(lines: &[String]) -> Vec<(f64, f64)> {
        let word = |line: &str, letter: char| {
            line.split_whitespace()
                .find(|w| w.starts_with(letter))
                .and_then(|w| w[1..].parse::<f64>().ok())
        };
        let mut at = (f64::NAN, f64::NAN);
        let mut points = Vec::new();
        for line in lines {
            if !(line.starts_with("G0") || line.starts_with("G1")) {
                continue;
            }
            at = (
                word(line, 'X').unwrap_or(at.0),
                word(line, 'Y').unwrap_or(at.1),
            );
            points.push(at);
        }
        points
    }

    fn has_point(points: &[(f64, f64)], x: f64, y: f64) -> bool {
        points
            .iter()
            .any(|p| (p.0 - x).abs() < 0.002 && (p.1 - y).abs() < 0.002)
    }

    #[test]
    fn frame_remainder_traces_remaining_bounds() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let lines = file_lines(&stopped.saved);
        let (x0, y0, x1, y1) = beambench_grbl::resume::linear_move_bounds(
            &lines,
            restart_line + 1,
            stopped.saved.record.index.body_end_line,
        )
        .expect("a move is left");
        let mark = wire_mark(&stopped.wire);

        let progress = frame_job_continue_remainder(&stopped.ctx, restart_line).unwrap();
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);

        let sent: Vec<String> = stopped.wire.lock().unwrap().lines[mark.0..].to_vec();
        let points = moved_points(&sent);
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
            assert!(
                has_point(&points, x, y),
                "corner {x} {y} missing in {sent:?}"
            );
        }
        for point in &points {
            assert!(point.0 >= x0 - 0.002 && point.0 <= x1 + 0.002, "{sent:?}");
            assert!(point.1 >= y0 - 0.002 && point.1 <= y1 + 0.002, "{sent:?}");
        }
        for line in &sent {
            if line.starts_with("M3") || line.starts_with("M4") {
                let power = line
                    .split_whitespace()
                    .find(|w| w.starts_with('S'))
                    .and_then(|w| w[1..].parse::<f64>().ok())
                    .unwrap_or(0.0);
                assert_eq!(power, 0.0, "the laser was turned on: {line}");
            }
        }
    }

    #[test]
    fn frame_remainder_keeps_recovery_set() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;

        let progress = frame_job_continue_remainder(&stopped.ctx, restart_line).unwrap();
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);

        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn frame_remainder_ignores_edited_project() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);
        let progress = frame_job_continue_remainder(&stopped.ctx, restart_line).unwrap();
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);
        let before: Vec<String> = stopped.wire.lock().unwrap().lines[mark.0..].to_vec();

        *stopped.ctx.project.lock().unwrap() = Some(Project::new("Something else"));
        let mark = wire_mark(&stopped.wire);
        let progress = frame_job_continue_remainder(&stopped.ctx, restart_line).unwrap();
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);
        let after: Vec<String> = stopped.wire.lock().unwrap().lines[mark.0..].to_vec();

        assert!(!before.is_empty());
        assert_eq!(moved_points(&before), moved_points(&after));
    }

    #[test]
    fn frame_remainder_refuses_without_homing() {
        let stopped = stopped_job();
        {
            let mut lock = stopped.ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(session)) = lock.as_mut() else {
                panic!("a connected GRBL session");
            };
            session.take_homing_completed();
        }
        stopped
            .ctx
            .machine_coordinates_valid
            .store(false, std::sync::atomic::Ordering::Release);
        let restart_line = stopped.saved.record.index.restart_points[0].line;
        let mark = wire_mark(&stopped.wire);

        let error =
            frame_job_continue_remainder(&stopped.ctx, restart_line).expect_err("home first");

        assert_eq!(error.details.as_ref().unwrap()["needs_home"], true);
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
    }

    #[test]
    fn frame_remainder_refuses_a_line_that_is_not_a_restart_point() {
        let stopped = stopped_job();
        let points = &stopped.saved.record.index.restart_points;
        let not_a_point = (0..stopped.saved.record.line_count)
            .find(|line| points.iter().all(|p| p.line != *line))
            .unwrap();
        let mark = wire_mark(&stopped.wire);

        assert!(frame_job_continue_remainder(&stopped.ctx, not_a_point).is_err());

        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
    }

    #[test]
    fn frame_remainder_after_reconnect_refuses() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);

        let result = frame_job_continue_remainder_with(&stopped.ctx, restart_line, &|| {
            // The connection is replaced after the checks passed.
            stopped
                .ctx
                .session_epoch
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        });

        let error = result.expect_err("a reconnect refuses the frame");
        assert!(error.message.contains("connection changed"), "{error}");
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn continue_after_reconnect_refuses() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);

        let result = start_job_continue_with(&stopped.ctx, restart_line, &|| {
            // The connection is replaced after the checks passed.
            stopped
                .ctx
                .session_epoch
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        });

        let error = result.expect_err("a reconnect refuses the launch");
        assert!(error.message.contains("connection changed"), "{error}");
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn launch_refused_after_the_checks_keeps_the_set() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);

        // The app starts shutting down after the checks passed and the
        // continuation was prepared: the launch is refused.
        let result = start_job_continue_with(&stopped.ctx, restart_line, &|| {
            stopped
                .ctx
                .shutting_down
                .store(true, std::sync::atomic::Ordering::Release);
        });

        assert!(result.is_err());
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn launch_refuses_when_the_position_was_lost_after_the_checks() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);

        // An alarm after the checks passed untrusts the position.
        let result = start_job_continue_with(&stopped.ctx, restart_line, &|| {
            stopped
                .ctx
                .machine_coordinates_valid
                .store(false, std::sync::atomic::Ordering::Release);
        });

        let error = result.expect_err("the launch rechecks the position");
        assert_eq!(
            error.details.as_ref().unwrap()["needs_home"],
            true,
            "{error}"
        );
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn launch_refuses_when_the_controller_is_no_longer_idle() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);

        // The controller reports an alarm after the checks passed.
        let result = start_job_continue_with(&stopped.ctx, restart_line, &|| {
            let mut lock = stopped.ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(session)) = lock.as_mut() else {
                panic!("a connected GRBL session");
            };
            stopped
                .wire
                .lock()
                .unwrap()
                .rx
                .push_back("<Alarm|MPos:0.000,0.000,0.000|FS:0,0>".into());
            session.poll().unwrap();
        });

        assert!(
            result.is_err(),
            "the launch rechecks that the machine is idle"
        );
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
        assert!(stopped.ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn frame_refuses_when_the_position_was_lost_after_the_checks() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);

        let result = frame_job_continue_remainder_with(&stopped.ctx, restart_line, &|| {
            stopped
                .ctx
                .machine_coordinates_valid
                .store(false, std::sync::atomic::Ordering::Release);
        });

        let error = result.expect_err("the frame rechecks the position");
        assert_eq!(
            error.details.as_ref().unwrap()["needs_home"],
            true,
            "{error}"
        );
        assert_nothing_sent(&stopped.wire, mark);
        assert_set_untouched(&stopped);
        assert!(stopped.ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn overrides_are_restored() {
        let stopped = stopped_job();
        set_bookmark(&stopped, |b| {
            b.feed_override = 80;
            b.spindle_override = 100;
        });
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);

        let progress = start_job_continue(&stopped.ctx, restart_line).unwrap();

        let realtime: Vec<u8> = stopped.wire.lock().unwrap().bytes[mark.1..]
            .iter()
            .flatten()
            .copied()
            .filter(|byte| *byte >= 0x80)
            .collect();
        // Feed reset, two steps of ten down, spindle reset.
        assert_eq!(realtime, vec![0x90, 0x92, 0x92, 0x99]);
        assert_eq!(progress.state, JobState::Running);
        cancel_job_for_cleanup(&stopped.ctx);
    }

    #[test]
    fn overrides_are_restored_before_the_first_line_of_the_continued_job() {
        let stopped = stopped_job();
        set_bookmark(&stopped, |b| {
            b.feed_override = 80;
            b.spindle_override = 50;
        });
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mark = wire_mark(&stopped.wire);
        // The first line never goes out, so whatever did came before it.
        stopped.wire.lock().unwrap().fail_line_writes = 1;

        start_job_continue(&stopped.ctx, restart_line).unwrap_err();

        let realtime: Vec<u8> = stopped.wire.lock().unwrap().bytes[mark.1..]
            .iter()
            .flatten()
            .copied()
            .filter(|byte| *byte >= 0x80)
            .collect();
        // Feed reset and two tens down, power reset and five tens down.
        let restored = [0x90, 0x92, 0x92, 0x99, 0x9B, 0x9B, 0x9B, 0x9B, 0x9B];
        assert!(realtime.starts_with(&restored), "{realtime:02X?}");
    }

    #[test]
    fn a_continued_job_that_completes_counts_as_one_part() {
        let stopped = stopped_job();
        crate::ops::project::set_production_run(&stopped.ctx, true, 5).unwrap();
        let parts_done = || {
            let guard = stopped.ctx.project.lock().unwrap();
            guard.as_ref().unwrap().production.unwrap().parts_done
        };
        // The stopped run did not count.
        assert_eq!(parts_done(), 0);
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;

        let progress = start_job_continue(&stopped.ctx, restart_line).unwrap();
        assert_eq!(progress.part.unwrap().number, 1);
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);

        assert_eq!(parts_done(), 1);
    }

    #[test]
    fn a_continued_job_that_completes_steps_the_serials_it_engraved() {
        use crate::ops::project::tests::{serial_current, serial_text};
        let mut stopped = stopped_job();
        let add = |current| {
            let mut guard = stopped.ctx.project.lock().unwrap();
            serial_text(
                guard.as_mut().unwrap(),
                beambench_core::TextAlignment::Left,
                current,
                |_| {},
            )
        };
        let engraved = add(7);
        let added_later = add(40);
        // The stopped job's record names the serial it was engraving.
        set_record(&stopped, |record| {
            record.advancing_text_ids = vec![*engraved.as_uuid()];
        });
        stopped.saved = store::load().unwrap().unwrap();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;

        let progress = start_job_continue(&stopped.ctx, restart_line).unwrap();
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);

        let guard = stopped.ctx.project.lock().unwrap();
        let project = guard.as_ref().unwrap();
        assert_eq!(serial_current(project, engraved), 8);
        assert_eq!(serial_current(project, added_later), 40);
    }

    #[test]
    fn a_job_record_from_before_serials_still_loads() {
        let stopped = stopped_job();
        let mut value = serde_json::to_value(&stopped.saved.record).unwrap();
        value.as_object_mut().unwrap().remove("advancing_text_ids");

        let record: store::JobRecoveryRecord = serde_json::from_value(value).unwrap();

        assert!(record.advancing_text_ids.is_empty());
    }

    #[test]
    fn a_continued_job_of_a_closed_project_is_not_counted() {
        let stopped = stopped_job();
        let plan = check_job_continue(&stopped.ctx).unwrap();
        let restart_line = plan.restart_points[plan.suggested].line;
        let mut other = Project::new("Something else");
        other.production = Some(Default::default());
        *stopped.ctx.project.lock().unwrap() = Some(other);

        let progress = start_job_continue(&stopped.ctx, restart_line).unwrap();
        assert_eq!(progress.part, None);
        run_job_to_completion(&stopped.ctx, &stopped.wire, progress);

        let guard = stopped.ctx.project.lock().unwrap();
        assert_eq!(guard.as_ref().unwrap().production.unwrap().parts_done, 0);
    }
}
