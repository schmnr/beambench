//! Files that let a stopped job be continued after a relaunch or power cut.
//!
//! Everything lives in one folder, `job-recovery`, under the app data folder:
//! `job.gcode`, `record.json`, `bookmark.json` and `preview-<job_id>.json`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use beambench_grbl::GcodeIndex;
use beambench_preview::PreviewData;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::ContinueBlocker;
use crate::{ServiceError, ServiceResult};

pub const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct JobRecoveryRecord {
    pub format_version: u32,
    pub job_id: Uuid,
    pub started_at: DateTime<Utc>,
    pub project_id: Uuid,
    pub project_name: String,
    pub profile_id: String,
    pub controller_settings: BTreeMap<String, String>,
    pub homed_position: [f64; 3],
    pub work_offset: [f64; 3],
    pub gcode_sha256: String,
    pub line_count: usize,
    pub index: GcodeIndex,
    pub estimated_duration_secs: f64,
    /// The job's custom start G-code, sent again when the job continues.
    #[serde(default)]
    pub gcode_prefix: String,
    pub air_assist_on_gcode: String,
    pub air_assist_on_delay_ms: u32,
    pub segment_preview_sequence: Vec<Option<usize>>,
    /// The serial texts the job engraves, so finishing it with Continue
    /// steps them. Absent on records written before this existed.
    #[serde(default)]
    pub advancing_text_ids: Vec<Uuid>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub format_version: u32,
    pub job_id: Uuid,
    pub written_at: DateTime<Utc>,
    pub acked_line: usize,
    pub last_machine_xy: Option<[f64; 2]>,
    /// The line acknowledged when `last_machine_xy` was first seen.
    #[serde(default)]
    pub position_acked_line: Option<usize>,
    pub feed_override: u8,
    pub spindle_override: u8,
    pub stopped_by_job_content: bool,
}

pub struct LoadedRecovery {
    pub record: JobRecoveryRecord,
    pub bookmark: Bookmark,
    pub gcode_path: PathBuf,
}

const RECORD_FILE: &str = "record.json";
const BOOKMARK_FILE: &str = "bookmark.json";
pub(crate) const GCODE_FILE: &str = "job.gcode";

/// Held by every change to the folder for its whole check and write, so a
/// late writer of one job cannot slip between a discard and the next job's
/// `begin`, or between its own check and its write.
///
/// It also holds the job each folder records, so the job-id guard of a
/// bookmark written every second does not parse a `record.json` that can be
/// many megabytes. `begin` sets a folder's job, a discard forgets it, and a
/// folder that is not listed (after a relaunch) has its record read once.
static STORE_LOCK: Mutex<RecordedJobs> = Mutex::new(RecordedJobs(Vec::new()));

/// The job id each recovery folder records. One folder in the app; tests
/// each use their own.
struct RecordedJobs(Vec<(PathBuf, Uuid)>);

impl RecordedJobs {
    fn get(&self, dir: &Path) -> Option<Uuid> {
        self.0
            .iter()
            .find(|(folder, _)| folder == dir)
            .map(|(_, job_id)| *job_id)
    }

    fn set(&mut self, dir: &Path, job_id: Uuid) {
        self.forget(dir);
        self.0.push((dir.to_path_buf(), job_id));
    }

    fn forget(&mut self, dir: &Path) {
        self.0.retain(|(folder, _)| folder != dir);
    }
}

fn store_lock() -> MutexGuard<'static, RecordedJobs> {
    STORE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn folder_path() -> ServiceResult<PathBuf> {
    crate::persist::data_dir()
        .map(|dir| dir.join("job-recovery"))
        .ok_or_else(|| ServiceError::persistence("no data folder available"))
}

fn preview_path(dir: &Path, job_id: Uuid) -> PathBuf {
    dir.join(format!("preview-{job_id}.json"))
}

