//! The laser operations the desktop, the service and the command line use. All
//! of them go directly over USB through `native`.
use serde::Serialize;

/// Durations for consecutive long-delay list instructions. On a Gweike G3 a
/// single 650,000 us instruction finished immediately, while 65 instructions
/// of 10,000 us produced the expected dwell. Preserve any fractional chunk.
pub fn list_delay_chunks(total_us: u32) -> impl ExactSizeIterator<Item = u32> {
    const CHUNK_US: u32 = 10_000;
    (0..total_us.div_ceil(CHUNK_US)).map(move |i| (total_us - i * CHUNK_US).min(CHUNK_US))
}

#[derive(Clone, Debug, Serialize)]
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

#[derive(Debug, Serialize)]
pub struct WaitJobResult {
    pub slot: u32,
    pub wait_ms: u32,
    pub first_busy_ms: u128,
    pub finished_ms: u128,
    /// The number of wait records the list held.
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

/// True where a status read can reach a galvo laser: everywhere, directly over USB.
pub fn status_available() -> bool {
    super::native::supported()
}

pub fn read_status() -> Result<BoardStatus, String> {
    super::native::read_status()
}

/// Explicit diagnostic, separate from the normal board poll.
pub fn read_port_levels() -> Result<PortLevels, String> {
    super::native::read_port_levels()
}

/// Two equal input snapshots and an identified controller, read in one idle SDK session.
pub struct CoverReading {
    pub input_mask: u32,
    pub controller_sha256: String,
    pub board: BoardStatus,
}

pub fn read_cover_at(port_path: Option<&str>) -> Result<CoverReading, String> {
    let port = port_path.ok_or("Connect to the laser before reading its door input.")?;
    super::native::read_session_cover(port)
}

/// Owns the USB session for the lifetime of a desktop connection.
pub struct BoardConnection {
    open: bool,
    fingerprint: String,
}

impl BoardConnection {
    pub fn open(port: &str) -> Result<(Self, BoardStatus), String> {
        let (board, fingerprint) = super::native::begin_identified_session(port)?;
        Ok((
            Self {
                open: true,
                fingerprint,
            },
            board,
        ))
    }
    pub fn controller_fingerprint(&self) -> &str {
        &self.fingerprint
    }
    pub fn close(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.open) {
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
pub fn set_focus_pilot_at(
    port: &str,
    guard: &super::cover::FocusGuard,
    enabled: bool,
) -> Result<u32, String> {
    super::native::set_focus_pilot(port, guard, enabled)
}

pub fn read_idle_ports_at(port_path: &str) -> Result<PortLevels, String> {
    super::native::read_session_ports(port_path)
}

pub fn write_idle_output_bit_at(port_path: &str, bit: u8, high: bool) -> Result<(), String> {
    super::native::write_session_output_bit(port_path, bit, high)
}

/// Read both indexed counters between idle board samples. The configured Z
/// index labels a counter for display and never selects or commands a motor.
pub fn read_axis_counters(
    port_path: Option<&str>,
    configured_z_axis: Option<u8>,
) -> Result<AxisReadback, String> {
    if configured_z_axis.is_some_and(|index| index > 1) {
        return Err("The Z axis index must be 0 or 1.".into());
    }
    super::native::read_axes(port_path, configured_z_axis)
}

pub use super::native::jog_lift_session as jog_lift_at;
pub use super::native::step_generic_z_session as step_generic_z_at;
pub use super::native::turn_rotary_session as turn_rotary_at;

/// Execute one calibrated, relative lift step. No mirror or marking commands are queued.
pub fn step_lift_at(
    port: &str,
    index: u8,
    pulses: i32,
    expected: [u32; 2],
    guard: &super::cover::FocusGuard,
    cancelled: &dyn Fn() -> bool,
) -> Result<AxisReadback, String> {
    if index != 1
        || !(super::native::SMALLEST_LIFT_MOVE..=super::native::MAX_AUTOFOCUS_PULSES)
            .contains(&pulses.unsigned_abs())
    {
        return Err("Invalid focus lift axis or step size.".into());
    }
    super::native::step_lift_session(port, index, pulses, expected, guard, cancelled)
}

/// Move the calibrated lift by `pulses`, in as many steps as that takes.
/// No mirror or marking commands are queued.
pub fn move_lift_at(
    port: &str,
    pulses: i32,
    cover: &super::cover::DoorInput,
    cancelled: &dyn Fn() -> bool,
) -> super::native::LiftMove {
    super::native::move_lift_session(port, pulses, cover, cancelled)
}

/// Poll only the board on the selected USB port. A concurrent operation owns
/// the SDK when this returns None; its last idle reading is no longer current.
pub fn poll_status_at(port_path: &str) -> Result<Option<BoardStatus>, String> {
    super::native::poll_session(port_path)
}

/// Stop the selected controller and confirm idle. Over USB one frame stops
/// the list and switches laser output off.
pub fn stop_at(port_path: &str) -> Result<BoardStatus, String> {
    super::native::stop_session(port_path)
}

/// The Stop of a marking job: the same frame, which also switches laser
/// output off.
pub fn stop_marking_at(port_path: &str) -> Result<BoardStatus, String> {
    super::native::stop_session(port_path)
}

pub use super::native::LiveOutline;

/// Trace a jump-only preview until Stop, taking each outline that replaces
/// `live` between two batches of laps.
pub fn preview_live_outline_at(
    port: &str,
    list: &super::mirror::MirrorList,
    grid: &super::calibration::GridCorrection,
    cancelled: &dyn Fn() -> bool,
    live: &LiveOutline,
) -> Result<BoardStatus, String> {
    super::native::preview_live_outline_session(port, list, grid, cancelled, live)
}

/// One user-requested return to field center, with no outline or marking moves.
pub use super::native::center_mirrors_session as center_mirrors_at;

/// Trace a jump-only preview on the selected laser until Stop.
pub fn preview_outline_at(
    port: &str,
    list: &super::mirror::MirrorList,
    grid: &super::calibration::GridCorrection,
    cancelled: &dyn Fn() -> bool,
) -> Result<BoardStatus, String> {
    super::native::preview_outline_session(port, list, grid, cancelled)
}

/// Exercise the board's volatile list executor with delays. No path
/// or laser-control instruction can be supplied to this diagnostic.
pub fn run_wait_job() -> Result<WaitJobResult, String> {
    match native_wait(650, super::native::run_wait_once(650)?) {
        WaitOutcome::Finished { job } => Ok(job),
        WaitOutcome::Stopped { .. } => Err("The wait job was interrupted.".into()),
    }
}

/// A wait sent directly over USB, as the command line and the desktop report it.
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

/// Preflight must also reject a new Start before its asynchronous worker is launched.
pub fn check_fiber_shutdown(controller: &str) -> Result<(), String> {
    if super::native::fiber_shutdown_pending(controller) {
        return Err(
            "Shutdown is unconfirmed. Press Stop to retry shutdown before starting another job."
                .into(),
        );
    }
    Ok(())
}

/// Execute a prepared job directly over USB, on the desktop's connection. The
/// callbacks report board activity, confirmed instructions and the sliced
/// depth passes the laser has reached.
#[expect(
    clippy::too_many_arguments,
    reason = "A job, its safety inputs and its progress callbacks."
)]
pub fn run_native_job_at(
    port_path: &str,
    encoded: super::native::EncodedJob,
    cover: &super::cover::DoorInput,
    group_timeout: std::time::Duration,
    cancelled: &dyn Fn() -> bool,
    pause_wanted: &dyn Fn() -> bool,
    on_paused: &dyn Fn(bool),
    on_busy: &dyn Fn(),
    on_progress: &dyn Fn(usize),
    on_pass: &dyn Fn(usize),
    on_lift: &dyn Fn(i32),
) -> Result<super::native::JobRun, String> {
    super::native::run_job_session(
        port_path,
        encoded,
        cover,
        group_timeout,
        cancelled,
        pause_wanted,
        on_paused,
        on_busy,
        on_progress,
        on_pass,
        on_lift,
    )
}

/// Whether this computer can send a prepared job: each group needs the lens
/// map of its source.
pub fn check_job_can_be_sent(
    groups: &[super::staging::CalibratedList<'_>],
    fiber_start_us: Option<u16>,
) -> Result<(), String> {
    super::native::prepare_job(groups, fiber_start_us).map(drop)
}

pub use super::native::PauseCheck;

/// Pause, Stop during a pause, and Resume, on two lists that only wait: no
/// mirror moves and no laser output. On the only connected controller.
pub fn check_pause() -> Result<PauseCheck, String> {
    super::native::run_pause_check_once()
}

/// A bounded desktop Stop check. The caller owns the selected port and signals
/// cancellation to the thread that is already polling the running list.
pub fn check_stop_at(
    port_path: &str,
    cancelled: impl Fn() -> bool,
    on_busy: impl Fn(),
) -> Result<WaitOutcome, String> {
    super::native::run_wait_session(port_path, 12_000, &cancelled, &on_busy)
        .map(|run| native_wait(12_000, run))
}

#[cfg(test)]
mod tests {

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
}
