//! Keeps a running job's bookmark up to date.
//!
//! The job tick only hands the newest bookmark over; a writer thread of its
//! own saves it. A slow disk then delays the bookmark, never the stream of
//! G-code, which would starve the controller's buffer and mark the material.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use beambench_common::machine::{JobProgress, MachineStatus};
use chrono::Utc;
use uuid::Uuid;

use super::store::{self, Bookmark, FORMAT_VERSION};
use crate::ServiceResult;

/// How often a running job hands its bookmark to the writer thread.
const BOOKMARK_INTERVAL: Duration = Duration::from_secs(1);

/// Turns the lines one run of a job acknowledged into lines of the saved job
/// file. A continuation sends a short preamble and then the file from
/// `first_original_line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineMap {
    pub preamble_len: usize,
    pub first_original_line: usize,
}

impl LineMap {
    pub fn to_original(&self, run_acked: usize) -> usize {
        if run_acked < self.preamble_len {
            self.first_original_line.saturating_sub(1)
        } else {
            self.first_original_line + (run_acked - self.preamble_len)
        }
    }
}

/// True when the job itself made the controller stop it: a soft limit, so
/// the job leaves the bed and continuing would only stop it again. A line
/// the controller refused does not count: a garbled serial line gives the
/// same error, and sending it again is likely to work. At worst the job
/// stops again at the same line.
pub fn stop_caused_by_job_content(progress: &JobProgress) -> bool {
    progress.error_message.as_deref() == Some("GRBL alarm 2")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopMode {
    /// Save the pending bookmark, then stop.
    Flush,
    /// Stop without saving the pending bookmark.
    DropPending,
}

#[derive(Default)]
struct Slot {
    pending: Option<Bookmark>,
    stop: Option<StopMode>,
    /// Tests keep a bookmark pending to observe what stopping does with it.
    #[cfg(test)]
    held: bool,
}

impl Slot {
    fn ready_to_write(&self) -> bool {
        #[cfg(test)]
        if self.held {
            return false;
        }
        self.pending.is_some()
    }
}

struct Shared {
    slot: Mutex<Slot>,
    wake: Condvar,
    /// Periodic bookmarks the writer thread saved, for tests.
    #[cfg(test)]
    writes: std::sync::atomic::AtomicUsize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Records one run of a job: hands a fresh bookmark to its own writer thread
/// about once a second, and saves the final one when the job stops.
pub struct JobRecoveryRecorder {
    job_id: Uuid,
    map: LineMap,
    dir: PathBuf,
    shared: Arc<Shared>,
    writer: Option<JoinHandle<()>>,
    last_handoff: Instant,
    last_handed: Option<Bookmark>,
    /// The newest reported position and the lines acknowledged when it was
    /// first seen. A report can be a second old; the lines acknowledged
    /// since then are not where the head is.
    position_seen: Option<([f64; 2], usize)>,
}

impl JobRecoveryRecorder {
    /// `dir` is the recovery folder, resolved on the thread that started the
    /// job. Starts the bookmark writer thread.
    pub fn new(job_id: Uuid, map: LineMap, dir: PathBuf) -> Self {
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot::default()),
            wake: Condvar::new(),
            #[cfg(test)]
            writes: std::sync::atomic::AtomicUsize::new(0),
        });
        let writer = {
            let shared = Arc::clone(&shared);
            let dir = dir.clone();
            std::thread::Builder::new()
                .name("job-recovery-bookmark".into())
                .spawn(move || run_writer(&shared, &dir))
        };
        let writer = writer
            .inspect_err(|error| {
                tracing::warn!(%error, "could not start the job recovery bookmark writer");
            })
            .ok();
        Self {
            job_id,
            map,
            dir,
            shared,
            writer,
            last_handoff: Instant::now(),
            last_handed: None,
            position_seen: None,
        }
    }

    pub fn job_id(&self) -> Uuid {
        self.job_id
    }

    /// Called after each job tick. At most once per `BOOKMARK_INTERVAL` it
    /// hands the newest bookmark to the writer thread, replacing one it has
    /// not saved yet. Never touches the disk.
    pub fn on_tick(
        &mut self,
        acked_run_lines: usize,
        status: Option<&MachineStatus>,
        now: Instant,
    ) {
        self.note_position(acked_run_lines, status);
        if self.writer.is_none()
            || now.saturating_duration_since(self.last_handoff) < BOOKMARK_INTERVAL
        {
            return;
        }
        self.last_handoff = now;
        let bookmark = self.bookmark(acked_run_lines, status, false);
        if self
            .last_handed
            .as_ref()
            .is_some_and(|last| same_place(last, &bookmark))
        {
            return;
        }
        self.shared.lock().pending = Some(bookmark.clone());
        self.shared.wake.notify_one();
        self.last_handed = Some(bookmark);
    }

    /// The job stopped early. Stops the writer thread, dropping a bookmark it
    /// has not saved, then saves the final bookmark on this thread.
    pub fn on_stop(
        mut self,
        acked_run_lines: usize,
        status: Option<&MachineStatus>,
        stopped_by_job_content: bool,
    ) -> ServiceResult<()> {
        self.stop_writer(StopMode::DropPending);
        self.note_position(acked_run_lines, status);
        let bookmark = self.bookmark(acked_run_lines, status, stopped_by_job_content);
        store::write_bookmark_in(&self.dir, &bookmark)
    }

    /// Saves the pending bookmark, then stops the writer thread.
    pub fn finish(mut self) {
        self.stop_writer(StopMode::Flush);
    }

    #[cfg(test)]
    fn hold_writer(&self) {
        self.shared.lock().held = true;
    }

    /// Remembers how many lines were acknowledged when a position was first
    /// seen. While the head rests the first sighting stands, which only
    /// makes the restart search reach further back.
    fn note_position(&mut self, acked_run_lines: usize, status: Option<&MachineStatus>) {
        match status_xy(status) {
            Some(xy) => {
                if self.position_seen.is_none_or(|(seen, _)| seen != xy) {
                    self.position_seen = Some((xy, acked_run_lines));
                }
            }
            None => self.position_seen = None,
        }
    }

    fn bookmark(
        &self,
        acked_run_lines: usize,
        status: Option<&MachineStatus>,
        stopped_by_job_content: bool,
    ) -> Bookmark {
        // GRBL never reports an override of 0; an unreported one is normal.
        let reported = |value: u8| if value == 0 { 100 } else { value };
        Bookmark {
            format_version: FORMAT_VERSION,
            job_id: self.job_id,
            written_at: Utc::now(),
            acked_line: self.map.to_original(acked_run_lines),
            last_machine_xy: status_xy(status),
            position_acked_line: status_xy(status).and_then(|xy| {
                self.position_seen
                    .filter(|(seen, _)| *seen == xy)
                    .map(|(_, acked)| self.map.to_original(acked))
            }),
            feed_override: status.map_or(100, |status| reported(status.feed_override)),
            spindle_override: status.map_or(100, |status| reported(status.spindle_override)),
            stopped_by_job_content,
        }
    }

    fn stop_writer(&mut self, mode: StopMode) {
        let Some(writer) = self.writer.take() else {
            return;
        };
        self.shared.lock().stop = Some(mode);
        self.shared.wake.notify_one();
        if writer.join().is_err() {
            tracing::warn!("the job recovery bookmark writer stopped after an internal error");
        }
    }
}