/// The recovery folder, created if it is missing.
pub fn recovery_dir() -> ServiceResult<PathBuf> {
    let dir = folder_path()?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Replace `path` with `bytes` in one step: a reader sees the old file or the
/// new one, never half of either. No temp file is left behind on failure.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("path has no parent folder"))?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn encode<T: Serialize>(value: &T) -> ServiceResult<Vec<u8>> {
    serde_json::to_vec(value)
        .map_err(|e| ServiceError::persistence(format!("could not encode recovery file: {e}")))
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> ServiceResult<()> {
    write_atomic(path, &encode(value)?)?;
    Ok(())
}

/// Save the record and an initial bookmark. `job.gcode` is already in place.
pub fn begin(record: &JobRecoveryRecord) -> ServiceResult<()> {
    let mut recorded = store_lock();
    let dir = recovery_dir()?;
    // Unknown until the record is written: a failed write may leave either.
    recorded.forget(&dir);
    write_json(&dir.join(RECORD_FILE), record)?;
    recorded.set(&dir, record.job_id);
    write_json(
        &dir.join(BOOKMARK_FILE),
        &Bookmark {
            format_version: FORMAT_VERSION,
            job_id: record.job_id,
            written_at: Utc::now(),
            acked_line: 0,
            last_machine_xy: None,
            position_acked_line: None,
            feed_override: 100,
            spindle_override: 100,
            stopped_by_job_content: false,
        },
    )
}

/// Save the Preview of a job. Does not create the folder, and refuses when the
/// recorded job is another one, so a writer that finishes after a discard or
/// after the next job began leaves nothing behind.
pub fn write_preview(job_id: Uuid, preview: &PreviewData) -> ServiceResult<()> {
    write_preview_in(&folder_path()?, job_id, preview)
}

/// `write_preview` for a background thread, given the folder `recovery_dir`
/// returned on the thread that started the job.
pub(crate) fn write_preview_in(
    dir: &Path,
    job_id: Uuid,
    preview: &PreviewData,
) -> ServiceResult<()> {
    // A large Preview is encoded before taking the lock.
    let bytes = encode(preview)?;
    let mut recorded = store_lock();
    ensure_recorded_job(&mut recorded, dir, job_id)?;
    write_atomic(&preview_path(dir, job_id), &bytes)?;
    Ok(())
}

/// Save a bookmark for the job that is currently recorded. Never creates the
/// folder, and refuses when `record.json` is missing, unreadable or belongs to
/// another job, so a late writer of an older job cannot touch a newer one.
pub fn write_bookmark(bookmark: &Bookmark) -> ServiceResult<()> {
    write_bookmark_in(&folder_path()?, bookmark)
}

/// `write_bookmark` for a background thread, given the folder `recovery_dir`
/// returned on the thread that started the job.
pub(crate) fn write_bookmark_in(dir: &Path, bookmark: &Bookmark) -> ServiceResult<()> {
    let encoded = encode(bookmark)?;
    let mut recorded = store_lock();
    ensure_recorded_job(&mut recorded, dir, bookmark.job_id)?;
    write_atomic(&dir.join(BOOKMARK_FILE), &encoded)?;
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// How often this thread read `record.json` to check a job id.
    static RECORD_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// With the store lock held: `dir` exists and its record belongs to `job_id`.
/// Reads `record.json` only when the folder's job is not known yet.
fn ensure_recorded_job(recorded: &mut RecordedJobs, dir: &Path, job_id: Uuid) -> ServiceResult<()> {
    #[derive(Deserialize)]
    struct Header {
        job_id: Uuid,
    }
    if !dir.is_dir() {
        return Err(ServiceError::not_found("job recovery folder is gone"));
    }
    let recorded_job = match recorded.get(dir) {
        Some(known) => known,
        None => {
            #[cfg(test)]
            RECORD_READS.with(|reads| reads.set(reads.get() + 1));
            let bytes = std::fs::read(dir.join(RECORD_FILE))
                .map_err(|_| ServiceError::not_found("job recovery record is missing"))?;
            let header: Header = serde_json::from_slice(&bytes)
                .map_err(|_| ServiceError::persistence("job recovery record is unreadable"))?;
            recorded.set(dir, header.job_id);
            header.job_id
        }
    };
    if recorded_job != job_id {
        return Err(ServiceError::conflict(
            "the file belongs to a different job than the recorded one",
        ));
    }
    Ok(())
}

/// As after a relaunch: no folder's job is known.
#[cfg(test)]
fn forget_recorded_jobs() {
    store_lock().0.clear();
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, ContinueBlocker> {
    let bytes = std::fs::read(path).map_err(|_| ContinueBlocker::FileDamaged)?;
    serde_json::from_slice(&bytes).map_err(|_| ContinueBlocker::FileDamaged)
}

/// Read the version field alone so a newer file is reported as such even when
/// its other fields no longer match this build.
fn check_version(path: &Path) -> Result<(), ContinueBlocker> {
    #[derive(Deserialize)]
    struct Header {
        format_version: u32,
    }
    let header: Header = read_json(path)?;
    if header.format_version == FORMAT_VERSION {
        Ok(())
    } else {
        Err(ContinueBlocker::UnsupportedVersion)
    }
}

pub fn load() -> Result<Option<LoadedRecovery>, ContinueBlocker> {
    // Read the record and bookmark of one job, never one of each.
    let _recorded = store_lock();
    let dir = folder_path().map_err(|_| ContinueBlocker::FileDamaged)?;
    let record_path = dir.join(RECORD_FILE);
    match record_path.try_exists() {
        Ok(false) => return Ok(None),
        Ok(true) => {}
        Err(_) => return Err(ContinueBlocker::FileDamaged),
    }
    check_version(&record_path)?;
    let record: JobRecoveryRecord = read_json(&record_path)?;
    let bookmark_path = dir.join(BOOKMARK_FILE);
    check_version(&bookmark_path)?;
    let bookmark: Bookmark = read_json(&bookmark_path)?;
    if bookmark.job_id != record.job_id {
        return Err(ContinueBlocker::FileDamaged);
    }
    let gcode_path = dir.join(GCODE_FILE);
    if !gcode_path.is_file() {
        return Err(ContinueBlocker::FileDamaged);
    }
    Ok(Some(LoadedRecovery {
        record,
        bookmark,
        gcode_path,
    }))
}

pub fn load_preview(job_id: Uuid) -> ServiceResult<PreviewData> {
    let path = preview_path(&folder_path()?, job_id);
    let bytes = std::fs::read(&path)?;
    serde_json::from_slice(&bytes)
        .map_err(|e| ServiceError::persistence(format!("unreadable preview file: {e}")))
}

/// Remove every recovery file. An absent folder is fine.
pub fn discard() -> ServiceResult<()> {
    let mut recorded = store_lock();
    let dir = folder_path()?;
    recorded.forget(&dir);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Remove the recovery files only while they still belong to `job_id`. A
/// job that ended calls this, so it never removes the set of a job that
/// started after it.
pub fn discard_job(job_id: Uuid) -> ServiceResult<()> {
    let mut recorded = store_lock();
    let dir = folder_path()?;
    match ensure_recorded_job(&mut recorded, &dir, job_id) {
        Ok(()) => {}
        // Gone, or already another job's: nothing of this job to remove.
        Err(_) => return Ok(()),
    }
    recorded.forget(&dir);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_support::PersistTestGuard;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_preview::PreviewStats;

    pub(crate) fn record(job_id: Uuid) -> JobRecoveryRecord {
        JobRecoveryRecord {
            format_version: FORMAT_VERSION,
            job_id,
            started_at: Utc::now(),
            project_id: Uuid::new_v4(),
            project_name: "Coaster".into(),
            profile_id: "grbl-diode".into(),
            controller_settings: BTreeMap::from([("$130".into(), "400.000".into())]),
            homed_position: [-1.0, -2.0, 0.0],
            work_offset: [-5.0, -6.0, 0.0],
            gcode_sha256: "abc".into(),
            line_count: 3,
            index: GcodeIndex {
                segment_first_line: vec![1],
                segment_air_assist: vec![false],
                body_end_line: 2,
                restart_points: vec![],
            },
            estimated_duration_secs: 12.5,
            gcode_prefix: String::new(),
            air_assist_on_gcode: "M8".into(),
            air_assist_on_delay_ms: 100,
            segment_preview_sequence: vec![Some(0), None],
            advancing_text_ids: Vec::new(),
        }
    }

    fn bookmark(job_id: Uuid, acked_line: usize) -> Bookmark {
        Bookmark {
            format_version: FORMAT_VERSION,
            job_id,
            written_at: Utc::now(),
            acked_line,
            last_machine_xy: Some([1.0, 2.0]),
            position_acked_line: None,
            feed_override: 100,
            spindle_override: 100,
            stopped_by_job_content: false,
        }
    }

    fn preview() -> PreviewData {
        PreviewData {
            plan_id: Uuid::new_v4(),
            revision_hash: "rev".into(),
            bounds: Bounds::new(Point2D { x: 0.0, y: 0.0 }, Point2D { x: 10.0, y: 10.0 }),
            artwork_bounds: None,
            layers: vec![],
            travel_moves: vec![],
            frame: None,
            stats: PreviewStats {
                total_distance_mm: 1.0,
                travel_distance_mm: 0.5,
                burn_distance_mm: 0.5,
                estimated_duration_secs: 2.0,
                segment_count: 1,
                raster_line_count: 0,
            },
            warnings: vec![],
            failed_entries: vec![],
        }
    }

    pub(crate) fn write_gcode() {
        std::fs::write(
            recovery_dir().unwrap().join("job.gcode"),
            "G0 X0\nG1 X1\nM2\n",
        )
        .unwrap();
    }

    #[test]
    fn begin_then_load_round_trips() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let loaded = load().unwrap().expect("recovery present");
        assert_eq!(loaded.record, rec);
        assert_eq!(loaded.bookmark.job_id, rec.job_id);
        assert_eq!(loaded.bookmark.acked_line, 0);
        assert_eq!(loaded.gcode_path, recovery_dir().unwrap().join("job.gcode"));
    }

    #[test]
    fn bookmark_updates_are_loaded() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let bm = bookmark(rec.job_id, 7);
        write_bookmark(&bm).unwrap();
        assert_eq!(load().unwrap().unwrap().bookmark, bm);
    }

    #[test]
    fn load_with_nothing_saved_is_none() {
        let _guard = PersistTestGuard::new();
        assert!(load().unwrap().is_none());
        recovery_dir().unwrap();
        assert!(load().unwrap().is_none());
    }

    #[test]
    fn preview_round_trips_by_job_id() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        let id = rec.job_id;
        write_gcode();
        begin(&rec).unwrap();
        let p = preview();
        write_preview(id, &p).unwrap();
        let back = load_preview(id).unwrap();
        assert_eq!(back.plan_id, p.plan_id);
        assert_eq!(back.revision_hash, "rev");
        assert!(load_preview(Uuid::new_v4()).is_err());
    }

    #[test]
    fn write_preview_after_discard_creates_nothing() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let dir = recovery_dir().unwrap();
        discard().unwrap();
        assert!(write_preview(rec.job_id, &preview()).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn stale_preview_does_not_land_in_a_newer_jobs_folder() {
        let _guard = PersistTestGuard::new();
        let old = record(Uuid::new_v4());
        write_gcode();
        begin(&old).unwrap();
        let dir = recovery_dir().unwrap();
        discard().unwrap();
        let newer = record(Uuid::new_v4());
        write_gcode();
        begin(&newer).unwrap();

        // The old job's preview thread finishes late.
        assert!(write_preview_in(&dir, old.job_id, &preview()).is_err());

        assert!(!preview_path(&dir, old.job_id).exists());
        write_preview_in(&dir, newer.job_id, &preview()).unwrap();
        assert!(load_preview(newer.job_id).is_ok());
    }

    #[test]
    fn discard_job_removes_only_its_own_set() {
        let _guard = PersistTestGuard::new();
        let first = record(Uuid::new_v4());
        write_gcode();
        begin(&first).unwrap();
        let second = record(Uuid::new_v4());
        discard().unwrap();
        write_gcode();
        begin(&second).unwrap();

        discard_job(first.job_id).unwrap();
        assert_eq!(load().unwrap().unwrap().record.job_id, second.job_id);

        discard_job(second.job_id).unwrap();
        assert!(load().unwrap().is_none());
        // Nothing left: still fine.
        discard_job(second.job_id).unwrap();
    }

    #[test]
    fn write_atomic_replaces_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.json");
        write_atomic(&path, b"a much longer first body").unwrap();
        write_atomic(&path, b"short").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"short");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["f.json".to_string()]);
    }

    #[test]
    fn write_atomic_failure_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        // A directory in the way makes the final rename fail.
        let path = dir.path().join("target");
        std::fs::create_dir(&path).unwrap();
        assert!(write_atomic(&path, b"x").is_err());
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["target".to_string()]);
    }

    #[test]
    fn load_ignores_truncated_bookmark() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let path = recovery_dir().unwrap().join("bookmark.json");
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        assert!(matches!(load(), Err(ContinueBlocker::FileDamaged)));
    }

    #[test]
    fn load_rejects_other_format_version() {
        let _guard = PersistTestGuard::new();
        let mut rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        rec.format_version = 2;
        let path = recovery_dir().unwrap().join("record.json");
        std::fs::write(&path, serde_json::to_vec(&rec).unwrap()).unwrap();
        assert!(matches!(load(), Err(ContinueBlocker::UnsupportedVersion)));
    }

    #[test]
    fn load_rejects_missing_gcode_missing_bookmark_and_foreign_bookmark() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        begin(&rec).unwrap();
        assert!(matches!(load(), Err(ContinueBlocker::FileDamaged)));
        write_gcode();
        write_json(
            &recovery_dir().unwrap().join("bookmark.json"),
            &bookmark(Uuid::new_v4(), 0),
        )
        .unwrap();
        assert!(matches!(load(), Err(ContinueBlocker::FileDamaged)));
        std::fs::remove_file(recovery_dir().unwrap().join("bookmark.json")).unwrap();
        assert!(matches!(load(), Err(ContinueBlocker::FileDamaged)));
    }

    #[test]
    fn write_bookmark_after_discard_creates_nothing() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let dir = recovery_dir().unwrap();
        discard().unwrap();
        assert!(write_bookmark(&bookmark(rec.job_id, 5)).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn stale_bookmark_does_not_replace_new_jobs_bookmark() {
        let _guard = PersistTestGuard::new();
        let a = record(Uuid::new_v4());
        write_gcode();
        begin(&a).unwrap();
        discard().unwrap();
        let b = record(Uuid::new_v4());
        write_gcode();
        begin(&b).unwrap();
        let before = load().unwrap().unwrap().bookmark;
        assert!(write_bookmark(&bookmark(a.job_id, 9)).is_err());
        let loaded = load().unwrap().unwrap();
        assert_eq!(loaded.record.job_id, b.job_id);
        assert_eq!(loaded.bookmark, before);
    }

    #[test]
    fn load_rejects_bookmark_with_other_format_version() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let mut bm = bookmark(rec.job_id, 0);
        bm.format_version = 2;
        let path = recovery_dir().unwrap().join("bookmark.json");
        std::fs::write(&path, serde_json::to_vec(&bm).unwrap()).unwrap();
        assert!(matches!(load(), Err(ContinueBlocker::UnsupportedVersion)));
    }

    #[test]
    fn discard_removes_everything() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        write_preview(rec.job_id, &preview()).unwrap();
        let dir = recovery_dir().unwrap();
        discard().unwrap();
        assert!(!dir.exists());
        assert!(load().unwrap().is_none());
    }

    #[test]
    fn store_lock_serializes_begin_discard_and_writes() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let _guard = PersistTestGuard::new();
        for _ in 0..200 {
            let stale = record(Uuid::new_v4());
            write_gcode();
            begin(&stale).unwrap();
            // A late writer of the previous job keeps writing on its own
            // thread while the next job replaces the set.
            let dir = recovery_dir().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let writer = {
                let stop = Arc::clone(&stop);
                let late = bookmark(stale.job_id, 9);
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Acquire) {
                        let _ = write_bookmark_in(&dir, &late);
                    }
                })
            };
            discard().unwrap();
            write_gcode();
            let fresh = record(Uuid::new_v4());
            begin(&fresh).unwrap();
            stop.store(true, Ordering::Release);
            writer.join().unwrap();
            let loaded = load()
                .expect("the new job's set stays loadable")
                .expect("the new job's set is present");
            assert_eq!(loaded.record.job_id, fresh.job_id);
            assert_eq!(loaded.bookmark.job_id, fresh.job_id);
        }
    }

    #[test]
    fn path_writers_keep_the_public_guards() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let dir = recovery_dir().unwrap();
        write_bookmark_in(&dir, &bookmark(rec.job_id, 4)).unwrap();
        assert_eq!(load().unwrap().unwrap().bookmark.acked_line, 4);
        assert!(write_bookmark_in(&dir, &bookmark(Uuid::new_v4(), 5)).is_err());
        write_preview_in(&dir, rec.job_id, &preview()).unwrap();
        assert!(load_preview(rec.job_id).is_ok());
        discard().unwrap();
        assert!(write_bookmark_in(&dir, &bookmark(rec.job_id, 6)).is_err());
        assert!(write_preview_in(&dir, rec.job_id, &preview()).is_err());
        assert!(!dir.exists());
    }

    fn record_reads() -> usize {
        RECORD_READS.with(std::cell::Cell::get)
    }

    #[test]
    fn a_bookmark_write_does_not_read_the_record_when_the_job_is_known() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let before = record_reads();

        for line in 0..5 {
            write_bookmark(&bookmark(rec.job_id, line)).unwrap();
        }
        // Another job's late writer is still refused, without a read.
        assert!(write_bookmark(&bookmark(Uuid::new_v4(), 9)).is_err());

        assert_eq!(record_reads(), before);
        assert_eq!(load().unwrap().unwrap().bookmark.acked_line, 4);
    }

    #[test]
    fn an_unknown_job_id_is_read_from_the_record_once() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        // As after a relaunch: the set is on disk, the id is not in memory.
        forget_recorded_jobs();
        let before = record_reads();

        for line in 0..3 {
            write_bookmark(&bookmark(rec.job_id, line)).unwrap();
        }

        assert_eq!(record_reads(), before + 1);
    }

    #[test]
    fn discard_forgets_the_recorded_job() {
        let _guard = PersistTestGuard::new();
        let rec = record(Uuid::new_v4());
        write_gcode();
        begin(&rec).unwrap();
        let dir = recovery_dir().unwrap();
        discard().unwrap();
        // The same folder made again by hand, with the old job's record:
        // the guard reads it rather than trusting the forgotten id.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("record.json"),
            serde_json::json!({ "job_id": Uuid::new_v4() }).to_string(),
        )
        .unwrap();
        assert!(write_bookmark(&bookmark(rec.job_id, 1)).is_err());

        let other = record(Uuid::new_v4());
        write_gcode();
        begin(&other).unwrap();
        discard_job(other.job_id).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("record.json"),
            serde_json::json!({ "job_id": Uuid::new_v4() }).to_string(),
        )
        .unwrap();
        assert!(write_bookmark(&bookmark(other.job_id, 1)).is_err());
    }

    #[test]
    fn discard_when_absent_is_ok() {
        let _guard = PersistTestGuard::new();
        discard().unwrap();
        discard().unwrap();
    }
}
