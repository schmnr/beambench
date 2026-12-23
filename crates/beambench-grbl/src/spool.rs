//! Validated, temporary GRBL output. Disk errors fail preparation before laser motion.
use crate::{GcodeConfig, GcodeIndex, GrblError, generate_gcode_indexed_to};
use beambench_common::DepthPassProgress;
use beambench_planner::{ExecutionPlan, PlanSegment};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// A job's G-code kept as a named file so a stopped job can be continued.
/// The file holds exactly the lines the spool streams, each followed by `\n`.
#[derive(Debug, Clone)]
pub struct RecoverableGcode {
    pub line_count: usize,
    pub bytes: u64,
    /// Lowercase hex SHA-256 over the file's bytes.
    pub sha256: String,
    pub index: GcodeIndex,
}

/// Hashes every byte on its way to the inner writer.
struct HashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

pub struct GcodeSpool {
    reader: BufReader<File>,
    line_count: usize,
    bytes: u64,
    depth_passes: Vec<(std::ops::Range<usize>, DepthPassProgress)>,
}

// Keep only the depth ranges from the emission index. The spool can have
// millions of rows, but only one range per nonempty slice or cleanup.
fn depth_ranges(
    plan: &ExecutionPlan,
    index: &GcodeIndex,
) -> Vec<(std::ops::Range<usize>, DepthPassProgress)> {
    let mut ranges: Vec<(std::ops::Range<usize>, DepthPassProgress)> = Vec::new();
    let mut stack: Option<&beambench_planner::DepthPassTag> = None;
    for (i, segment) in plan.segments.iter().enumerate() {
        let Some(tag) = segment.depth_pass() else {
            if !matches!(segment, PlanSegment::Travel { .. }) {
                stack = None;
            }
            continue;
        };
        let start = index.segment_first_line[i];
        let end = index
            .segment_first_line
            .get(i + 1)
            .copied()
            .unwrap_or(index.body_end_line);
        if start == end {
            continue;
        }
        // Acknowledged travel and air transitions still belong to the last
        // pass, but only between slices of the same image. Never count
        // intervening artwork, a move to a new stack or the return home.
        if let Some(previous) = stack
            && previous.stack == tag.stack
            && let Some((range, _)) = ranges.last_mut()
        {
            if previous == tag {
                range.end = end;
                continue;
            }
            range.end = start;
        }
        ranges.push((
            start..end,
            DepthPassProgress {
                pass: tag.pass,
                total: tag.total,
                round: tag.round,
            },
        ));
        stack = Some(tag);
    }
    ranges
}

fn spool_error(error: io::Error) -> GrblError {
    GrblError::GcodeError(format!("G-code spool I/O failed: {error}"))
}

/// Directory the spool file is created in.
///
/// The system temp directory is deliberately the last resort: `/tmp` is a
/// RAM-backed tmpfs on Debian, Ubuntu, Fedora, Arch and openSUSE, where
/// spooling would keep the whole job in memory (the exact cost the spool
/// exists to avoid) and can exhaust a small tmpfs mid-job. The user cache
/// directory is disk-backed on every supported platform.
fn spool_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BEAMBENCH_SPOOL_DIR") {
        return Some(PathBuf::from(dir));
    }
    dirs::cache_dir()
        .or_else(dirs::data_dir)
        .map(|dir| dir.join("beam-bench").join("spool"))
}

