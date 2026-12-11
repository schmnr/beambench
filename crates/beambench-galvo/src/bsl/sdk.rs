//! Read live controller status through the installed LCS2 Windows SDK.
//! Function signatures and BoardRunStatus fields follow the vendor library's
//! published headers, lcsApi.h and public.h.
use serde::Serialize;

/// Durations for consecutive LCS2 n_long_delay instructions. On the G3 a
/// single 650,000 us instruction finished immediately, while 65 instructions
/// of 10,000 us produced the expected dwell. Preserve any fractional chunk.
pub fn list_delay_chunks(total_us: u32) -> impl ExactSizeIterator<Item = u32> {
    const CHUNK_US: u32 = 10_000;
    (0..total_us.div_ceil(CHUNK_US)).map(move |i| (total_us - i * CHUNK_US).min(CHUNK_US))
}

#[derive(Debug, Serialize)]
pub struct BoardStatus {
    pub connected: bool,
    pub cache_ready: bool,
    pub free_4k_blocks: u8,
    pub list_state: Option<ListState>,
}

/// Electrical port levels reported by the SDK, sampled in order. Bit zero is
/// SDK port zero. A level alone cannot identify the selected optical source.
#[derive(Debug, Serialize)]
pub struct PortLevels {
    pub input_mask: u32,
    pub output_mask: u32,
    pub board_after_read: BoardStatus,
}

/// One read of the SDK's two extension-axis pulse counters and AxisStatus flags.
#[derive(Debug, Serialize)]
pub struct AxisReadback {
    pub status_word: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configured_z_axis: Option<u8>,
    pub axes: [AxisCounter; 2],
    pub board_after_read: BoardStatus,
}

#[derive(Debug, Serialize)]
pub struct AxisCounter {
    pub position_word: u32,
    pub pulses_from_sdk_default: i64,
    pub stopped: bool,
    pub zero_signal: bool,
    pub negative_limit_signal: bool,
    pub positive_limit_signal: bool,
}

impl AxisCounter {
    pub(super) fn from_words(position_word: u32, flags: u32) -> Self {
        Self {
            position_word,
            pulses_from_sdk_default: i64::from(position_word) - 0x4000_0000,
            stopped: flags & 1 != 0,
            zero_signal: flags & 2 != 0,
            negative_limit_signal: flags & 4 != 0,
            positive_limit_signal: flags & 8 != 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListState {
    Idle,
    Open,
    Looping,
    Running,
    Paused,
}

/// A wait-only job owns list 1. An open, paused, looping or second list
/// cannot establish successful completion, even if the buffer is ready.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(super) fn slot_one_busy(word: u32) -> Result<bool, String> {
    // Only the activity bits defined in LCS2 ListStatus are significant.
    match word & 0x031f {
        0 => Ok(false),
        0x0100 => Ok(true),
        _ => Err(format!(
            "Unexpected G3 list activity (0x{word:08x}) during execution. Completion is unconfirmed."
        )),
    }
}

impl ListState {
    /// LCS2 ListStatus (public.h). A paused list may still have its busy bit set.
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    pub(super) fn from_word(word: u32) -> Self {
        if word & (1 << 4) != 0 {
            Self::Paused
        } else if word & (1 << 3) != 0 {
            Self::Looping
        } else if word & (3 << 8) != 0 {
            Self::Running
        } else if word & 7 != 0 {
            Self::Open
        } else {
            Self::Idle
        }
    }
}

#[derive(Debug, Serialize)]
pub struct WaitJobResult {
    pub slot: u32,
    pub wait_ms: u32,
    pub first_busy_ms: u128,
    pub finished_ms: u128,
    /// The controller library's list position. Where the list is sent
    /// directly over USB, the number of wait records it held.
    pub executed_through: u32,
}

#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum WaitOutcome {
    Finished {
        job: WaitJobResult,
    },
    Stopped {
        first_busy_ms: Option<u128>,
        elapsed_ms: u128,
        /// From issuing the native Stop command to confirming controller idle.
        stop_to_idle_ms: u128,
    },
}

#[derive(Debug, Serialize)]
pub struct MirrorRunResult {
    pub slot: u32,
    pub elapsed_ms: u128,
    /// Expected travel between commanded destinations, excluding the unknown approach.
    pub minimum_travel_ms: u128,
    pub executed_through: u32,
}

/// Rebuild and execute a calibrated, jump-only list in one board session.
pub fn run_mirror_list_once(
    list: &super::mirror::MirrorList,
    correction: &super::calibration::GridCorrection,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<MirrorRunResult, String> {
    if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("G3 mirror run cancelled before opening the controller.".into());
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if available() {
        return windows::with_board(|lib| {
            // The SDK is initialized and board zero has been identified.
            unsafe { super::mirror::lcs2::run_calibrated_once(lib, list, correction, cancelled) }
        });
    }
    let _ = (list, correction);
    Err("This needs the controller library on 64-bit Windows.".into())
}

#[derive(Debug, Serialize)]
pub struct GridLoadResult {
    pub grid_sha256: String,
    pub sdk_file_type: i32,
    pub before: BoardStatus,
    pub after: BoardStatus,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn load_grid_between_idle_reads(
    mut read: impl FnMut() -> Result<BoardStatus, String>,
    load: impl FnOnce() -> Result<(), String>,
) -> Result<(BoardStatus, BoardStatus), String> {
    let mut idle = || {
        let board = read()?;
        if !board.connected || !board.cache_ready || board.list_state != Some(ListState::Idle) {
            return Err("The G3 must be connected with a ready buffer and idle lists.".to_owned());
        }
        Ok(board)
    };
    let before = idle()?;
    load()?;
    let after = idle()
        .map_err(|e| format!("The SDK accepted the grid, but the final idle check failed. {e}"))?;
    Ok((before, after))
}

/// Attempt to load the verified file into the current session. This calls no list, source,
/// scanner setup, table selection or nonvolatile save instruction.
pub fn load_grid_only(grid: &super::calibration::GridCorrection) -> Result<GridLoadResult, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if available() {
        return windows::with_board(|lib| {
            let (before, after) = windows::load_grid_only(lib, grid)?;
            Ok(GridLoadResult {
                grid_sha256: grid.sha256().to_owned(),
                sdk_file_type: super::calibration::GridCorrection::SDK_FILE_TYPE,
                before,
                after,
            })
        });
    }
    let _ = grid;
    Err("This needs the controller library on 64-bit Windows.".into())
}

/// File name of the controller library inside its folder.
pub const LIBRARY_FILE: &str = "lcs2dllx64.dll";

static LIBRARY_DIR: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// Use this folder for the controller library, as saved on the active machine
/// profile. `None` returns to the `BEAMBENCH_BSL_SDK_DIR` environment variable.
/// The library is loaded once: a different folder applies after a restart.
pub fn set_library_dir(dir: Option<std::path::PathBuf>) {
    *LIBRARY_DIR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = dir;
}

/// The folder the controller library is loaded from, when one is known.
pub fn library_dir() -> Option<std::path::PathBuf> {
    let chosen = LIBRARY_DIR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    pick_library_dir(chosen, std::env::var_os("BEAMBENCH_BSL_SDK_DIR"))
}

fn pick_library_dir(
    chosen: Option<std::path::PathBuf>,
    environment: Option<std::ffi::OsString>,
) -> Option<std::path::PathBuf> {
    chosen.or_else(|| environment.map(std::path::PathBuf::from))
}

pub fn available() -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
        && library_dir().is_some_and(|dir| dir.is_absolute() && dir.join(LIBRARY_FILE).is_file())
}

/// Which way the desktop's G3 connection was opened: `Some(true)` through the
/// controller library, `Some(false)` directly over USB, `None` when closed.
static CONNECTED_THROUGH_LIBRARY: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

/// Whether calls on the desktop's G3 connection go through the controller
/// library. They follow the way the connection was opened, even if the
/// library folder changes while it is open. Without a connection this is
/// whether the library is set up.
pub fn uses_library() -> bool {
    connected_through_library().unwrap_or_else(available)
}

fn connected_through_library() -> Option<bool> {
    *CONNECTED_THROUGH_LIBRARY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn set_connected_through_library(library: Option<bool>) {
    *CONNECTED_THROUGH_LIBRARY
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = library;
}

/// True where a status read can reach a G3: through the controller library on
/// Windows, or directly over USB elsewhere.
pub fn status_available() -> bool {
    available() || super::native::supported()
}

#[cfg(test)]
mod connection_path_tests {
    use super::*;

    #[test]
    fn calls_on_a_connection_follow_the_way_it_was_opened() {
        set_connected_through_library(Some(true));
        assert!(uses_library());
        set_connected_through_library(Some(false));
        assert!(!uses_library());
        set_connected_through_library(None);
        assert_eq!(uses_library(), available());
    }
}

pub fn read_status() -> Result<BoardStatus, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if available() {
        return windows::with_board(windows::read);
    }
    super::native::read_status()
}

/// Explicit diagnostic, separate from the normal board poll.
pub fn read_port_levels() -> Result<PortLevels, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if available() {
        return windows::with_board(|lib| windows::read_ports(lib, false));
    }
    super::native::read_port_levels()
}