impl Drop for JobRecoveryRecorder {
    fn drop(&mut self) {
        self.stop_writer(StopMode::Flush);
    }
}

fn status_xy(status: Option<&MachineStatus>) -> Option<[f64; 2]> {
    status
        .map(|status| [status.machine_position.x, status.machine_position.y])
        .filter(|xy| xy.iter().all(|value| value.is_finite()))
}

/// Bookmarks that would restart a job from the same place.
fn same_place(a: &Bookmark, b: &Bookmark) -> bool {
    a.acked_line == b.acked_line
        && a.last_machine_xy == b.last_machine_xy
        && a.feed_override == b.feed_override
        && a.spindle_override == b.spindle_override
}

fn run_writer(shared: &Shared, dir: &std::path::Path) {
    loop {
        let mut slot = shared.lock();
        while slot.stop.is_none() && !slot.ready_to_write() {
            slot = shared
                .wake
                .wait(slot)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let last = match slot.stop {
            Some(StopMode::DropPending) => return,
            Some(StopMode::Flush) => true,
            None => false,
        };
        let pending = slot.pending.take();
        drop(slot);
        if let Some(bookmark) = pending {
            #[cfg(test)]
            shared
                .writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Err(error) = store::write_bookmark_in(dir, &bookmark) {
                tracing::warn!(%error, "could not save the job recovery bookmark");
            }
        }
        if last {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::machine::{JobProgress, MachinePosition, MachineStatus};
    use std::time::{Duration, Instant};
    use uuid::Uuid;

    /// A folder holding only the record header the bookmark writer checks.
    fn recorded_folder(job_id: Uuid) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("record.json"),
            serde_json::json!({ "job_id": job_id }).to_string(),
        )
        .unwrap();
        dir
    }

    fn saved_bookmark(dir: &tempfile::TempDir) -> super::super::store::Bookmark {
        serde_json::from_slice(&std::fs::read(dir.path().join("bookmark.json")).unwrap()).unwrap()
    }

    fn status(x: f64, y: f64, feed_override: u8) -> MachineStatus {
        MachineStatus {
            machine_position: MachinePosition { x, y, z: 0.0 },
            feed_override,
            spindle_override: 90,
            ..MachineStatus::default()
        }
    }

    #[test]
    fn line_map_maps_continuation_lines() {
        let original = LineMap {
            preamble_len: 0,
            first_original_line: 0,
        };
        assert_eq!(original.to_original(0), 0);
        assert_eq!(original.to_original(57), 57);

        // A continuation from restart line 100 with a three-line preamble.
        let continuation = LineMap {
            preamble_len: 3,
            first_original_line: 101,
        };
        assert_eq!(continuation.to_original(0), 100);
        assert_eq!(continuation.to_original(2), 100);
        assert_eq!(continuation.to_original(3), 101);
        assert_eq!(continuation.to_original(10), 108);
    }

    #[test]
    fn writer_thread_flushes_latest_bookmark_on_finish() {
        let job_id = Uuid::new_v4();
        let dir = recorded_folder(job_id);
        let mut recorder = JobRecoveryRecorder::new(
            job_id,
            LineMap {
                preamble_len: 0,
                first_original_line: 0,
            },
            dir.path().to_path_buf(),
        );
        recorder.hold_writer();
        let start = Instant::now() + Duration::from_secs(2);
        recorder.on_tick(5, Some(&status(1.0, 2.0, 100)), start);
        recorder.on_tick(
            7,
            Some(&status(3.0, 4.0, 120)),
            start + Duration::from_millis(1200),
        );
        // Within a second of the last hand-off: not handed to the writer.
        recorder.on_tick(
            9,
            Some(&status(5.0, 6.0, 120)),
            start + Duration::from_millis(1500),
        );
        assert!(
            !dir.path().join("bookmark.json").exists(),
            "on_tick never writes on the calling thread"
        );

        recorder.finish();

        let saved = saved_bookmark(&dir);
        assert_eq!(saved.job_id, job_id);
        assert_eq!(saved.acked_line, 7);
        assert_eq!(saved.last_machine_xy, Some([3.0, 4.0]));
        assert_eq!(saved.feed_override, 120);
        assert_eq!(saved.spindle_override, 90);
        assert!(!saved.stopped_by_job_content);
    }

    #[test]
    fn dropping_a_recorder_flushes_like_finish() {
        let job_id = Uuid::new_v4();
        let dir = recorded_folder(job_id);
        let mut recorder = JobRecoveryRecorder::new(
            job_id,
            LineMap {
                preamble_len: 0,
                first_original_line: 0,
            },
            dir.path().to_path_buf(),
        );
        recorder.hold_writer();
        recorder.on_tick(11, None, Instant::now() + Duration::from_secs(2));
        drop(recorder);
        let saved = saved_bookmark(&dir);
        assert_eq!(saved.acked_line, 11);
        assert_eq!(saved.last_machine_xy, None);
        // Never reported: restored as normal speed and power.
        assert_eq!(saved.feed_override, 100);
        assert_eq!(saved.spindle_override, 100);
    }

    #[test]
    fn a_bookmark_says_which_line_its_position_was_first_seen_at() {
        let job_id = Uuid::new_v4();
        let dir = recorded_folder(job_id);
        let mut recorder = JobRecoveryRecorder::new(
            job_id,
            LineMap {
                preamble_len: 0,
                first_original_line: 0,
            },
            dir.path().to_path_buf(),
        );
        recorder.hold_writer();
        let start = Instant::now();
        // The position is reported at line 40; 600 more lines are
        // acknowledged before the next report or bookmark.
        recorder.on_tick(40, Some(&status(3.0, 4.0, 100)), start);
        recorder.on_tick(640, Some(&status(3.0, 4.0, 100)), start);
        recorder.on_tick(
            640,
            Some(&status(3.0, 4.0, 100)),
            start + Duration::from_secs(2),
        );
        drop(recorder);
        let saved = saved_bookmark(&dir);
        assert_eq!(saved.acked_line, 640);
        assert_eq!(saved.last_machine_xy, Some([3.0, 4.0]));
        assert_eq!(saved.position_acked_line, Some(40));
    }

    #[test]
    fn on_stop_drops_pending_periodic_bookmark() {
        let job_id = Uuid::new_v4();
        let dir = recorded_folder(job_id);
        let mut recorder = JobRecoveryRecorder::new(
            job_id,
            LineMap {
                preamble_len: 3,
                first_original_line: 101,
            },
            dir.path().to_path_buf(),
        );
        recorder.hold_writer();
        recorder.on_tick(
            30,
            Some(&status(1.0, 1.0, 100)),
            Instant::now() + Duration::from_secs(2),
        );
        let shared = Arc::clone(&recorder.shared);

        recorder
            .on_stop(25, Some(&status(7.5, 8.5, 100)), true)
            .unwrap();

        assert_eq!(
            shared.writes.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the pending periodic bookmark is dropped, not saved"
        );
        let saved = saved_bookmark(&dir);
        assert_eq!(
            saved.acked_line, 123,
            "the final bookmark, in original lines"
        );
        assert_eq!(saved.last_machine_xy, Some([7.5, 8.5]));
        assert!(saved.stopped_by_job_content);
    }

    #[test]
    fn on_stop_reports_a_refused_write() {
        let job_id = Uuid::new_v4();
        // The record belongs to another job.
        let dir = recorded_folder(Uuid::new_v4());
        let recorder = JobRecoveryRecorder::new(
            job_id,
            LineMap {
                preamble_len: 0,
                first_original_line: 0,
            },
            dir.path().to_path_buf(),
        );
        assert!(recorder.on_stop(4, None, false).is_err());
        assert!(!dir.path().join("bookmark.json").exists());
    }

    #[test]
    fn job_content_errors_are_detected() {
        let stopped = |message: &str| JobProgress {
            error_message: Some(message.to_string()),
            ..JobProgress::default()
        };
        // A refused line may be one the serial link garbled: sending it
        // again can work, so it does not block Continue.
        assert!(!stop_caused_by_job_content(&stopped(
            "GRBL error 20: Unsupported command at G-code line 4: M7"
        )));
        assert!(!stop_caused_by_job_content(&stopped(
            "GRBL error: Bad number format at G-code line 9: G1 X"
        )));
        assert!(!stop_caused_by_job_content(&stopped(
            "GRBL error 9: G-code locked out during alarm or jog state at G-code line 1: G90"
        )));
        // A soft limit: the job leaves the bed, and would again.
        assert!(stop_caused_by_job_content(&stopped("GRBL alarm 2")));
        assert!(!stop_caused_by_job_content(&stopped(
            "The laser's motion sensor stopped the job because it felt the machine move or shake, and the laser restarted itself."
        )));
        assert!(!stop_caused_by_job_content(&stopped("GRBL alarm 3")));
        assert!(!stop_caused_by_job_content(&stopped("GRBL alarm 21")));
        assert!(!stop_caused_by_job_content(&JobProgress::default()));
    }
}