/// Create the backing file, preferring disk-backed storage.
///
/// The file is unlinked immediately by `tempfile`, so it needs no cleanup and
/// cannot outlive the process even on a crash.
fn create_spool_file() -> Result<File, GrblError> {
    if let Some(dir) = spool_dir()
        && std::fs::create_dir_all(&dir).is_ok()
        && let Ok(file) = tempfile::tempfile_in(&dir)
    {
        return Ok(file);
    }
    // No usable cache directory (sandboxed, read-only home, full disk):
    // a temp-dir spool is still better than holding the job in a Vec.
    tempfile::tempfile().map_err(spool_error)
}
fn hex_lower(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Generate `plan` into `writer`, enforcing the streaming limits when
/// `streaming`. Lines are separated by `\n`, or each followed by it when
/// `terminate_lines`. Returns line count, byte count and the index.
fn write_checked(
    plan: &ExecutionPlan,
    config: &GcodeConfig,
    streaming: bool,
    terminate_lines: bool,
    writer: &mut impl Write,
) -> Result<(usize, u64, GcodeIndex), GrblError> {
    let mut line_count = 0;
    let mut bytes = 0;
    let index = generate_gcode_indexed_to(plan, config, &mut |line| {
        if streaming && (line.len() >= 127 || line.contains(['\r', '\n'])) {
            return Err(GrblError::GcodeError(format!(
                "G-code line {} cannot fit the GRBL receive buffer. Each line must be at most 126 bytes and contain no embedded newline.",
                line_count + 1
            )));
        }
        if streaming && bytes + line.len() as u64 + 1 > 512 * 1024 * 1024 {
            return Err(GrblError::GcodeError(
                "Generated output exceeds the 512 MiB spool budget. Reduce the job size or DPI."
                    .into(),
            ));
        }
        if line_count > 0 && !terminate_lines {
            writer.write_all(b"\n").map_err(spool_error)?;
            bytes += 1;
        }
        writer.write_all(line.as_bytes()).map_err(spool_error)?;
        bytes += line.len() as u64;
        if terminate_lines {
            writer.write_all(b"\n").map_err(spool_error)?;
            bytes += 1;
        }
        line_count += 1;
        Ok(())
    })?;
    Ok((line_count, bytes, index))
}

impl GcodeSpool {
    /// Spool for streaming to a GRBL controller: every line must fit the
    /// receive buffer, and the total is capped.
    pub fn generate(plan: &ExecutionPlan, config: &GcodeConfig) -> Result<Self, GrblError> {
        Self::generate_checked(plan, config, true)
    }

    /// Spool for writing a G-code file. The file may be run by other senders
    /// or controllers, so GRBL's streaming limits do not apply. Read it back
    /// with `copy_to`; `next_line` still enforces the streaming line limit.
    pub fn generate_for_file(
        plan: &ExecutionPlan,
        config: &GcodeConfig,
    ) -> Result<Self, GrblError> {
        Self::generate_checked(plan, config, false)
    }

    /// File-only output already formatted by an acknowledged controller adapter.
    pub fn from_file_commands(commands: Vec<String>) -> Result<Self, GrblError> {
        let mut writer = BufWriter::new(create_spool_file()?);
        let line_count = commands.len();
        let mut bytes = 0;
        for (index, line) in commands.into_iter().enumerate() {
            if index != 0 {
                writer.write_all(b"\n").map_err(spool_error)?;
                bytes += 1;
            }
            writer.write_all(line.as_bytes()).map_err(spool_error)?;
            bytes += line.len() as u64;
        }
        let mut file = writer
            .into_inner()
            .map_err(|e| spool_error(e.into_error()))?;
        file.rewind().map_err(spool_error)?;
        Ok(Self {
            reader: BufReader::new(file),
            line_count,
            bytes,
            depth_passes: Vec::new(),
        })
    }

    fn generate_checked(
        plan: &ExecutionPlan,
        config: &GcodeConfig,
        streaming: bool,
    ) -> Result<Self, GrblError> {
        let mut writer = BufWriter::new(create_spool_file()?);
        let (line_count, bytes, index) =
            write_checked(plan, config, streaming, false, &mut writer)?;
        writer.flush().map_err(spool_error)?;
        let mut file = writer
            .into_inner()
            .map_err(|e| spool_error(e.into_error()))?;
        file.rewind().map_err(spool_error)?;
        Ok(Self {
            reader: BufReader::new(file),
            line_count,
            bytes,
            depth_passes: depth_ranges(plan, &index),
        })
    }

    /// Like `generate`, but keeps the output as the file `path` (whose folder
    /// must already exist) so the job can be continued after a stop. The file
    /// is written beside `path` and renamed into place.
    pub fn generate_recoverable(
        plan: &ExecutionPlan,
        config: &GcodeConfig,
        path: &Path,
    ) -> Result<(Self, RecoverableGcode), GrblError> {
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let temp = tempfile::NamedTempFile::new_in(parent).map_err(spool_error)?;
        let mut writer = BufWriter::new(HashingWriter {
            inner: temp,
            hasher: Sha256::new(),
        });
        let (line_count, bytes, index) = write_checked(plan, config, true, true, &mut writer)?;
        writer.flush().map_err(spool_error)?;
        let HashingWriter {
            inner: temp,
            hasher,
        } = writer
            .into_inner()
            .map_err(|e| spool_error(e.into_error()))?;
        // On disk before it is named, so a power cut cannot leave a job file
        // under the final name that is shorter than its record says.
        temp.as_file().sync_all().map_err(spool_error)?;
        temp.persist(path).map_err(|e| spool_error(e.error))?;
        let file = File::open(path).map_err(spool_error)?;
        let recoverable = RecoverableGcode {
            line_count,
            bytes,
            sha256: hex_lower(&hasher.finalize()),
            index,
        };
        let spool = Self {
            reader: BufReader::new(file),
            line_count,
            bytes,
            depth_passes: depth_ranges(plan, &recoverable.index),
        };
        Ok((spool, recoverable))
    }

    /// Build a spool of `preamble` followed by lines `first_line..` of the
    /// saved file at `path`, after checking the file against `expected_sha256`.
    pub fn open_continuation(
        path: &Path,
        expected_sha256: &str,
        preamble: &[String],
        first_line: usize,
    ) -> Result<Self, GrblError> {
        let damaged = || GrblError::GcodeError("The saved job file is damaged.".into());
        let mut file = File::open(path).map_err(spool_error)?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer).map_err(spool_error)?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        if !hex_lower(&hasher.finalize()).eq_ignore_ascii_case(expected_sha256) {
            return Err(damaged());
        }
        file.rewind().map_err(spool_error)?;
        let mut reader = BufReader::new(file);
        let mut writer = BufWriter::new(create_spool_file()?);
        let mut line_count = 0;
        let mut bytes = 0u64;
        for line in preamble {
            writer.write_all(line.as_bytes()).map_err(spool_error)?;
            writer.write_all(b"\n").map_err(spool_error)?;
            bytes += line.len() as u64 + 1;
            line_count += 1;
        }
        let mut line = String::new();
        let mut file_line = 0usize;
        loop {
            line.clear();
            // Bound reads even if the file was replaced by something else.
            let count = reader
                .by_ref()
                .take(128)
                .read_line(&mut line)
                .map_err(spool_error)?;
            if count == 0 {
                break;
            }
            if file_line >= first_line {
                if !line.ends_with('\n') {
                    return Err(damaged());
                }
                writer.write_all(line.as_bytes()).map_err(spool_error)?;
                bytes += line.len() as u64;
                line_count += 1;
            }
            file_line += 1;
        }
        writer.flush().map_err(spool_error)?;
        let mut file = writer
            .into_inner()
            .map_err(|e| spool_error(e.into_error()))?;
        file.rewind().map_err(spool_error)?;
        Ok(Self {
            reader: BufReader::new(file),
            line_count,
            bytes,
            // A saved line continuation has no original plan or slice tags.
            depth_passes: Vec::new(),
        })
    }

    /// Pass containing a zero-based line in this spool, including cleanup.
    pub fn depth_pass_at(&self, line: usize) -> Option<DepthPassProgress> {
        let i = self
            .depth_passes
            .partition_point(|(range, _)| range.end <= line);
        let (range, pass) = self.depth_passes.get(i)?;
        range.contains(&line).then_some(*pass)
    }

    pub fn len(&self) -> usize {
        self.line_count
    }
    pub fn is_empty(&self) -> bool {
        self.line_count == 0
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn next_line(&mut self) -> Result<Option<String>, GrblError> {
        let mut line = String::new();
        // Bound reads even if a spool is externally truncated or corrupted.
        let count = self
            .reader
            .by_ref()
            .take(128)
            .read_line(&mut line)
            .map_err(spool_error)?;
        if count == 0 {
            return Ok(None);
        }
        if line.ends_with('\n') {
            line.pop();
        }
        if line.len() >= 127 || line.contains(['\r', '\n']) {
            return Err(GrblError::GcodeError("Invalid line in G-code spool".into()));
        }
        Ok(Some(line))
    }
    /// Copy from the beginning, irrespective of the streaming cursor.
    ///
    /// The cursor is restored afterwards, so exporting a spool mid-stream does
    /// not truncate the job that is still being sent.
    pub fn copy_to(&mut self, writer: &mut impl Write) -> Result<u64, GrblError> {
        let resume_at = self.reader.stream_position().map_err(spool_error)?;
        self.reader.rewind().map_err(spool_error)?;
        let copied = io::copy(&mut self.reader, writer).map_err(spool_error);
        self.reader
            .seek(SeekFrom::Start(resume_at))
            .map_err(spool_error)?;
        copied
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate_gcode;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_planner::PlanSegment;
    use chrono::Utc;
    use uuid::Uuid;

    fn plan() -> ExecutionPlan {
        let mut segments = Vec::new();
        for i in 0..20 {
            segments.push(PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(i as f64, 5.0),
            });
            segments.push(PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![
                    Point2D::new(i as f64, 5.0),
                    Point2D::new(i as f64 + 3.0, 5.0),
                ],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 1000.0,
                layer_id: "l1".to_string(),
                cut_entry_id: "entry-1".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            });
        }
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 100.0,
            estimated_duration_secs: 10.0,
            segments,
            layer_order: vec!["l1".to_string()],
            failed_entries: vec![],
            warnings: vec![],
        }
    }

    fn drain(spool: &mut GcodeSpool) -> Vec<String> {
        let mut lines = Vec::new();
        while let Some(line) = spool.next_line().unwrap() {
            lines.push(line);
        }
        lines
    }

    #[test]
    fn vectorized_raster_runs_keep_one_progress_range_per_slice() {
        let mut plan = plan();
        for (index, segment) in plan.segments.iter_mut().enumerate() {
            if let Some(wait) = segment.wait_mut() {
                wait.vector_depth_pass = Some(beambench_planner::DepthPassTag {
                    stack: 0,
                    pass: if index < 20 { 1 } else { 2 },
                    total: 2,
                    cleanup: false,
                    round: None,
                });
            }
        }
        let spool = GcodeSpool::generate(&plan, &GcodeConfig::default()).unwrap();
        assert_eq!(spool.depth_passes.len(), 2);
        for (range, tag) in &spool.depth_passes {
            assert_eq!(spool.depth_pass_at(range.start).unwrap().pass, tag.pass);
            assert_eq!(spool.depth_pass_at(range.end - 1).unwrap().pass, tag.pass);
        }
    }

    #[test]
    fn recoverable_spool_matches_plain_spool() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.gcode");
        let config = GcodeConfig::default();
        let plan = plan();
        let (mut spool, saved) = GcodeSpool::generate_recoverable(&plan, &config, &path).unwrap();
        let expected = generate_gcode(&plan, &config).unwrap();
        assert_eq!(spool.len(), expected.len());
        assert_eq!(saved.line_count, expected.len());
        assert_eq!(drain(&mut spool), expected);
        let file_bytes = std::fs::read(&path).unwrap();
        assert_eq!(saved.bytes, file_bytes.len() as u64);
        assert_eq!(saved.sha256, hex_lower(&Sha256::digest(&file_bytes)));
        assert_eq!(
            String::from_utf8(file_bytes).unwrap(),
            expected
                .iter()
                .map(|l| format!("{l}\n"))
                .collect::<String>()
        );
        assert_eq!(saved.index.segment_first_line.len(), plan.segments.len());
    }

    #[test]
    fn recoverable_requires_existing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("job.gcode");
        let result = GcodeSpool::generate_recoverable(&plan(), &GcodeConfig::default(), &path);
        assert!(result.is_err());
        assert!(!dir.path().join("missing").exists());
    }

    #[test]
    fn continuation_is_preamble_then_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.gcode");
        let (_, saved) =
            GcodeSpool::generate_recoverable(&plan(), &GcodeConfig::default(), &path).unwrap();
        let all = generate_gcode(&plan(), &GcodeConfig::default()).unwrap();
        let preamble = vec!["G90".to_string(), "M5".to_string()];
        let mut spool = GcodeSpool::open_continuation(&path, &saved.sha256, &preamble, 5).unwrap();
        assert_eq!(spool.len(), 2 + all.len() - 5);
        let mut expected = preamble.clone();
        expected.extend_from_slice(&all[5..]);
        assert_eq!(drain(&mut spool), expected);
    }

    #[test]
    fn continuation_rejects_checksum_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.gcode");
        let (_, saved) =
            GcodeSpool::generate_recoverable(&plan(), &GcodeConfig::default(), &path).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[3] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        let error = GcodeSpool::open_continuation(&path, &saved.sha256, &[], 0)
            .err()
            .unwrap();
        assert!(error.to_string().contains("damaged"), "{error}");
    }
}