/// Two equal input snapshots and an identified controller, read in one idle SDK session.
pub struct CoverReading {
    pub input_mask: u32,
    pub controller_sha256: String,
    pub board: BoardStatus,
}

pub fn read_cover_at(port_path: Option<&str>) -> Result<CoverReading, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        return windows::try_with_board_at(port_path, windows::read_cover)?
            .ok_or_else(|| "Another BSL operation is in progress.".into());
    }
    let port = port_path.ok_or("Connect to the G3 before reading its door input.")?;
    super::native::read_session_cover(port)
}

/// Owns the SDK session for the lifetime of a desktop connection.
pub struct BoardConnection {
    open: bool,
    /// Opened through the controller library, not directly over USB.
    library: bool,
}

impl BoardConnection {
    pub fn open(port: &str) -> Result<(Self, BoardStatus), String> {
        let library = available();
        #[cfg(all(windows, target_arch = "x86_64"))]
        if library {
            let board = windows::begin_session(port)?;
            set_connected_through_library(Some(true));
            return Ok((
                Self {
                    open: true,
                    library,
                },
                board,
            ));
        }
        let board = super::native::begin_session(port)?;
        set_connected_through_library(Some(false));
        Ok((
            Self {
                open: true,
                library,
            },
            board,
        ))
    }
    pub fn close(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.open) {
            set_connected_through_library(None);
            #[cfg(all(windows, target_arch = "x86_64"))]
            if self.library {
                return windows::end_session();
            }
            let _ = self.library;
            super::native::end_session();
        }
        Ok(())
    }
}

impl Drop for BoardConnection {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// Bound to the active desktop connection. Both status reads must report idle.
pub fn read_idle_ports_at(port_path: &str) -> Result<PortLevels, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        return windows::try_with_board_at(Some(port_path), |lib| windows::read_ports(lib, true))?
            .ok_or_else(|| "Another BSL operation is in progress.".into());
    }
    super::native::read_session_ports(port_path)
}

/// Read both indexed counters between idle board samples. The configured Z
/// index labels a counter for display and never selects or commands a motor.
pub fn read_axis_counters(
    port_path: Option<&str>,
    configured_z_axis: Option<u8>,
) -> Result<AxisReadback, String> {
    if configured_z_axis.is_some_and(|index| index > 1) {
        return Err("The G3 Z axis index must be 0 or 1.".into());
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        let read = || {
            windows::try_with_board_at(port_path, |lib| windows::read_axes(lib, configured_z_axis))
        };
        // An SDK session opened by the desktop poller can report NOT_INITIALIZED
        // on a worker thread. The manager releases the failed handle. Reopen once
        // for this read-only snapshot. Never replay a list or a movement here.
        let reading = match read() {
            Err(error) if error == "LCS2 n_get_status returned 0x00230000." => read(),
            result => result,
        };
        return reading?.ok_or_else(|| "Another BSL operation is in progress.".into());
    }
    super::native::read_axes(port_path, configured_z_axis)
}

/// Execute one calibrated, relative lift step. No mirror or marking commands are queued.
pub fn step_lift_at(
    port: &str,
    index: u8,
    pulses: i32,
    cancelled: &dyn Fn() -> bool,
) -> Result<AxisReadback, String> {
    if index > 1 || !(1..=6400).contains(&pulses.unsigned_abs()) {
        return Err("Invalid G3 lift axis or step size.".into());
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        return windows::try_with_board_at(Some(port), |lib| {
            windows::with_acquired_card(lib, || lift::step(lib, index, pulses, cancelled))
        })?
        .ok_or_else(|| "Another BSL operation is in progress.".into());
    }
    super::native::step_lift_session(port, index, pulses, cancelled)
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod lift;

/// Poll only the board on the selected USB port. A concurrent operation owns
/// the SDK when this returns None; its last idle reading is no longer current.
pub fn poll_status_at(port_path: &str) -> Result<Option<BoardStatus>, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        let read = || windows::try_with_board_at(Some(port_path), windows::read);
        return match read() {
            Err(error) if error == "LCS2 n_get_status returned 0x00230000." => read(),
            result => result,
        };
    }
    super::native::poll_session(port_path)
}

/// Release the SDK's USB handle before the accessory opens its own one, while
/// retaining the board manager reservation so polling cannot reopen the SDK.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn with_idle_board_released_at<T>(
    port_path: &str,
    accessory: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    windows::try_with_manager(|guard| {
        let board = windows::with_board_locked(guard, Some(port_path), windows::read)?;
        if !(board.connected && board.cache_ready && board.list_state == Some(ListState::Idle)) {
            return Err("The G3 must be idle before changing the camera work light.".into());
        }
        guard.release()?;
        accessory()
    })?
    .ok_or_else(|| "Another BSL operation owns the controller.".into())
}

/// Request a software stop on the selected controller and confirm idle.
pub fn stop_at(port_path: &str) -> Result<BoardStatus, String> {
    stop_selected(port_path, false)
}

/// Reassert the output inhibit as well as stopping the currently selected
/// controller. Report a missing inhibit acknowledgement even if it reads idle.
pub fn stop_marking_at(port_path: &str) -> Result<BoardStatus, String> {
    stop_selected(port_path, true)
}

fn stop_selected(port_path: &str, inhibit: bool) -> Result<BoardStatus, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        return windows::try_with_board_at(Some(port_path), |lib| {
            let mut pending = PENDING_FIBER_OFF.lock().unwrap_or_else(|e| e.into_inner());
            let board = windows::stop(lib, inhibit || !pending.is_empty())?;
            if !pending.is_empty() {
                windows::with_acquired_card(lib, || unsafe {
                    let id = windows::bind_controller_fingerprint(lib)?()?;
                    if pending.contains(&id) {
                        super::staging::windows::oscillator::recover(lib)
                            .map_err(|e| format!("Fiber oscillator shutdown unconfirmed: {e}"))?;
                        pending.remove(&id);
                    }
                    Ok(())
                })?;
            }
            Ok(board)
        })?
        .ok_or_else(|| "Another BSL operation owns the controller. Stop unconfirmed.".into());
    }
    // Over USB one frame stops the list and switches laser output off.
    let _ = inhibit;
    super::native::stop_session(port_path)
}

/// Stage and seal a jump-only list with marking disabled in an idle session.
pub fn stage_mirror_list(list: &super::mirror::MirrorList) -> Result<u32, String> {
    stage_mirror_list_with_correction(list, None)
}

/// When requested, apply this scanner profile before writing the jumps in the same session.
pub fn stage_mirror_list_with_correction(
    list: &super::mirror::MirrorList,
    correction: Option<&super::calibration::GridCorrection>,
) -> Result<u32, String> {
    stage_mirror_list_at(None, list, correction)
}

pub fn stage_mirror_list_at(
    port: Option<&str>,
    list: &super::mirror::MirrorList,
    correction: Option<&super::calibration::GridCorrection>,
) -> Result<u32, String> {
    stage_mirror_list_interruptible_at(port, list, correction, &|| false)
}

pub fn stage_mirror_list_interruptible_at(
    port: Option<&str>,
    list: &super::mirror::MirrorList,
    correction: Option<&super::calibration::GridCorrection>,
    cancelled: &dyn Fn() -> bool,
) -> Result<u32, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        return windows::try_with_board_at(port, |lib| {
            // Hold SDK card access through calibration, list writes and the final idle read.
            windows::with_acquired_card(lib, || unsafe {
                super::mirror::lcs2::stage_interruptible_on_idle_card(
                    lib, list, correction, cancelled,
                )
            })
        })?
        .ok_or_else(|| "Another BSL operation is in progress.".into());
    }
    let _ = (port, list, correction, cancelled);
    Err("This needs the controller library on 64-bit Windows.".into())
}

/// Trace a jump-only preview on the selected G3 until Stop.
pub fn preview_outline_at(
    port: &str,
    list: &super::mirror::MirrorList,
    grid: &super::calibration::GridCorrection,
    cancelled: &dyn Fn() -> bool,
) -> Result<BoardStatus, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        poll_status_at(port)?.ok_or("The G3 is busy.")?;
        return windows::try_with_board_at(Some(port), |lib| {
            windows::with_acquired_card(lib, || unsafe {
                super::mirror::lcs2::preview(lib, list, grid, cancelled)
            })
        })?
        .ok_or_else(|| "The G3 is busy.".into());
    }
    super::native::preview_outline_session(port, list, grid, cancelled)
}

/// Exercise the board's volatile list executor with delays. No path
/// or laser-control instruction can be supplied to this diagnostic.
pub fn run_wait_job() -> Result<WaitJobResult, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if available() {
        return windows::with_board(|lib| match windows::wait_job(lib, 650, || false, || {})? {
            WaitOutcome::Finished { job } => Ok(job),
            WaitOutcome::Stopped { .. } => Err("The G3 wait job was interrupted.".into()),
        });
    }
    match native_wait(650, super::native::run_wait_once(650)?) {
        WaitOutcome::Finished { job } => Ok(job),
        WaitOutcome::Stopped { .. } => Err("The G3 wait job was interrupted.".into()),
    }
}

/// A wait that was sent directly over USB, in the terms of one that ran
/// through the controller library.
fn native_wait(wait_ms: u32, run: super::native::WaitRun) -> WaitOutcome {
    use super::native::WaitRun;
    match run {
        WaitRun::Finished {
            first_busy_ms,
            finished_ms,
            records,
        } => WaitOutcome::Finished {
            job: WaitJobResult {
                slot: 1,
                wait_ms,
                first_busy_ms,
                finished_ms,
                executed_through: records,
            },
        },
        WaitRun::Stopped {
            first_busy_ms,
            elapsed_ms,
            stop_to_idle_ms,
        } => WaitOutcome::Stopped {
            first_busy_ms,
            elapsed_ms,
            stop_to_idle_ms,
        },
    }
}

/// Run three fresh wait-only lists while retaining the same card. The second
/// is shorter and the third reuses its exact end position.
pub fn run_wait_sequence(cancelled: impl Fn() -> bool) -> Result<Vec<WaitJobResult>, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if available() {
        return windows::with_board(|lib| {
            windows::with_acquired_card(lib, || {
                [650, 250, 250]
                    .into_iter()
                    .enumerate()
                    .map(|(i, wait_ms)| {
                        match windows::wait_on_acquired_card(lib, wait_ms, &cancelled, || {}) {
                            Ok(WaitOutcome::Finished { job }) => Ok(job),
                            Ok(WaitOutcome::Stopped { .. }) => {
                                Err(format!("G3 wait {} was stopped.", i + 1))
                            }
                            Err(error) => Err(format!("G3 wait {}: {error}", i + 1)),
                        }
                    })
                    .collect()
            })
        });
    }
    let _ = cancelled;
    Err("This needs the controller library on 64-bit Windows.".into())
}

/// Run a compiled diode job on the selected USB controller, retaining the SDK
/// manager for staging, marking, shutdown and card release.
///
/// # Safety
/// This can emit optical power. The caller must satisfy the operating
/// requirements of [super::staging::windows::run_diode_marking_groups].
#[cfg(all(windows, target_arch = "x86_64"))]
pub unsafe fn run_diode_job_at(
    port_path: &str,
    groups: &[super::staging::CalibratedList<'_>],
    cover: &super::cover::DoorInput,
    group_timeout: std::time::Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<super::staging::windows::CompletedGroup>, String> {
    unsafe {
        run_diode_job_with_progress_at(
            port_path,
            groups,
            cover,
            group_timeout,
            cancelled,
            &|| {},
            &|_| {},
        )
    }?
    .completed()
}

/// Execute a job with callbacks for board activity and confirmed instructions.
/// # Safety
/// The operating requirements of [run_diode_job_at] apply here as well.
#[cfg(all(windows, target_arch = "x86_64"))]
pub unsafe fn run_diode_job_with_progress_at(
    port_path: &str,
    groups: &[super::staging::CalibratedList<'_>],
    cover: &super::cover::DoorInput,
    group_timeout: std::time::Duration,
    cancelled: &dyn Fn() -> bool,
    on_busy: &dyn Fn(),
    on_group: &dyn Fn(usize),
) -> Result<super::staging::windows::SequenceOutcome, String> {
    unsafe {
        run_marking_job_with_progress_at(
            port_path,
            groups,
            None,
            cover,
            group_timeout,
            cancelled,
            on_busy,
            on_group,
        )
    }
}

/// Execute a validated diode sequence or a single calibrated fiber group.
/// # Safety
/// The operating requirements of [run_diode_job_at] apply here as well.
#[cfg(all(windows, target_arch = "x86_64"))]
#[expect(
    clippy::too_many_arguments,
    reason = "Keep the controller settings and execution callbacks explicit at the SDK boundary."
)]
pub unsafe fn run_marking_job_with_progress_at(
    port_path: &str,
    groups: &[super::staging::CalibratedList<'_>],
    fiber_start_us: Option<u16>,
    cover: &super::cover::DoorInput,
    group_timeout: std::time::Duration,
    cancelled: &dyn Fn() -> bool,
    on_busy: &dyn Fn(),
    on_group: &dyn Fn(usize),
) -> Result<super::staging::windows::SequenceOutcome, String> {
    windows::try_with_board_at(Some(port_path), |lib| unsafe {
        let controller = cover.controller_fingerprint();
        {
            let mut pending = PENDING_FIBER_OFF.lock().unwrap_or_else(|e| e.into_inner());
            if pending.contains(controller) {
                return Err("Fiber shutdown is unconfirmed. Press Stop to retry shutdown before starting another job.".into());
            }
            if fiber_start_us.is_some() {
                pending.insert(controller.to_owned());
            }
        }
        let result = super::staging::windows::run_marking_with_progress(
            lib,
            groups,
            fiber_start_us,
            cover,
            group_timeout,
            cancelled,
            on_busy,
            on_group,
        );
        if result.is_ok() {
            PENDING_FIBER_OFF.lock().unwrap_or_else(|e| e.into_inner()).remove(controller);
        }
        result
    })?
    .ok_or_else(|| "Another BSL operation is in progress.".into())
}

// Failed jobs can cause the service to discard its USB session. Keep an
// uncertain shutdown tied to the physical controller across reconnects.
#[cfg(all(windows, target_arch = "x86_64"))]
static PENDING_FIBER_OFF: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Preflight must also reject a new Start before its asynchronous worker is launched.
pub fn check_fiber_shutdown(controller: &str) -> Result<(), String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if PENDING_FIBER_OFF
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(controller)
    {
        return Err("Fiber shutdown is unconfirmed. Press Stop to retry shutdown before starting another job.".into());
    }
    if super::native::fiber_shutdown_pending(controller) {
        return Err("Fiber shutdown is unconfirmed. Press Stop to retry shutdown before starting another job.".into());
    }
    Ok(())
}

/// Execute a prepared job directly over USB, on the desktop's connection. The
/// callbacks report board activity and confirmed instructions.
#[expect(
    clippy::too_many_arguments,
    reason = "The same arguments as the job call of the Windows controller library."
)]
pub fn run_native_job_at(
    port_path: &str,
    groups: &[super::staging::CalibratedList<'_>],
    fiber_start_us: Option<u16>,
    cover: &super::cover::DoorInput,
    group_timeout: std::time::Duration,
    cancelled: &dyn Fn() -> bool,
    on_busy: &dyn Fn(),
    on_group: &dyn Fn(usize),
) -> Result<super::native::JobRun, String> {
    super::native::run_job_session(
        port_path,
        groups,
        fiber_start_us,
        cover,
        group_timeout,
        cancelled,
        on_busy,
        on_group,
    )
}

/// Whether this computer can send a prepared job. With the controller library
/// every prepared job can be sent. Directly over USB each group needs the
/// lens map of its source.
pub fn check_job_can_be_sent(
    groups: &[super::staging::CalibratedList<'_>],
    fiber_start_us: Option<u16>,
) -> Result<(), String> {
    if uses_library() {
        return Ok(());
    }
    super::native::check_job(groups, fiber_start_us)
}

/// A bounded desktop Stop check. The caller owns the selected port and signals
/// cancellation to the thread that is already polling the running list.
pub fn check_stop_at(
    port_path: &str,
    cancelled: impl Fn() -> bool,
    on_busy: impl Fn(),
) -> Result<WaitOutcome, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if uses_library() {
        return windows::try_with_board_at(Some(port_path), |lib| {
            windows::wait_job(lib, 12_000, cancelled, on_busy)
        })?
        .ok_or_else(|| "Another BSL operation is in progress.".into());
    }
    super::native::run_wait_session(port_path, 12_000, &cancelled, &on_busy)
        .map(|run| native_wait(12_000, run))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn success(name: &str, code: u32) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("LCS2 {name} returned 0x{code:08x}."))
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) mod execution;

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) mod ports;

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) mod windows {
    use super::{BoardStatus, ListState, PortLevels, WaitJobResult, WaitOutcome, ports, success};
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
    };
    use std::{path::PathBuf, sync::Mutex};

    // The SDK maintains one board manager per process.
    static BOARD_MANAGER: Mutex<Manager> = Mutex::new(Manager {
        library: None,
        session_port: None,
        initialized: false,
        card_acquired: false,
        cleanup_error: None,
    });

    pub(super) struct Manager {
        // The vendor can leave worker threads alive after free_dll. Keep their
        // executable code mapped until process exit, even across disconnects.
        library: Option<(PathBuf, Library)>,
        session_port: Option<String>,
        initialized: bool,
        card_acquired: bool,
        cleanup_error: Option<String>,
    }

    impl Manager {
        pub(super) fn release(&mut self) -> Result<(), String> {
            if let Some(error) = &self.cleanup_error {
                return Err(error.clone());
            }
            if self.initialized {
                let lib = &self.library.as_ref().expect("initialized library").1;
                let result = unsafe {
                    let free = lib.get::<NoArgs>(b"free_dll\0").map_err(bind)?;
                    let release = if self.card_acquired {
                        let release = lib.get::<Card>(b"release_card\0").map_err(bind)?;
                        self.card_acquired = false;
                        success("release_card", release(0))
                    } else {
                        Ok(())
                    };
                    let freed = success("free_dll", free());
                    release.and(freed)
                };
                self.initialized = false;
                if let Err(error) = result {
                    self.cleanup_error = Some(error.clone());
                    return Err(error);
                }
            }
            Ok(())
        }
    }

    pub(super) fn begin_session(port: &str) -> Result<BoardStatus, String> {
        try_with_manager(|mgr| {
            if mgr.session_port.is_some() {
                return Err("Another G3 session owns the controller.".into());
            }
            mgr.session_port = Some(port.to_owned());
            let board = with_board_locked(mgr, Some(port), read);
            if board.is_err() {
                mgr.session_port = None;
            }
            board
        })?
        .ok_or_else(|| "Another BSL operation is in progress.".to_owned())
    }

    pub(super) fn end_session() -> Result<(), String> {
        let mut manager = BOARD_MANAGER
            .lock()
            .map_err(|_| "The BSL board manager failed.")?;
        manager.session_port = None;
        manager.release()
    }

    type NoArgs = unsafe extern "system" fn() -> u32;
    type Card = unsafe extern "system" fn(u32) -> u32;
    type GetStatus = unsafe extern "system" fn(u32, *mut u32, *mut u32) -> u32;
    type ReadList = unsafe extern "system" fn(u32, *mut u32) -> u32;

    fn bind(e: libloading::Error) -> String {
        format!("Incompatible LCS2 SDK: {e}")
    }

    pub(super) fn with_board<T>(
        operation: impl FnOnce(&Library) -> Result<T, String>,
    ) -> Result<T, String> {
        try_with_board_at(None, operation)?
            .ok_or_else(|| "Another BSL operation is in progress.".into())
    }

    pub(in crate::bsl) fn try_with_board_at<T>(
        port_path: Option<&str>,
        operation: impl FnOnce(&Library) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        try_with_manager(|guard| with_board_locked(guard, port_path, operation))
    }

    pub(super) fn try_with_manager<T>(
        operation: impl FnOnce(&mut Manager) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        let mut guard = match BOARD_MANAGER.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(None),
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err("The BSL board manager failed.".into());
            }
        };
        operation(&mut guard).map(Some)
    }

    pub(super) fn with_board_locked<T>(
        mgr: &mut Manager,
        port_path: Option<&str>,
        operation: impl FnOnce(&Library) -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(error) = &mgr.cleanup_error {
            return Err(error.clone());
        }
        let result = validate_port(port_path, mgr.session_port.as_deref())
            .and_then(|()| run_operation(mgr, operation));
        if mgr.session_port.is_some() && result.is_ok() {
            return result;
        }
        match (result, mgr.release()) {
            (result, Ok(())) => result,
            (Ok(_), Err(e)) => Err(format!(
                "The board operation completed, but SDK cleanup failed: {e}"
            )),
            (Err(operation), Err(cleanup)) => {
                Err(format!("{operation} SDK cleanup also failed: {cleanup}"))
            }
        }
    }

    fn validate_port(port_path: Option<&str>, session_port: Option<&str>) -> Result<(), String> {
        let mut boards = crate::usb_identity::list_galvo_usb_identities()?;
        boards.retain(|id| id.hint == crate::usb_identity::GalvoUsbBoardHint::Bsl);
        let [id] = boards.as_slice() else {
            return Err(format!(
                "Connect one BSL controller. Beam Bench found {}.",
                boards.len()
            ));
        };
        if !id.is_sea_laser() {
            return Err(
                "This status check requires the SEA-LASER USB controller (04b4:1004).".into(),
            );
        }
        if [port_path, session_port]
            .into_iter()
            .flatten()
            .any(|p| id.port_path() != p)
        {
            return Err(
                "The SEA-LASER controller is no longer on the selected USB port. Scan again."
                    .into(),
            );
        }
        Ok(())
    }

    fn run_operation<T>(
        mgr: &mut Manager,
        operation: impl FnOnce(&Library) -> Result<T, String>,
    ) -> Result<T, String> {
        let path =
            super::library_dir().ok_or("Choose the G3 controller library folder in G3 setup.")?;
        if !path.is_absolute() {
            return Err("The LCS2 SDK path must be absolute.".into());
        }
        unsafe {
            if mgr.library.is_none() {
                let lib = Library::load_with_flags(
                    path.join(super::LIBRARY_FILE),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
                .map_err(|e| format!("Loading the LCS2 SDK failed: {e}"))?;
                mgr.library = Some((path.clone(), lib));
            }
            let (loaded_path, lib) = mgr.library.as_ref().expect("loaded SDK");
            if loaded_path != &path {
                return Err("Restart Beam Bench to change the LCS2 SDK directory.".into());
            }
            if !mgr.initialized {
                let init = lib.get::<NoArgs>(b"init_dll\0").map_err(bind)?;
                let _free = lib.get::<NoArgs>(b"free_dll\0").map_err(bind)?;
                let search = lib.get::<NoArgs>(b"search_cards\0").map_err(bind)?;
                let count = lib.get::<NoArgs>(b"count_cards\0").map_err(bind)?;
                success("init_dll", init())?;
                mgr.initialized = true;
                let found = search();
                let managed = count();
                if (found, managed) != (1, 1) {
                    return Err(format!(
                        "LCS2 found {found} USB boards and manages {managed}; expected one."
                    ));
                }
            }
            if mgr.session_port.is_none() {
                return operation(lib);
            }
            if !mgr.card_acquired {
                let acquire = lib.get::<Card>(b"acquire_card\0").map_err(bind)?;
                let _release = lib.get::<Card>(b"release_card\0").map_err(bind)?;
                success("acquire_card", acquire(0))?;
                mgr.card_acquired = true;
            }
            on_session_card(lib, || operation(lib))
        }
    }

    // A logical connection owns one card until disconnect or SDK teardown.
    // Nested list helpers also support standalone DLLs, which own their own card.
    // The manager mutex serializes operations. This scope follows the current
    // call, even when successive desktop operations arrive on different threads.
    thread_local! {
        static SESSION_CARD: std::cell::Cell<*const Library> = const {
            std::cell::Cell::new(std::ptr::null())
        };
    }

    pub(super) fn on_session_card<T>(lib: &Library, operation: impl FnOnce() -> T) -> T {
        struct Restore(*const Library);
        impl Drop for Restore {
            fn drop(&mut self) {
                SESSION_CARD.set(self.0);
            }
        }
        let _restore = Restore(SESSION_CARD.replace(lib));
        operation()
    }

    pub(in crate::bsl) fn read(lib: &Library) -> Result<BoardStatus, String> {
        // The SDK already assigned board 0. Indexed reads avoid reassigning it.
        unsafe {
            let status = lib.get::<GetStatus>(b"n_get_status\0").map_err(bind)?;
            let (mut word, mut position) = (0, 0);
            success("n_get_status", status(0, &mut word, &mut position))?;
            let connected = word & 2 != 0;
            let list_state = if connected {
                let read_list = lib.get::<ReadList>(b"n_read_status\0").map_err(bind)?;
                let mut bits = 0;
                success("n_read_status", read_list(0, &mut bits))?;
                Some(ListState::from_word(bits))
            } else {
                None
            };
            Ok(BoardStatus {
                connected,
                cache_ready: word & 1 != 0,
                free_4k_blocks: (word >> 24) as u8,
                list_state,
            })
        }
    }

    pub(super) fn read_axes(
        lib: &Library,
        configured_z_axis: Option<u8>,
    ) -> Result<super::AxisReadback, String> {
        type GetAxis = unsafe extern "system" fn(u32, *mut u32, *mut u32, *mut u32) -> u32;
        let idle = || {
            let board = read(lib)?;
            if board.connected && board.cache_ready && board.list_state == Some(ListState::Idle) {
                Ok(board)
            } else {
                Err(
                    "The G3 must be connected, ready and idle to read its extension axes."
                        .to_owned(),
                )
            }
        };
        idle()?;
        let (mut flags, mut x, mut y) = (0, 0, 0);
        // Indexed status getter only; all four ABI parameters are uint32_t or pointers to it.
        unsafe {
            let get = lib.get::<GetAxis>(b"n_get_axis_status\0").map_err(bind)?;
            success("n_get_axis_status", get(0, &mut flags, &mut x, &mut y))?;
        }
        Ok(super::AxisReadback {
            status_word: flags,
            configured_z_axis,
            axes: [
                super::AxisCounter::from_words(x, flags),
                super::AxisCounter::from_words(y, flags >> 8),
            ],
            board_after_read: idle()?,
        })
    }

    pub(in crate::bsl) fn bind_controller_fingerprint(
        lib: &Library,
    ) -> Result<impl Fn() -> Result<String, String> + '_, String> {
        use sha2::{Digest, Sha256};
        type Serial = unsafe extern "system" fn(u32, *mut std::ffi::c_char, i32) -> u32;
        unsafe {
            let serial = lib.get::<Serial>(b"n_get_serial_number\0").map_err(bind)?;
            Ok(move || {
                let mut bytes = [0xff_u8; 256];
                success(
                    "n_get_serial_number",
                    serial(0, bytes.as_mut_ptr().cast(), bytes.len() as i32),
                )?;
                let end = bytes
                    .iter()
                    .position(|byte| *byte == 0)
                    .ok_or("The G3 serial number was incomplete.")?;
                let serial = &bytes[..end];
                if !serial.iter().all(|b| (32..127).contains(b))
                    || serial.iter().all(|b| *b == b' ')
                {
                    return Err("The G3 did not provide a usable controller identity.".to_owned());
                }
                Ok(format!("{:x}", Sha256::digest(serial)))
            })
        }
    }

    pub(super) fn read_cover(lib: &Library) -> Result<super::CoverReading, String> {
        let identify = bind_controller_fingerprint(lib)?;
        let controller_sha256 = identify()?;
        let first = read_ports(lib, true)?;
        std::thread::sleep(std::time::Duration::from_millis(100));
        let second = read_ports(lib, true)?;
        if identify()? != controller_sha256 || first.input_mask != second.input_mask {
            return Err(
                "The controller or its input levels changed during the G3 cover reading.".into(),
            );
        }
        Ok(super::CoverReading {
            input_mask: second.input_mask,
            controller_sha256,
            board: second.board_after_read,
        })
    }

    pub(super) fn read_ports(lib: &Library, require_idle: bool) -> Result<PortLevels, String> {
        let connected_board = || -> Result<BoardStatus, String> {
            let board = read(lib)?;
            if !board.connected {
                return Err("The G3 disconnected during the port read.".into());
            }
            if require_idle && (!board.cache_ready || board.list_state != Some(ListState::Idle)) {
                return Err("The G3 must be idle to compare its inputs.".into());
            }
            Ok(board)
        };
        connected_board()?;
        // These getters return the entire mask, including valid zero and all-ones
        // values. Check the SDK error separately after each read.
        unsafe {
            let inputs = ports::bind_inputs(lib)?;
            let outputs = ports::bind_outputs(lib)?;
            let input_mask = inputs()?;
            let output_mask = outputs()?;
            Ok(PortLevels {
                input_mask,
                output_mask,
                board_after_read: connected_board()?,
            })
        }
    }

    pub(in crate::bsl) fn confirm_idle(lib: &Library) -> Result<BoardStatus, String> {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let status = read(lib)?;
            if status.connected && status.cache_ready && status.list_state == Some(ListState::Idle)
            {
                return Ok(status);
            }
            if !status.connected || Instant::now() >= deadline {
                return Err("The G3 did not confirm idle after stop.".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub(in crate::bsl) fn with_acquired_card<T>(
        lib: &Library,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        if std::ptr::eq(SESSION_CARD.get(), lib) {
            return operation();
        }
        unsafe {
            let acquire = lib.get::<Card>(b"acquire_card\0").map_err(bind)?;
            let release = lib.get::<Card>(b"release_card\0").map_err(bind)?;
            success("acquire_card", acquire(0))?;
            let result = operation();
            let released = success("release_card", release(0));
            match (result, released) {
                (result, Ok(())) => result,
                (Ok(_), Err(e)) => Err(e),
                (Err(e), Err(cleanup)) => Err(format!("{e} {cleanup}")),
            }
        }
    }

    pub(super) fn stop(lib: &Library, inhibit: bool) -> Result<BoardStatus, String> {
        type Card = unsafe extern "system" fn(u32) -> u32;
        unsafe {
            let stop = lib.get::<Card>(b"n_stop_execution\0").map_err(bind)?;
            if !read(lib)?.connected {
                return Err("The G3 disconnected before the stop.".into());
            }
            with_acquired_card(lib, || {
                let shutdown = if inhibit {
                    lib.get::<super::execution::OutputGate>(b"n_set_laser_control\0")
                        .map_err(bind)
                        .and_then(|gate| success("n_set_laser_control", gate(0, false)))
                } else {
                    Ok(())
                };
                let stopped = success("n_stop_execution", stop(0)).and_then(|()| confirm_idle(lib));
                match (shutdown, stopped) {
                    (Ok(()), status) => status,
                    (Err(gate), Ok(_)) => Err(format!(
                        "G3 reported idle but output shutdown was unconfirmed: {gate}"
                    )),
                    (Err(gate), Err(stop)) => Err(format!(
                        "G3 output shutdown unconfirmed: {gate}. Stop unconfirmed: {stop}"
                    )),
                }
            })
        }
    }

    pub(super) fn load_grid_only(
        lib: &Library,
        grid: &crate::bsl::calibration::GridCorrection,
    ) -> Result<(BoardStatus, BoardStatus), String> {
        type Load = unsafe extern "system" fn(u32, *const std::ffi::c_char, i32) -> u32;
        let (_file, path) = grid.sdk_file()?;
        unsafe {
            let load = lib.get::<Load>(b"n_load_correction_file\0").map_err(bind)?;
            super::load_grid_between_idle_reads(
                || read(lib),
                || {
                    success(
                        "n_load_correction_file",
                        load(
                            0,
                            path.as_ptr(),
                            crate::bsl::calibration::GridCorrection::SDK_FILE_TYPE,
                        ),
                    )
                },
            )
        }
    }

    pub(super) fn wait_job(
        lib: &Library,
        wait_ms: u32,
        cancelled: impl Fn() -> bool,
        on_busy: impl Fn(),
    ) -> Result<WaitOutcome, String> {
        let board = read(lib)?;
        if !board.connected || !board.cache_ready {
            return Err("The G3 controller buffer must be connected and ready.".into());
        }
        with_acquired_card(lib, || {
            wait_on_acquired_card(lib, wait_ms, cancelled, on_busy)
        })
    }

    pub(super) fn wait_on_acquired_card(
        lib: &Library,
        wait_ms: u32,
        cancelled: impl Fn() -> bool,
        on_busy: impl Fn(),
    ) -> Result<WaitOutcome, String> {
        use super::execution::{Completion, SlotExecutor};
        use std::time::Duration;
        const SLOT: u32 = 1;
        type Control = unsafe extern "system" fn(u32, bool) -> u32;
        type Card = unsafe extern "system" fn(u32) -> u32;
        type CardArg = unsafe extern "system" fn(u32, u32) -> u32;
        // Resolve all operations before changing a list. Functions and units
        // follow lcsApi.h. ListStatus busy bits 8 and 9 correspond to lists 1 and 2.
        unsafe {
            let executor = SlotExecutor::bind(lib)?;
            let start = lib.get::<CardArg>(b"n_set_start_list\0").map_err(bind)?;
            let pointer = lib
                .get::<GetStatus>(b"n_get_list_pointer\0")
                .map_err(bind)?;
            let delay = lib.get::<CardArg>(b"n_long_delay\0").map_err(bind)?;
            let end = lib.get::<Card>(b"n_set_end_of_list\0").map_err(bind)?;
            let inhibit = lib.get::<Control>(b"n_set_laser_control\0").map_err(bind)?;
            let initial = read(lib)?;
            if !initial.connected
                || !initial.cache_ready
                || initial.list_state != Some(ListState::Idle)
            {
                return Err(
                    "A list is busy, open, looping or paused. Wait for the controller to be idle."
                        .into(),
                );
            }
            if cancelled() {
                return Err("G3 wait cancelled before staging.".into());
            }
            success("disable marking", inhibit(0, false))?;
            success("n_set_start_list", start(0, SLOT))?;
            let write_pointer = || -> Result<(u32, u32), String> {
                let (mut slot, mut pos) = (0, 0);
                success("n_get_list_pointer", pointer(0, &mut slot, &mut pos))?;
                Ok((slot, pos))
            };
            let queued = (|| {
                let (slot, pos) = write_pointer()?;
                if slot != SLOT || pos != 0 {
                    return Err(format!(
                        "List opened at slot {slot}, position {pos}; expected slot 1, position 0."
                    ));
                }
                for microseconds in super::list_delay_chunks(wait_ms * 1000) {
                    if cancelled() {
                        return Err("G3 wait cancelled during staging.".into());
                    }
                    success("n_long_delay", delay(0, microseconds))?;
                }
                let (slot, pos) = write_pointer()?;
                if slot != SLOT || pos != 18 * (wait_ms * 1000).div_ceil(10_000) {
                    return Err("The list length did not match the freshly written delays.".into());
                }
                Ok(pos)
            })();
            let sealed = success("n_set_end_of_list", end(0));
            let expected_end = match (queued, sealed) {
                (Err(write), Err(seal)) => {
                    return Err(format!("{write} Closing the wait list also failed: {seal}"));
                }
                (Err(error), Ok(())) | (Ok(_), Err(error)) => return Err(error),
                (Ok(pos), Ok(())) => pos,
            };
            let (sealed_slot, sealed_pos) = write_pointer()?;
            if (sealed_slot, sealed_pos) != (SLOT, expected_end) {
                return Err(format!(
                    "The sealed G3 wait list reported slot {sealed_slot}, position {sealed_pos}; expected slot {SLOT}, position {expected_end}."
                ));
            }
            let sealed_board = read(lib)?;
            if !sealed_board.connected
                || !sealed_board.cache_ready
                || sealed_board.list_state != Some(ListState::Idle)
            {
                return Err("The G3 must be connected with a ready buffer and idle lists after sealing the wait list.".into());
            }
            let completion = executor.run(
                expected_end,
                Duration::from_millis(u64::from(wait_ms.saturating_sub(30))),
                Duration::from_millis(u64::from(wait_ms) + 3000),
                &cancelled,
                &on_busy,
                &[],
                None,
            )?;
            match completion {
                Completion::Finished {
                    first_busy_ms,
                    elapsed_ms,
                    position,
                } => Ok(WaitOutcome::Finished {
                    job: WaitJobResult {
                        slot: SLOT,
                        wait_ms,
                        first_busy_ms,
                        finished_ms: elapsed_ms,
                        executed_through: position,
                    },
                }),
                Completion::Stopped {
                    first_busy_ms,
                    elapsed_ms,
                    stop_to_idle_ms,
                } => Ok(WaitOutcome::Stopped {
                    first_busy_ms,
                    elapsed_ms,
                    stop_to_idle_ms,
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ListState::{self, *};

    #[test]
    fn the_chosen_library_folder_wins_over_the_environment() {
        use std::path::PathBuf;
        let pick = super::pick_library_dir;
        assert_eq!(pick(None, None), None);
        assert_eq!(
            pick(None, Some("/from-environment".into())),
            Some(PathBuf::from("/from-environment"))
        );
        assert_eq!(
            pick(
                Some(PathBuf::from("/from-profile")),
                Some("/from-environment".into())
            ),
            Some(PathBuf::from("/from-profile"))
        );
    }

    #[test]
    fn axis_counters_decode_flags_and_keep_the_full_signed_difference() {
        for flags in 0..16 {
            let axis = super::AxisCounter::from_words(0x3fff_5af9, 0xffff_fff0 | flags);
            assert_eq!(axis.pulses_from_sdk_default, -42_247);
            assert_eq!(
                [
                    axis.stopped,
                    axis.zero_signal,
                    axis.negative_limit_signal,
                    axis.positive_limit_signal
                ],
                [
                    flags & 1 != 0,
                    flags & 2 != 0,
                    flags & 4 != 0,
                    flags & 8 != 0
                ]
            );
        }
        for (word, delta) in [
            (0, -1_073_741_824),
            (0x4000_0000, 0),
            (u32::MAX, 3_221_225_471),
        ] {
            assert_eq!(
                super::AxisCounter::from_words(word, 0).pulses_from_sdk_default,
                delta
            );
        }
    }

    #[test]
    fn list_delays_match_the_observed_dwell_and_preserve_remainders() {
        use super::list_delay_chunks;
        assert_eq!(list_delay_chunks(0).len(), 0);
        assert!(list_delay_chunks(10_001).eq([10_000, 1]));
        assert!(list_delay_chunks(650_000).eq([10_000; 65]));
        assert_eq!(
            list_delay_chunks(u32::MAX).map(u64::from).sum::<u64>(),
            u64::from(u32::MAX)
        );
    }

    #[test]
    fn wait_job_accepts_only_idle_or_list_one_running() {
        for bits in 0..0x400 {
            let reserved = 0xe0;
            match bits & !reserved {
                0 => assert_eq!(super::slot_one_busy(bits), Ok(false)),
                0x100 => assert_eq!(super::slot_one_busy(bits), Ok(true)),
                _ => assert!(super::slot_one_busy(bits).is_err(), "{bits:#x}"),
            }
        }
    }

    #[test]
    fn list_activity_decodes_the_documented_flags_independently_of_buffer_space() {
        for (word, expected) in [
            (0, Idle),
            (0xffff_fce0, Idle),
            (1, Open),
            (2, Open),
            (4, Open),
            (0x100, Running),
            (0x200, Running),
            (0x301, Running),
            (0x108, Looping),
            (0x318, Paused),
        ] {
            assert_eq!(ListState::from_word(word), expected, "word {word:#x}");
        }
    }

    #[test]
    fn grid_load_requires_idle_before_and_after_and_never_retries() {
        use super::{BoardStatus, ListState, load_grid_between_idle_reads};
        for (connected, ready, state) in [
            (false, true, None),
            (true, false, Some(ListState::Idle)),
            (true, true, Some(ListState::Open)),
            (true, true, Some(ListState::Paused)),
            (true, true, Some(ListState::Looping)),
            (true, true, Some(ListState::Running)),
        ] {
            for fail_at in [1, 2] {
                let (mut reads, mut loads) = (0, 0);
                let result = load_grid_between_idle_reads(
                    || {
                        reads += 1;
                        let (connected, cache_ready, list_state) = if reads == fail_at {
                            (connected, ready, state)
                        } else {
                            (true, true, Some(ListState::Idle))
                        };
                        Ok(BoardStatus {
                            connected,
                            cache_ready,
                            list_state,
                            free_4k_blocks: 255,
                        })
                    },
                    || {
                        loads += 1;
                        Ok(())
                    },
                );
                let err = result.unwrap_err();
                assert_eq!((reads, loads), (fail_at, fail_at - 1));
                assert_eq!(err.contains("accepted the grid"), fail_at == 2);
            }
        }
    }
}
