use super::{Ordering, SessionState, WaitOwner, sdk};
use crate::context::{PendingBslFocusFrame, ServiceContext};
use crate::error::{ServiceError, ServiceResult};
use crate::focus::{FocusMethod, converge};
use crate::ops::camera::bsl_height::compact::{PilotCheck, check_pilots};
use crate::ops::{
    camera::{bsl_height, bsl_lens::FACTORY_CAMERA},
    machine::active_profile,
};
use crate::runtime::MachineSessionHandle;
use beambench_core::{MachineProfile, galvo::GalvoSourceKind};
use beambench_galvo::bsl::native::{LARGEST_LIFT_STEP, SMALLEST_LIFT_MOVE};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(super) const STOPPED: &str = "The focus measurement was stopped.";

/// The name a camera's focus files are stored under: the part of its id after
/// the prefix. That is a number on Windows and a short name on macOS.
fn focus_key(camera: &str) -> Option<String> {
    let key = camera.strip_prefix("camera-native:")?;
    if let Ok(index) = key.parse::<u32>() {
        return Some(index.to_string());
    }
    ((1..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| key.to_owned())
}

type WindowFrame = Result<Vec<u8>, String>;

/// Ask the window for one fresh image in the height table's native sensor
/// mode. On macOS the window owns the camera, so the image comes from there.
fn request_window_frame(
    ctx: &ServiceContext,
    camera: &str,
) -> (String, mpsc::Receiver<WindowFrame>) {
    let request_id = Uuid::new_v4().to_string();
    let (tx, rx) = mpsc::sync_channel(1);
    // Only one autofocus runs at a time, so an older request is a stale one.
    *ctx.pending_bsl_focus_frame
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(PendingBslFocusFrame {
        request_id: request_id.clone(),
        tx,
    });
    ctx.emit_event(
        "bsl.focus_frame.requested",
        json!({ "request_id": request_id, "camera_id": camera }),
    );
    (request_id, rx)
}

fn abandon_window_frame(ctx: &ServiceContext, request_id: &str) {
    let mut pending = ctx
        .pending_bsl_focus_frame
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if pending
        .as_ref()
        .is_some_and(|request| request.request_id == request_id)
    {
        *pending = None;
    }
}

/// The window's answer to a focus image request: the encoded image, or why
/// it has none.
pub fn complete_focus_frame(
    ctx: &ServiceContext,
    request_id: &str,
    frame: WindowFrame,
) -> ServiceResult<()> {
    const MAX_BYTES: usize = 64 * 1024 * 1024;
    let request = {
        let mut pending = ctx
            .pending_bsl_focus_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match pending.take() {
            Some(request) if request.request_id == request_id => request,
            other => {
                *pending = other;
                return Err(ServiceError::not_found("No focus image is awaited."));
            }
        }
    };
    let frame = frame.and_then(|bytes| {
        if bytes.len() > MAX_BYTES {
            Err("Invalid camera frame: too large.".into())
        } else {
            Ok(bytes)
        }
    });
    let _ = request.tx.try_send(frame);
    Ok(())
}

/// One fresh image from the laser's camera in its native sensor mode. With
/// `window_camera` the window takes it, as on macOS.
pub(super) fn fresh_frame(
    ctx: &ServiceContext,
    camera: &str,
    window_camera: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<image::RgbImage, String> {
    if window_camera {
        let (request, rx) = request_window_frame(ctx, camera);
        let png =
            await_frame(&rx, cancelled).inspect_err(|_| abandon_window_frame(ctx, &request))?;
        image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .map(|im| im.into_rgb8())
            .map_err(|e| format!("Invalid camera frame: {e}"))
    } else {
        // Camera access can block in Windows. This thread owns no controller and
        // cannot move it if Stop or disconnect occurs while waiting for a frame.
        let (tx, rx) = mpsc::sync_channel(1);
        let id = camera.to_owned();
        std::thread::spawn(move || {
            let _ = tx.send(beambench_camera::capture_bsl_focus_image(&id));
        });
        await_frame(&rx, cancelled)
    }
}

/// Wait for the focus image without holding the controller, so Stop and
/// disconnect are honoured while the camera is slow.
fn await_frame<T>(
    rx: &mpsc::Receiver<Result<T, String>>,
    cancelled: &dyn Fn() -> bool,
) -> Result<T, String> {
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        if cancelled() {
            return Err(STOPPED.into());
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(frame) => return frame,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
            _ => return Err("Timed out reading the focus camera.".into()),
        }
    }
}

// Each reference is captured on this machine with one source in focus.
// Working in differences cancels the offset between raw camera rows and the factory software's height readout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Calibration {
    controller_port: String,
    // Legacy files had only a port. The native identity uses the USB serial
    // when present and a port-specific fallback otherwise.
    #[serde(default)]
    controller_fingerprint: Option<String>,
    table_sha256: String,
    height_increases_up: bool,
    /// The row of the plain blue spot at focus, for each source that has one.
    #[serde(default)]
    source_rows_px: BTreeMap<String, f64>,
    /// The overlapping pilots at focus, for each source that has them.
    #[serde(default)]
    compact_pilots: BTreeMap<String, bsl_height::compact::CompactReference>,
    /// Capture backend for an explicitly paired source. Never reuse a row
    /// measured with a different camera pipeline.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    paired_sources: BTreeMap<String, String>,
}

impl Calibration {
    fn sources(&self) -> Vec<String> {
        let mut sources: Vec<String> = self
            .source_rows_px
            .keys()
            .chain(self.compact_pilots.keys())
            .cloned()
            .collect();
        sources.sort();
        sources.dedup();
        sources
    }
}

/// Available factory targets or saved camera references for the active laser.
#[derive(Debug, PartialEq, Serialize)]
pub struct FocusReferenceStatus {
    /// Beam Bench has this laser's height table.
    pub height_table: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imported_distance_mm: Option<f64>,
    /// Present on factory-mode profiles. Empty means blocked, never try a stale save.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factory_sources: Option<Vec<String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub saved_heights_mm: BTreeMap<String, f64>,
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm_controller: Option<String>,
    pub controller_mismatch: bool,
}

#[derive(Debug, Serialize)]
pub struct FocusResult {
    pub moves: u32,
    pub travel_mm: f64,
    pub residual_mm: f64,
    pub pilot_check: PilotCheck,
}

/// The active flat galvo profile, its lift and its camera.
struct Setup {
    profile: MachineProfile,
    tolerance_mm: f64,
    axis: u8,
    half_mm: i32,
    camera: String,
    #[cfg(not(windows))]
    /// The window takes the images, as on macOS.
    window_camera: bool,
    files: Files,
}

/// Where one camera's focus reference and its height table are kept.
struct Files {
    reference: PathBuf,
    table: PathBuf,
}

fn safe_migrate_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    if dst.exists() {
        return Ok(());
    }
    let staged = dst.with_extension("migrate.tmp");
    std::fs::copy(src, &staged)?;
    if let Err(err) = std::fs::rename(&staged, dst) {
        let _ = std::fs::remove_file(&staged);
        return Err(err);
    }
    if let Err(err) = std::fs::remove_file(src) {
        tracing::warn!(
            src = %src.display(),
            dst = %dst.display(),
            error = %err,
            "Migrated legacy BSL autofocus file, but failed to remove old copy",
        );
    }
    Ok(())
}

fn find_unique_legacy_focus_key(
    dir: &Path,
    canonical_key: &str,
    allow_numeric_factory_migration: bool,
) -> Option<String> {
    let (vid, pid) = beambench_camera::extract_canonical_usb_vid_pid(canonical_key)?;
    let entries = std::fs::read_dir(dir).ok()?;
    let mut macos_matches = Vec::new();
    let mut numeric_matches = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(candidate) = name
            .strip_prefix("g3-")
            .and_then(|rest| rest.strip_suffix("-focus.json"))
        else {
            continue;
        };
        if candidate == canonical_key || candidate.is_empty() {
            continue;
        }
        if beambench_camera::extract_macos_legacy_uvc_vid_pid(candidate) == Some((vid, pid)) {
            macos_matches.push(candidate.to_owned());
        } else if allow_numeric_factory_migration && candidate.bytes().all(|b| b.is_ascii_digit()) {
            numeric_matches.push(candidate.to_owned());
        }
    }
    if macos_matches.len() == 1 {
        Some(macos_matches.swap_remove(0))
    } else if macos_matches.is_empty() && numeric_matches.len() == 1 {
        Some(numeric_matches.swap_remove(0))
    } else {
        None
    }
}

fn resolve_focus_files_in_dir(
    dir: &Path,
    key: &str,
    allow_numeric_factory_migration: bool,
) -> Files {
    let reference = dir.join(format!("g3-{key}-focus.json"));
    let table = dir.join(format!("g3-{key}-height.cfg"));
    if !reference.exists()
        && dir.is_dir()
        && let Some(legacy_key) =
            find_unique_legacy_focus_key(dir, key, allow_numeric_factory_migration)
    {
        let legacy_ref = dir.join(format!("g3-{legacy_key}-focus.json"));
        let legacy_table = dir.join(format!("g3-{legacy_key}-height.cfg"));
        let table_ok = if legacy_table.exists() {
            safe_migrate_file(&legacy_table, &table)
        } else {
            Ok(())
        };
        match table_ok.and_then(|()| safe_migrate_file(&legacy_ref, &reference)) {
            Ok(()) => {
                tracing::info!(
                    from = %legacy_key,
                    to = %key,
                    "Migrated legacy BSL autofocus reference files to canonical camera key",
                );
            }
            Err(err) => {
                tracing::warn!(
                    from = %legacy_key,
                    to = %key,
                    error = %err,
                    "Failed to migrate legacy BSL autofocus reference files",
                );
            }
        }
    }
    Files { reference, table }
}

fn files(profile: &MachineProfile) -> ServiceResult<Files> {
    let camera = profile.selected_camera_id.as_deref().unwrap_or("");
    let key = focus_key(camera)
        .ok_or_else(|| ServiceError::invalid_state("Select the laser's own camera first."))?;
    let dir = crate::persist::config_dir()
        .ok_or_else(|| ServiceError::invalid_state("Missing configuration directory."))?
        .join("camera-calibrations")
        .join(profile.id.to_string());
    let is_factory_camera = profile.selected_camera_name.as_deref() == Some(FACTORY_CAMERA);
    Ok(resolve_focus_files_in_dir(&dir, &key, is_factory_camera))
}

/// Snapshot before scheduling a blocking camera operation. A stop, reconnect,
/// or profile change invalidates it even while it is waiting to start.
pub struct FocusRequest {
    generation: u64,
    epoch: u64,
    profile: MachineProfile,
}

impl FocusRequest {
    pub fn capture(ctx: &ServiceContext) -> ServiceResult<Self> {
        Self::capture_with_reconcile(ctx, |ctx| {
            let _ = crate::ops::camera::reconcile_active_profile_camera(ctx);
        })
    }

    fn capture_with_reconcile(
        ctx: &ServiceContext,
        reconcile: impl FnOnce(&ServiceContext),
    ) -> ServiceResult<Self> {
        let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
        let epoch = ctx.session_epoch.load(Ordering::Acquire);
        reconcile(ctx);
        if ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
        {
            return Err(ServiceError::invalid_state(STOPPED));
        }
        Ok(Self {
            generation,
            epoch,
            profile: active_profile(ctx)?,
        })
    }
}

fn setup(ctx: &ServiceContext, source: &str, profile: MachineProfile) -> ServiceResult<Setup> {
    let FocusMethod::SavedCameraHeight {
        axis,
        half_mm_pulses: half_mm,
        tolerance_mm,
    } = FocusMethod::for_profile(&profile)
    else {
        return Err(ServiceError::invalid_state(
            "Select a flat galvo profile with a calibrated lift.",
        ));
    };
    if !profile
        .galvo
        .as_ref()
        .is_some_and(|g| g.sources.iter().any(|s| s.id == source))
    {
        return Err(ServiceError::invalid_state(
            "Select a focus source on this laser.",
        ));
    }
    let files = files(&profile)?;
    let camera = profile.selected_camera_id.clone().unwrap_or_default();
    // Where the window takes the image, check here that it is the camera the
    // height table belongs to. Elsewhere the capture itself checks.
    let window_camera = cfg!(target_os = "macos");
    if window_camera
        && crate::ops::camera::ensure_device(ctx, &camera)?.display_name != FACTORY_CAMERA
    {
        return Err(ServiceError::invalid_state(
            "Select the laser's factory camera to measure focus.",
        ));
    }
    Ok(Setup {
        profile,
        tolerance_mm,
        axis,
        half_mm,
        camera,
        #[cfg(not(windows))]
        window_camera,
        files,
    })
}

/// A height table that reads as one, as text.
fn checked_table(bytes: Vec<u8>) -> ServiceResult<String> {
    let table = String::from_utf8(bytes).map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    bsl_height::check_table(&table).map_err(ServiceError::invalid_input)?;
    Ok(table)
}

#[derive(PartialEq, Debug)]
enum ControllerMatch {
    Same,
    Confirm,
    Different,
}

impl Calibration {
    fn controller(&self, port: &str, fingerprint: &str) -> ControllerMatch {
        if self.controller_port.trim().is_empty()
            || port.trim().is_empty()
            || fingerprint.is_empty()
        {
            return ControllerMatch::Different;
        }
        if let Some(saved) = &self.controller_fingerprint {
            if saved == fingerprint {
                return ControllerMatch::Same;
            }
            // Only a port-derived identity can be rebound by the owner.
            if *saved
                != format!(
                    "{:x}",
                    Sha256::digest(format!("usb port {}", self.controller_port))
                )
            {
                return ControllerMatch::Different;
            }
        }
        if self.controller_port == port && self.controller_fingerprint.is_none() {
            ControllerMatch::Same
        } else {
            ControllerMatch::Confirm
        }
    }
}

fn require_single_controller(port: &str) -> ServiceResult<()> {
    let boards = beambench_galvo::usb_identity::list_galvo_usb_identities()
        .map_err(ServiceError::machine)?;
    single_controller(port, &boards)
}

fn single_controller(
    port: &str,
    boards: &[beambench_galvo::usb_identity::GalvoUsbIdentity],
) -> ServiceResult<()> {
    let mut bsl = boards.iter().filter(|board| board.is_bsl_board());
    if bsl.next().is_some_and(|board| board.port_path() == port) && bsl.next().is_none() {
        Ok(())
    } else {
        Err(ServiceError::invalid_state(
            "Connect only the selected laser to verify focus.",
        ))
    }
}

#[cfg(windows)]
type FrameReply = (
    PilotFrame,
    mpsc::SyncSender<Result<image::RgbImage, String>>,
);
#[derive(Clone, Copy)]
enum PilotFrame {
    Normal,
    RedOnly,
    Both,
}

// This worker never owns the laser. The run drops the only request sender
// on exit, including cancellation. No unsolicited frame is ever queued.
#[cfg(windows)]
fn focus_worker(id: String, paired: bool) -> mpsc::Sender<FrameReply> {
    let (requests, rx) = mpsc::channel::<FrameReply>();
    std::thread::spawn(move || {
        let Ok(first) = rx.recv() else { return };
        let mut camera = match beambench_camera::FocusCamera::open(&id) {
            Ok(camera) => camera,
            Err(error) => {
                let _ = first.1.send(Err(error));
                return;
            }
        };
        let mut reply = first;
        loop {
            let frame = match (paired, reply.0) {
                (false, PilotFrame::Normal) => camera.read_after_settle(),
                (true, PilotFrame::RedOnly | PilotFrame::Both) => camera
                    .set_pilot_exposure(matches!(reply.0, PilotFrame::RedOnly))
                    .and_then(|_| camera.read_after_settle()),
                _ => Err("Unexpected focus camera mode.".into()),
            };
            let failed = frame.is_err();
            if reply.1.send(frame).is_err() || failed {
                return;
            }
            // Keep draining frames while the lift moves. A request starts
            // a new settling interval, never reusing the last frame.
            loop {
                match rx.try_recv() {
                    Ok(next) => {
                        reply = next;
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => return,
                    Err(mpsc::TryRecvError::Empty) => {
                        if let Err(error) = camera.discard() {
                            if let Ok(next) = rx.recv() {
                                let _ = next.1.send(Err(error));
                            }
                            return;
                        }
                    }
                }
            }
        }
    });
    requests
}

/// The idle laser, held for one focus run. Stop and disconnect end the run.
struct Run<'a> {
    cover: beambench_galvo::bsl::cover::DoorInput,
    ctx: &'a ServiceContext,
    setup: &'a Setup,
    port: String,
    generation: u64,
    epoch: u64,
    requests: mpsc::Receiver<()>,
    stopped: Cell<bool>,
    #[cfg(windows)]
    camera_worker: std::cell::OnceCell<mpsc::Sender<FrameReply>>,
    /// Dropping this gives the laser back.
    _release: mpsc::Sender<()>,
}

impl<'a> Run<'a> {
    /// Take the connected laser while it is idle. Check the actual controller
    /// before any centering or lift movement.
    fn claim(
        ctx: &'a ServiceContext,
        setup: &'a Setup,
        plan: Option<&FocusPlan>,
        generation: u64,
        epoch: u64,
    ) -> ServiceResult<Self> {
        let grids = super::centering_grids(&setup.profile)?;
        let grid = grids.framing()?;
        let busy = || ServiceError::busy("The laser must be idle to measure focus.");
        let job = ctx.job.try_lock().map_err(|_| busy())?;
        if job.is_some()
            || ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
            || active_profile(ctx)? != setup.profile
        {
            return Err(ServiceError::invalid_state(STOPPED));
        }
        let (cancel, requests) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let mut guard = ctx
            .session
            .try_lock()
            .map_err(|_| ServiceError::busy("The laser is busy."))?;
        let Some(MachineSessionHandle::Bsl(board)) = guard.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Connect the laser before measuring focus.",
            ));
        };
        board.reap_wait();
        if board.wait.is_none() && board.state().0 != SessionState::Ready {
            // A run that just ended leaves the board state unread until the next poll.
            board.poll().map_err(ServiceError::machine)?;
        }
        if board.state().0 != SessionState::Ready
            || board.marking_started
            || board.wait.is_some()
            || !board.lens_maps
            || board.other_machine
        {
            return Err(ServiceError::invalid_state(
                "The laser must be ready and idle to measure focus.",
            ));
        }
        let (_, cover) = board.cover_preflight(&setup.profile)?;
        if let Some(PlanOrigin::Saved(saved)) = plan.map(|p| &p.origin) {
            if saved.controller(&board.port_path, cover.controller_fingerprint())
                != ControllerMatch::Same
            {
                return Err(ServiceError::invalid_state(
                    "The saved focus position is not linked to this controller. Check the Focus card.",
                ));
            }
            if saved.controller_port != board.port_path {
                require_single_controller(&board.port_path)?;
            }
        }
        board.board = None;
        board.cover_trial = None;
        board.previous_inputs = None;
        board.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: None,
            busy: Arc::new(AtomicBool::new(true)),
            paused: Arc::default(),
            returning_lift: Arc::default(),
            leave_lift: Arc::default(),
        });
        let run = Self {
            cover,
            ctx,
            epoch,
            setup,
            port: board.port_path.clone(),
            generation,
            requests,
            stopped: Cell::new(false),
            #[cfg(windows)]
            camera_worker: std::cell::OnceCell::new(),
            _release: release,
        };
        // Reserve the same controller through centering, capture and any lift
        // adjustments. Stop must still be able to signal the reservation.
        drop(guard);
        drop(job);
        if let Some(FocusPlan {
            table,
            target,
            origin: PlanOrigin::Imported(kind),
            ..
        }) = plan
        {
            // Reserve this connection before reading. Stop and profile changes
            // during verification must abort before even centering the mirrors.
            run.check().map_err(ServiceError::machine)?;
            require_single_controller(&run.port)?;
            let files = beambench_galvo::bsl::native::read_focus_files(&run.port, &run.cover)
                .map_err(ServiceError::machine)?;
            verify_factory_files(&files, table, *target, *kind)
                .map_err(ServiceError::invalid_state)?;
        }
        run.prepare(|run| {
            sdk::center_mirrors_at(&run.port, grid, &run.cover, &|| run.cancelled()).map(|_| ())
        })
    }

    /// Return the reservation to the measurement loop only after a successful
    /// center command and a second check for Stop, disconnect or profile edits.
    fn prepare(self, center: impl FnOnce(&Self) -> Result<(), String>) -> ServiceResult<Self> {
        self.check().map_err(ServiceError::machine)?;
        center(&self).map_err(ServiceError::machine)?;
        self.check().map_err(ServiceError::machine)?;
        Ok(self)
    }

    fn cancelled(&self) -> bool {
        if !matches!(self.requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            self.stopped.set(true);
        }
        self.stopped.get()
            || self.ctx.emergency_stop_generation.load(Ordering::Acquire) != self.generation
            || self.ctx.session_epoch.load(Ordering::Acquire) != self.epoch
            || self.ctx.shutting_down.load(Ordering::Acquire)
    }

    fn check(&self) -> Result<(), String> {
        if self.cancelled() {
            return Err(STOPPED.into());
        }
        let profile = &self.setup.profile;
        let current = active_profile(self.ctx).map_err(String::from)?;
        if current.id != profile.id
            || current.firmware_type != profile.firmware_type
            || current.selected_camera_id != profile.selected_camera_id
            || current.galvo != profile.galvo
            || current.rotary_enabled
        {
            return Err("The galvo profile changed during the focus measurement.".into());
        }
        Ok(())
    }

    fn sample_axes(&self) -> Result<[u32; 2], String> {
        let reading = sdk::read_axis_counters(Some(&self.port), Some(self.setup.axis))?;
        if reading.axes.iter().any(|a| !a.stopped) {
            return Err("Axis movement during focus measurement.".into());
        }
        Ok([reading.axes[0].position_word, reading.axes[1].position_word])
    }

    fn prepare_pair(&self) -> ServiceResult<()> {
        #[cfg(windows)]
        {
            self.camera_worker
                .get_or_init(|| focus_worker(self.setup.camera.clone(), true));
            self.still_frame(PilotFrame::Both)
                .map_err(ServiceError::machine)?;
        }
        Ok(())
    }

    fn pilot_pair(
        &self,
        table: &str,
        expected: Option<[u32; 2]>,
        background: &mut Option<PilotBackground>,
        trace: &FocusTrace,
        started: Instant,
    ) -> Result<(bsl_height::spot::FocusSpot, image::RgbImage, [u32; 2]), String> {
        let axis = usize::from(self.setup.axis);
        self.check()?;
        let start = self.sample_axes()?;
        if expected.is_some_and(|prev| prev != start) {
            return Err("Position changed between pilot pairs.".into());
        }
        let initial = sdk::read_idle_ports_at(&self.port)?.output_mask;
        if initial & 1 == 0 {
            return Err("Blue pilot not active before focus capture.".into());
        }
        let reuse = background.as_ref().is_some_and(|(axes, mask, when, n, _)| {
            *axes == start && *mask == initial && when.elapsed() < Duration::from_secs(4) && *n < 5
        });
        if !reuse {
            let capture = (|| -> Result<_, String> {
                let low = sdk::set_focus_pilot_at(&self.port, &self.cover, false)?;
                trace.add(json!({"event":"pilot_off","outputs":low,"counter":start[axis]}));

                let image = self.still_frame(PilotFrame::RedOnly)?;
                let held = sdk::read_idle_ports_at(&self.port)?.output_mask;
                trace.add(
                    json!({"event":"red_frame","outputs":held,"ms":started.elapsed().as_millis()}),
                );
                if held != low {
                    return Err("Pilot output changed before camera readout.".into());
                }
                Ok(image)
            })();
            // Put the observed pilot back even after a camera error. Never
            // restore a different controller, a busy board or other bits.
            let restored = sdk::set_focus_pilot_at(&self.port, &self.cover, true)?;
            trace.add(json!({"event":"pilot_restored","outputs":restored}));
            if restored != initial {
                return Err("Outputs changed during pilot capture.".into());
            }
            let (off, a) = capture?;
            *background = Some((a, initial, Instant::now(), 0, off));
        }
        let (a, _, _, uses, off) = background.as_mut().ok_or("Missing red pilot frame")?;
        *uses += 1;
        let a = *a;
        if reuse {
            trace.add(
                json!({"event":"repeat_blue","counter":a[axis],"ms":started.elapsed().as_millis()}),
            );
        }
        self.check()?;

        let (on, b) = self.still_frame(PilotFrame::Both)?;
        if start != a || a != b || sdk::read_idle_ports_at(&self.port)?.output_mask != initial {
            return Err("Machine changed during pilot capture.".into());
        }
        let spot = bsl_height::difference::measure(table, off, &on)?;
        Ok((spot, on, a))
    }

    /// One fresh image, with the lift at the same rest position before and
    /// after it. Returns that position too.
    fn still_frame(&self, _kind: PilotFrame) -> Result<(image::RgbImage, [u32; 2]), String> {
        self.check()?;
        let before = self
            .sample_axes()
            .map_err(|e| format!("Reading axes before the focus image: {e}"))?;
        #[cfg(windows)]
        let frame = {
            let worker = self
                .camera_worker
                .get_or_init(|| focus_worker(self.setup.camera.clone(), false));
            let (tx, rx) = mpsc::sync_channel(1);
            worker
                .send((_kind, tx))
                .map_err(|_| "Focus camera stopped responding.")?;
            await_frame(&rx, &|| self.cancelled())?
        };
        #[cfg(not(windows))]
        let frame = fresh_frame(
            self.ctx,
            &self.setup.camera,
            self.setup.window_camera,
            &|| self.cancelled(),
        )?;
        self.check()?;
        if self
            .sample_axes()
            .map_err(|e| format!("Checking the axes after the focus image: {e}"))?
            != before
        {
            return Err("The lift moved while capturing the focus image.".into());
        }
        Ok((frame, before))
    }
}

// Cache only the red background at one unchanged position, for at most
// five fresh combined frames. Calibration always captures independent pairs.
type PilotBackground = ([u32; 2], u32, Instant, u8, image::RgbImage);

fn max_lift_step_mm(half_mm: i32) -> f64 {
    (f64::from(LARGEST_LIFT_STEP) / (2. * f64::from(half_mm.unsigned_abs()))).min(2.)
}

fn lift_pulses(half_mm: i32, delta_mm: f64) -> Result<i32, String> {
    let pulses = (delta_mm * 2. * f64::from(half_mm)).round() as i32;
    if !(SMALLEST_LIFT_MOVE..=LARGEST_LIFT_STEP).contains(&pulses.unsigned_abs()) {
        return Err("The focus correction is outside the lift's supported step range.".into());
    }
    Ok(pulses)
}

fn supports_paired_focus(profile: &MachineProfile, source: &str) -> bool {
    profile.focus_step_pulses_per_mm().is_some()
        && profile.galvo.as_ref().is_some_and(|g| {
            !g.cover_check_disabled
                && g.sources.iter().any(|s| {
                    s.id == source && s.kind == beambench_core::galvo::GalvoSourceKind::Fiber
                })
        })
}

fn paired_backend(setup: &Setup, source: &str) -> ServiceResult<&'static str> {
    if !supports_paired_focus(&setup.profile, source) {
        return Err(ServiceError::invalid_state(
            "Paired focus requires the calibrated G3 fiber profile with the cover check enabled.",
        ));
    }
    match std::env::consts::OS {
        "windows" => Ok("windows-mf-v1"),
        "macos" => Ok("macos-window-v1"),
        _ => Err(ServiceError::invalid_state(
            "Paired focus is unavailable on this platform.",
        )),
    }
}

const NOTHING_SAVED: &str = "No focus position is saved for this laser yet. Focus it once, then use Save focus position on the Focus card.";

// Collect opt-in numeric diagnostics in memory so
// disk access never intervenes between a motion check and its command.
#[derive(Default)]
struct FocusTrace {
    events: std::cell::RefCell<Vec<serde_json::Value>>,
}

impl FocusTrace {
    fn add(&self, event: serde_json::Value) {
        self.events.borrow_mut().push(event);
    }

    fn write(&self, dir: &Path) -> std::io::Result<()> {
        let dir = dir.join("focus-traces");
        std::fs::create_dir_all(&dir)?;
        let file = std::fs::File::create_new(dir.join(format!("{}.json", Uuid::new_v4())))?;
        serde_json::to_writer_pretty(file, &*self.events.borrow())?;
        Ok(())
    }
}

const IMPORT_AGAIN: &str = "Focus settings are missing or do not match this laser. Use Set up galvo laser → Read from the laser and apply the settings.";

fn factory_mode(profile: &MachineProfile) -> bool {
    cfg!(any(windows, target_os = "macos"))
        && profile.galvo.as_ref().is_some_and(|g| {
            !g.other_bsl_machine && (g.g3_import.is_some() || g.g3_focus_distance.is_some())
        })
}

fn factory_source(profile: &MachineProfile, source: &str) -> Option<GalvoSourceKind> {
    profile.focus_step_pulses_per_mm()?;
    let g = profile.galvo.as_ref()?;
    if g.cover_check_disabled || source.is_empty() {
        return None;
    }
    let mut matches = g.sources.iter().filter(|s| s.id == source);
    let kind = matches.next()?.kind;
    (matches.next().is_none() && matches!(kind, GalvoSourceKind::Fiber | GalvoSourceKind::Diode))
        .then_some(kind)
}

/// Verify both files from this connection before using any imported target.
/// A distinct secondary value has no verified mapping to a diode source yet.
fn verify_factory_files(
    files: &[beambench_galvo::bsl::board_files::BoardFile],
    table: &str,
    target: f64,
    kind: GalvoSourceKind,
) -> Result<(), &'static str> {
    let read = |name| {
        files
            .iter()
            .find(|f| f.path == name)
            .map(|f| f.bytes.as_slice())
            .ok_or(IMPORT_AGAIN)
    };
    if read("ccd/calib1/hcalib.cfg")? != table.as_bytes() {
        return Err(IMPORT_AGAIN);
    }
    let params = beambench_galvo::bsl::settings_file::decode_settings(read("config/uiparam.cfg")?)
        .map_err(|_| IMPORT_AGAIN)?;
    if params.get("fBestFocalDistance").and_then(|v| v.as_f64()) != Some(target) {
        return Err(IMPORT_AGAIN);
    }
    if kind == GalvoSourceKind::Diode
        && let Some(other) = params.get("fBestFocalDistance_B")
        && !other.as_f64().is_some_and(|mm| mm == 0. || mm == target)
    {
        return Err(
            "This controller reports a separate focus setting. Verify diode focus manually.",
        );
    }
    Ok(())
}

/// Match the numeric setting to its own strictly monotonic camera table.
/// The distance is a target for feedback, never an absolute lift command.
fn imported_target(profile: &MachineProfile, bytes: &[u8]) -> Option<(f64, f64)> {
    let distance = profile.galvo.as_ref()?.g3_focus_distance.as_ref()?;
    let mm = distance.mm;
    if !mm.is_finite()
        || mm <= 0.
        || distance.table_sha256 != format!("{:x}", Sha256::digest(bytes))
    {
        return None;
    }
    let table = std::str::from_utf8(bytes).ok()?;
    bsl_height::check_table(table).ok()?;
    let points = bsl_height::parse_points(table).ok()?;
    let window = points
        .windows(2)
        .find(|w| (w[0][2].min(w[1][2])..=w[0][2].max(w[1][2])).contains(&mm))?;
    let [a, b] = [window[0], window[1]];
    let fraction = (mm - a[2]) / (b[2] - a[2]);
    let row = a[1] + fraction * (b[1] - a[1]);
    row.is_finite().then_some((mm, row))
}

fn factory_status(profile: &MachineProfile, bytes: Option<&[u8]>) -> FocusReferenceStatus {
    let mut status = reference_status(profile, bytes, None);
    let sources = profile
        .galvo
        .iter()
        .flat_map(|g| &g.sources)
        .filter(|s| {
            status.imported_distance_mm.is_some() && factory_source(profile, &s.id).is_some()
        })
        .map(|s| s.id.clone())
        .collect();
    status.factory_sources = Some(sources);
    status
}

struct FocusPlan {
    table: String,
    target: f64,
    row: f64,
    origin: PlanOrigin,
}

enum PlanOrigin {
    Imported(GalvoSourceKind),
    Saved(Calibration),
}

fn focus_plan(
    setup: &Setup,
    source: &str,
    setup_table: Option<PathBuf>,
) -> ServiceResult<FocusPlan> {
    if factory_mode(&setup.profile) {
        let kind = factory_source(&setup.profile, source).ok_or_else(|| ServiceError::invalid_state(
            "Factory autofocus requires a calibrated G3 lift, a fiber or diode source and the door check enabled.",
        ))?;
        // Never let an old saved camera table shadow a newer import.
        let bytes = setup_table
            .and_then(|p| std::fs::read(p).ok())
            .ok_or_else(|| ServiceError::invalid_state(IMPORT_AGAIN))?;
        let (target, row) = imported_target(&setup.profile, &bytes)
            .ok_or_else(|| ServiceError::invalid_state(IMPORT_AGAIN))?;
        return Ok(FocusPlan {
            table: checked_table(bytes)?,
            target,
            row,
            origin: PlanOrigin::Imported(kind),
        });
    }
    let read_error = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => ServiceError::invalid_state(NOTHING_SAVED),
        _ => ServiceError::invalid_state(format!(
            "Cannot load this laser's saved focus position: {e}"
        )),
    };
    let config: Calibration =
        serde_json::from_slice(&std::fs::read(&setup.files.reference).map_err(read_error)?)
            .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    let bytes = read_height_table(setup_table, &setup.files).map_err(read_error)?;
    if format!("{:x}", Sha256::digest(&bytes)) != config.table_sha256 {
        return Err(ServiceError::invalid_state(
            "The height table differs from its focus reference.",
        ));
    }
    let table = checked_table(bytes)?;
    let compact = config.compact_pilots.get(source);
    let spot_row = config.source_rows_px.get(source);
    // With only the overlapping pilots saved, their own row is the target.
    let row = spot_row
        .copied()
        .or(compact.map(|reference| reference.row_px))
        .ok_or_else(|| {
            ServiceError::invalid_state(
                "No focus position is saved for this source. Focus it once, then use Save focus position on the Focus card.",
            )
        })?;
    if let Some(backend) = config.paired_sources.get(source)
        && (backend != paired_backend(setup, source)? || compact.is_some() || spot_row.is_none())
    {
        return Err(ServiceError::invalid_state(
            "Save paired focus again on this computer at a verified focus position.",
        ));
    }
    let target = bsl_height::lookup_height(&table, row).map_err(ServiceError::invalid_input)?;
    Ok(FocusPlan {
        table,
        target,
        row,
        origin: PlanOrigin::Saved(config),
    })
}

pub fn autofocus_bsl(
    ctx: &ServiceContext,
    source: &str,
    request: FocusRequest,
) -> ServiceResult<FocusResult> {
    let FocusRequest {
        generation,
        epoch,
        profile,
    } = request;
    let setup = setup(ctx, source, profile)?;
    let plan = focus_plan(
        &setup,
        source,
        crate::ops::bsl_setup::height_table_path(setup.profile.id).ok(),
    )?;
    if matches!(plan.origin, PlanOrigin::Imported(_)) {
        require_factory_camera(ctx, &setup.profile)?;
    }
    let run = Run::claim(ctx, &setup, Some(&plan), generation, epoch)?;
    let FocusPlan {
        table,
        target,
        row,
        origin,
    } = plan;
    let saved = match &origin {
        PlanOrigin::Imported(_) => None,
        PlanOrigin::Saved(c) => Some(c),
    };
    let paired = saved.is_none_or(|c| c.paired_sources.contains_key(source));
    let compact = saved.and_then(|c| c.compact_pilots.get(source));
    let spot_row = saved.and_then(|c| c.source_rows_px.get(source));
    if paired {
        run.prepare_pair()?;
    }
    let sampled = Cell::new(None);
    let compact_locked = Cell::new(false);
    let trace = FocusTrace::default();
    let started = Instant::now();
    let axis = usize::from(setup.axis);
    trace.add(json!({"event":"start","axis":axis,"target_mm":target,
        "reference_row":row,"signed_half_mm_pulses":setup.half_mm,"tolerance_mm":setup.tolerance_mm}));
    let mut last_frame = None;
    let mut background = None;
    let measure = || {
        if paired {
            let (spot, on, a) =
                run.pilot_pair(&table, sampled.get(), &mut background, &trace, started)?;
            let height = spot.calibration.table_height_mm;
            trace.add(json!({"event":"sample","ms":started.elapsed().as_millis(),"counter":a[axis],"absolute_blue_x":spot.image_x_px,"absolute_blue_row":spot.image_row_px,"height_mm":height,"error_mm":target-height}));
            sampled.set(Some(a));
            last_frame = Some(on);
            return Ok(height);
        }
        let (frame, axes, (blue, pair)) = stationary_sample(&table, sampled.get(), || {
            let (frame, counters) = run.still_frame(PilotFrame::Normal)?;
            trace.add(json!({"event":"frame","ms":started.elapsed().as_millis(),
                    "counter":counters[axis]}));
            Ok((frame, counters))
        })?;
        let height = match (compact, pair) {
            (Some(reference), Some(_)) => {
                // This centroid has its own saved row and color direction.
                // Never interpret it as the isolated blue spot's height.
                let error = reference
                    .height_error(&table, &frame)?
                    .ok_or("The focus spots do not match the saved camera reference.")?;
                if sampled.get().is_some() && !compact_locked.get() {
                    return Err("The focus spot changed between pictures.".into());
                }
                compact_locked.set(true);
                target - error
            }
            _ if compact_locked.get() || spot_row.is_none() => {
                return Err(
                    "Lost the calibrated red and blue focus spots on the workpiece.".into(),
                );
            }
            _ => bsl_height::lookup_height(&table, blue.ok_or(bsl_height::spot::NO_SPOT)?)?,
        };
        trace.add(json!({"event":"sample","ms":started.elapsed().as_millis(),
            "counter":axes[axis],"blue_row":blue,"pair_row":pair.map(|p| p.row_px),
            "using_pair":compact_locked.get(),"height_mm":height,"error_mm":target-height}));
        sampled.set(Some(axes));
        last_frame = Some(frame);
        Ok(height)
    };
    let adjust = |delta: f64| {
        run.check()?;
        if sampled.take() != Some(run.sample_axes()?) {
            return Err("The lift changed after the focus measurement.".into());
        }
        let signed = if saved.is_none_or(|c| c.height_increases_up) {
            delta
        } else {
            -delta
        };
        let pulses = lift_pulses(setup.half_mm, signed)?;
        trace.add(json!({"event":"request","ms":started.elapsed().as_millis(),
            "delta_mm":delta,"pulses":pulses}));
        let confirmed = sdk::step_lift_at(&run.port, setup.axis, pulses, &run.cover, &|| {
            run.cancelled()
        })
        .map_err(|e| format!("Focus lift step ({pulses} pulses): {e}"))?;
        trace.add(
            json!({"event":"confirmation","ms":started.elapsed().as_millis(),
            "counter":confirmed.axes[axis].position_word}),
        );
        // Require the next stationary capture to agree with the actual
        // completion readback, including on the first frame after motion.
        sampled.set(Some([
            confirmed.axes[0].position_word,
            confirmed.axes[1].position_word,
        ]));
        Ok(())
    };
    let max_step_mm = max_lift_step_mm(setup.half_mm);
    let outcome = if paired {
        crate::focus::converge_mode(
            true,
            setup.tolerance_mm,
            target,
            max_step_mm,
            measure,
            adjust,
        )
    } else {
        converge(setup.tolerance_mm, target, max_step_mm, measure, adjust)
    };
    if let Err(reason) = &outcome {
        trace.add(json!({"event":"error","reason":reason}));
    }
    trace.add(json!({"event":"finish","ms":started.elapsed().as_millis(),
        "converged":outcome.is_ok(),"residual_mm":outcome.as_ref().ok().map(|h| h.residual_mm)}));
    if std::env::var_os("BEAMBENCH_FOCUS_TRACE").is_some()
        && let Some(dir) = crate::persist::data_dir()
        && let Err(err) = trace.write(&dir)
    {
        eprintln!("Failed to write the local focus trace: {err}");
    }
    let height = outcome.map_err(ServiceError::machine)?;
    let mut report = FocusResult {
        moves: height.moves,
        travel_mm: height.travel_mm,
        residual_mm: height.residual_mm,
        pilot_check: PilotCheck::Unconfirmed,
    };
    if let Some(frame) = last_frame {
        let reference_row = if compact_locked.get() {
            compact.map_or(row, |p| p.row_px)
        } else {
            row
        };
        report.pilot_check = check_pilots(&table, &frame, reference_row);
    }
    run.check().map_err(ServiceError::machine)?;
    Ok(report)
}

/// The height table of the active laser: the one already beside its focus
/// reference, else the one setup imported.
fn read_height_table(setup_table: Option<PathBuf>, files: &Files) -> std::io::Result<Vec<u8>> {
    match std::fs::read(&files.table) {
        Ok(bytes) => Ok(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => match setup_table {
            Some(path) => std::fs::read(path),
            None => Err(err),
        },
        Err(err) => Err(err),
    }
}

fn height_table(setup_table: Option<PathBuf>, files: &Files) -> Option<Vec<u8>> {
    read_height_table(setup_table, files).ok()
}

/// Describe saved references separately from the machine’s imported target.
fn reference_status(
    profile: &MachineProfile,
    table: Option<&[u8]>,
    saved: Option<&Calibration>,
) -> FocusReferenceStatus {
    let mut status = FocusReferenceStatus {
        height_table: table.is_some(),
        sources: saved.map(Calibration::sources).unwrap_or_default(),
        imported_distance_mm: None,
        factory_sources: None,
        saved_heights_mm: BTreeMap::new(),
        confirm_controller: None,
        controller_mismatch: false,
    };
    if let Some(bytes) = table
        && let Some((distance, _)) = imported_target(profile, bytes)
        && let Ok(text) = std::str::from_utf8(bytes)
    {
        status.imported_distance_mm = Some(distance);
        if let Some(calibration) = saved {
            for source in &status.sources {
                if let Some(row) = calibration
                    .source_rows_px
                    .get(source)
                    .copied()
                    .or_else(|| calibration.compact_pilots.get(source).map(|p| p.row_px))
                    && let Ok(height) = bsl_height::lookup_height(text, row)
                {
                    status.saved_heights_mm.insert(source.clone(), height);
                }
            }
        }
    }
    status
}

/// Available factory targets or saved camera references for the active laser.
pub fn bsl_focus_reference(ctx: &ServiceContext) -> ServiceResult<FocusReferenceStatus> {
    let _ = crate::ops::camera::reconcile_active_profile_camera(ctx);
    let profile = active_profile(ctx)?;
    if factory_mode(&profile) {
        let table = crate::ops::bsl_setup::height_table_path(profile.id)
            .ok()
            .and_then(|p| std::fs::read(p).ok());
        return Ok(factory_status(&profile, table.as_deref()));
    }
    let files = files(&profile)?;
    let table = height_table(
        crate::ops::bsl_setup::height_table_path(profile.id).ok(),
        &files,
    );
    let saved = table.as_ref().and_then(|bytes| {
        let saved: Calibration =
            serde_json::from_slice(&std::fs::read(&files.reference).ok()?).ok()?;
        (saved.table_sha256 == format!("{:x}", Sha256::digest(bytes))).then_some(saved)
    });
    let mut status = reference_status(&profile, table.as_deref(), saved.as_ref());
    if let Some(saved) = saved
        && !status.sources.is_empty()
        && let Some(MachineSessionHandle::Bsl(board)) = ctx
            .session
            .lock()
            .map_err(|_| ServiceError::busy("Laser busy."))?
            .as_ref()
        && let Some(connection) = &board.connection
    {
        let fingerprint = connection.controller_fingerprint();
        match saved.controller(&board.port_path, fingerprint) {
            ControllerMatch::Same => {}
            ControllerMatch::Different => status.controller_mismatch = true,
            ControllerMatch::Confirm => {
                status.confirm_controller = Some(confirmation_key(
                    &profile,
                    ctx.session_epoch.load(Ordering::Acquire),
                    &board.port_path,
                    fingerprint,
                    &saved,
                )?);
            }
        }
    }
    Ok(status)
}

/// Bind the user's confirmation to what the Focus card actually showed.
fn confirmation_key(
    profile: &MachineProfile,
    epoch: u64,
    port: &str,
    fingerprint: &str,
    saved: &Calibration,
) -> ServiceResult<String> {
    let bytes = serde_json::to_vec(&(
        profile.id,
        &profile.selected_camera_id,
        epoch,
        port,
        fingerprint,
        saved,
    ))
    .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn require_factory_camera(ctx: &ServiceContext, profile: &MachineProfile) -> ServiceResult<()> {
    let devices = crate::ops::camera::current_devices(ctx)?;
    let mut factory = devices
        .iter()
        .filter(|d| d.available && d.display_name == FACTORY_CAMERA);
    if !factory
        .next()
        .is_some_and(|d| Some(&d.camera_id) == profile.selected_camera_id.as_ref())
        || factory.next().is_some()
    {
        return Err(ServiceError::invalid_state(
            "Connect only the original laser's factory camera.",
        ));
    }
    Ok(())
}

/// Reconnect a port-only reference. This changes metadata only, never
/// centering the mirrors, acquiring frames or issuing a lift command.
pub fn confirm_bsl_focus_controller(
    ctx: &ServiceContext,
    key: &str,
) -> ServiceResult<FocusReferenceStatus> {
    let changed = || {
        ServiceError::invalid_state(
            "The laser or saved focus position changed. Reopen the Focus card.",
        )
    };
    let profile = active_profile(ctx)?;
    require_factory_camera(ctx, &profile)?;
    let files = files(&profile)?;
    let boards = beambench_galvo::usb_identity::list_galvo_usb_identities()
        .map_err(ServiceError::machine)?;
    let job = ctx.job.try_lock().map_err(|_| changed())?;
    let guard = ctx.session.try_lock().map_err(|_| changed())?;
    let Some(MachineSessionHandle::Bsl(board)) = guard.as_ref() else {
        return Err(changed());
    };
    if job.is_some()
        || board.state().0 != SessionState::Ready
        || board.wait.is_some()
        || board.marking_started
        || board.other_machine
        || !board.lens_maps
        || profile != active_profile(ctx)?
    {
        return Err(changed());
    }
    let fingerprint = board
        .connection
        .as_ref()
        .ok_or_else(changed)?
        .controller_fingerprint();
    single_controller(&board.port_path, &boards)?;
    bind_confirmed_reference(
        &profile,
        &files,
        ctx.session_epoch.load(Ordering::Acquire),
        &board.port_path,
        fingerprint,
        key,
    )
}

fn bind_confirmed_reference(
    profile: &MachineProfile,
    files: &Files,
    epoch: u64,
    port: &str,
    fingerprint: &str,
    key: &str,
) -> ServiceResult<FocusReferenceStatus> {
    let changed =
        || ServiceError::invalid_state("The saved focus position changed. Reopen the Focus card.");
    let mut saved: Calibration =
        serde_json::from_slice(&std::fs::read(&files.reference).map_err(|_| changed())?)
            .map_err(|_| changed())?;
    let bytes = height_table(
        crate::ops::bsl_setup::height_table_path(profile.id).ok(),
        files,
    )
    .ok_or_else(changed)?;
    if saved.table_sha256 != format!("{:x}", Sha256::digest(&bytes))
        || saved.controller(port, fingerprint) != ControllerMatch::Confirm
        || confirmation_key(profile, epoch, port, fingerprint, &saved)? != key
    {
        return Err(changed());
    }
    let table = checked_table(bytes)?;
    port.clone_into(&mut saved.controller_port);
    saved.controller_fingerprint = Some(fingerprint.to_owned());
    let text =
        serde_json::to_string_pretty(&saved).map_err(|e| ServiceError::internal(e.to_string()))?;
    crate::persist::write_json_atomic(&files.reference, &text)
        .map_err(ServiceError::persistence)?;
    Ok(reference_status(
        profile,
        Some(table.as_bytes()),
        Some(&saved),
    ))
}

// A missed reflection can be transient. Permit one fresh exposure at
// unchanged axis counters. Never retry conflicting spots or hardware errors.
// This supplies only one reading to converge; its repeat checks still apply.
fn stationary_sample(
    table: &str,
    previous: Option<[u32; 2]>,
    mut capture: impl FnMut() -> Result<(image::RgbImage, [u32; 2]), String>,
) -> Result<(image::RgbImage, [u32; 2], FocusSample), String> {
    let (frame, axes) = capture()?;
    if previous.is_some_and(|before| before != axes) {
        return Err("The lift moved between focus readings.".into());
    }
    match focus_sample(table, &frame) {
        Ok(sample) => Ok((frame, axes, sample)),
        Err(e) if e == bsl_height::spot::NO_SPOT => {
            drop(frame);
            let (retry, after) = capture()?;
            if after != axes {
                return Err("The lift moved between focus readings.".into());
            }
            let sample = focus_sample(table, &retry)?;
            Ok((retry, after, sample))
        }
        Err(e) => Err(e),
    }
}

/// Read the same camera features for calibration and recall. A separate
/// red pointer is not a height reference. When both detectors succeed they
/// must describe the same spot, even if their centroids differ slightly.
fn focus_sample(table: &str, frame: &image::RgbImage) -> Result<FocusSample, String> {
    let row = bsl_height::spot::find_spot(table, frame)?.map(|spot| spot.image_row_px);
    let pair = bsl_height::compact::CompactReference::measure(table, frame)?;
    match (row, pair) {
        (None, None) => Err(bsl_height::spot::NO_SPOT.into()),
        (Some(y), Some(p)) if (y - p.row_px).abs() > 8. => {
            Err("The camera found conflicting focus spots on the calibrated path.".into())
        }
        sample => Ok(sample),
    }
}

/// What one image taken at focus shows: the plain blue spot's row, and the
/// overlapping pilots, whichever of the two the image has.
type FocusSample = (Option<f64>, Option<bsl_height::compact::CompactReference>);

/// One reference from several images of the same resting spot. A reading is
/// kept only if every image has it and the images agree.
fn agree(samples: &[FocusSample]) -> Result<FocusSample, String> {
    const MAX_SPREAD_PX: f64 = 1.0;
    let count = samples.len() as f64;
    let steady = |values: Vec<f64>| -> Result<f64, String> {
        let (lo, hi) = values
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(*v), hi.max(*v))
            });
        if hi - lo > MAX_SPREAD_PX {
            return Err(
                "The focus spot moved between pictures. Check that nothing is moving, then save again."
                    .into(),
            );
        }
        Ok(values.iter().sum::<f64>() / count)
    };
    let rows: Option<Vec<f64>> = samples.iter().map(|sample| sample.0).collect();
    let pilots: Option<Vec<_>> = samples.iter().map(|sample| sample.1).collect();
    let row = rows.map(steady).transpose()?;
    let pilots = pilots
        .map(|pilots| -> Result<_, String> {
            let mean = |pick: fn(&bsl_height::compact::CompactReference) -> f64| {
                steady(pilots.iter().map(pick).collect())
            };
            Ok(bsl_height::compact::CompactReference {
                row_px: mean(|p| p.row_px)?,
                blue_from_red_px: [
                    mean(|p| p.blue_from_red_px[0])?,
                    mean(|p| p.blue_from_red_px[1])?,
                ],
            })
        })
        .transpose()?;
    if row.is_none() && pilots.is_none() {
        return Err("The camera did not see the same focus spot in all three pictures. Check the workpiece and try again.".into());
    }
    Ok((row, pilots))
}

/// Put one source's new reference into the saved one. Other sources are kept
/// when they were measured against the same height table.
fn merged(
    saved: Option<Calibration>,
    port: &str,
    fingerprint: &str,
    table_sha256: String,
    source: &str,
    (row, pilots): FocusSample,
) -> Calibration {
    let mut calibration = saved
        .filter(|saved| {
            saved.table_sha256 == table_sha256
                && saved.controller(port, fingerprint) == ControllerMatch::Same
        })
        .unwrap_or(Calibration {
            controller_port: String::new(),
            controller_fingerprint: None,
            table_sha256,
            // Autofocus checks the direction with its first, small step.
            height_increases_up: true,
            source_rows_px: BTreeMap::new(),
            compact_pilots: BTreeMap::new(),
            paired_sources: BTreeMap::new(),
        });
    port.clone_into(&mut calibration.controller_port);
    calibration.controller_fingerprint = Some(fingerprint.to_owned());
    calibration.source_rows_px.remove(source);
    calibration.compact_pilots.remove(source);
    calibration.paired_sources.remove(source);
    if let Some(row) = row {
        calibration.source_rows_px.insert(source.to_owned(), row);
    }
    if let Some(pilots) = pilots {
        calibration.compact_pilots.insert(source.to_owned(), pilots);
    }
    calibration
}

/// Save where the focus spot is now as the focus position of `source`. The
/// lift does not move.
pub fn save_bsl_focus(
    paired: bool,
    ctx: &ServiceContext,
    source: &str,
    request: FocusRequest,
) -> ServiceResult<FocusReferenceStatus> {
    const IMAGES: usize = 3;
    let FocusRequest {
        generation,
        epoch,
        profile,
    } = request;
    let setup = setup(ctx, source, profile)?;
    let files = &setup.files;
    let setup_table = crate::ops::bsl_setup::height_table_path(setup.profile.id).ok();
    let bytes = height_table(setup_table, files).ok_or_else(|| {
        ServiceError::invalid_state(
            "Beam Bench has no height table for this laser yet. Run Set up galvo laser again to import it.",
        )
    })?;
    let table_sha256 = format!("{:x}", Sha256::digest(&bytes));
    let table = checked_table(bytes.clone())?;
    if factory_mode(&setup.profile) {
        return Err(ServiceError::invalid_state(
            "This G3 uses its imported focus distance. Use Autofocus instead.",
        ));
    }
    let backend = paired.then(|| paired_backend(&setup, source)).transpose()?;
    let run = Run::claim(ctx, &setup, None, generation, epoch)?;
    if paired {
        run.prepare_pair()?;
    }
    let mut samples = Vec::with_capacity(IMAGES);
    let mut rest = None;
    for _ in 0..IMAGES {
        if paired {
            let (spot, _, axes) = run
                .pilot_pair(
                    &table,
                    rest,
                    &mut None,
                    &FocusTrace::default(),
                    Instant::now(),
                )
                .map_err(ServiceError::machine)?;
            rest = Some(axes);
            samples.push((Some(spot.image_row_px), None));
            continue;
        }
        let (frame, axes) = run
            .still_frame(PilotFrame::Normal)
            .map_err(ServiceError::machine)?;
        if *rest.get_or_insert(axes) != axes {
            return Err(ServiceError::machine(
                "The lift moved while saving the focus position.",
            ));
        }
        samples.push(focus_sample(&table, &frame).map_err(ServiceError::machine)?);
    }
    let sample = agree(&samples).map_err(ServiceError::machine)?;
    run.check().map_err(ServiceError::machine)?;
    let saved = std::fs::read(&files.reference)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let mut calibration = merged(
        saved,
        &run.port,
        run.cover.controller_fingerprint(),
        table_sha256,
        source,
        sample,
    );
    if let Some(backend) = backend {
        calibration
            .paired_sources
            .insert(source.to_owned(), backend.to_owned());
    }
    let persistence = |e: std::io::Error| {
        ServiceError::persistence(format!("Saving the focus position failed: {e}"))
    };
    if let Some(dir) = files.reference.parent() {
        std::fs::create_dir_all(dir).map_err(persistence)?;
    }
    let text = serde_json::to_string_pretty(&calibration)
        .map_err(|e| ServiceError::internal(format!("Encoding the focus position: {e}")))?;
    // Replace each file in one step, so a failed write keeps the old one.
    let replace = |path: &std::path::Path, contents: &[u8]| {
        let staged = path.with_extension("tmp");
        std::fs::write(&staged, contents).and_then(|()| std::fs::rename(&staged, path))
    };
    if std::fs::read(&files.table).ok().as_deref() != Some(bytes.as_slice()) {
        replace(&files.table, &bytes).map_err(persistence)?;
    }
    run.check().map_err(ServiceError::machine)?;
    replace(&files.reference, text.as_bytes()).map_err(persistence)?;
    Ok(reference_status(
        &setup.profile,
        Some(table.as_bytes()),
        Some(&calibration),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_paired_saved_method_is_per_source_and_replaced_with_ordinary_save() {
        let mut saved = merged(
            None,
            "port",
            "id",
            "table".into(),
            "fiber",
            (Some(900.), None),
        );
        saved
            .paired_sources
            .insert("fiber".into(), "macos-window-v1".into());
        let mut json = serde_json::to_value(&saved).unwrap();
        let next = merged(
            Some(serde_json::from_value(json.clone()).unwrap()),
            "port",
            "id",
            "table".into(),
            "diode",
            (Some(800.), None),
        );
        assert_eq!(next.paired_sources["fiber"], "macos-window-v1");
        let replaced = merged(
            Some(next),
            "port",
            "id",
            "table".into(),
            "fiber",
            (Some(901.), None),
        );
        assert!(replaced.paired_sources.is_empty());
        json.as_object_mut().unwrap().remove("paired_sources");
        assert!(
            serde_json::from_value::<Calibration>(json)
                .unwrap()
                .paired_sources
                .is_empty()
        );
    }

    #[test]
    fn diagnostic_focus_trace_keeps_runs_separate() {
        let tmp = tempfile::tempdir().unwrap();
        let trace = FocusTrace::default();
        trace.add(json!({"event":"sample","counter":234,"blue_row":1009.36}));
        trace.add(json!({"event":"finish","converged":false}));
        trace.write(tmp.path()).unwrap();
        trace.write(tmp.path()).unwrap();
        let files = std::fs::read_dir(tmp.path().join("focus-traces"))
            .unwrap()
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 2);
        for f in files {
            let events: Vec<serde_json::Value> =
                serde_json::from_slice(&std::fs::read(f.unwrap().path()).unwrap()).unwrap();
            assert_eq!(events, *trace.events.borrow());
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires an idle factory camera and a matching G3_FOCUS_TABLE"]
    fn focus_camera_burst_without_controller() {
        let id = std::env::var("G3_FOCUS_CAMERA").unwrap();
        let table = std::fs::read_to_string(std::env::var("G3_FOCUS_TABLE").unwrap()).unwrap();
        let worker = focus_worker(id, false);
        let mut last = None;
        for i in 0..5 {
            let start = Instant::now();
            let (tx, rx) = mpsc::sync_channel(1);
            worker.send((PilotFrame::Normal, tx)).unwrap();
            let frame = await_frame(&rx, &|| false).unwrap();
            let elapsed = start.elapsed();
            assert_eq!(frame.dimensions(), (3264, 2448));
            assert!(last.as_ref() != Some(&frame), "repeated camera frame");
            let sample = focus_sample(&table, &frame);
            eprintln!("Focus sample {i} in {elapsed:?}: {sample:?}");
            last = Some(frame);
            if i == 1 {
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        drop(worker);
        std::thread::sleep(Duration::from_millis(500));
    }

    #[test]
    fn stationary_retry_is_bounded_and_checks_movement_and_stop() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        let blank = || image::RgbImage::new(3264, 2448);
        let mut n = 0;
        let result = stationary_sample(table, None, || {
            n += 1;
            Ok((blank(), [0, 0]))
        });
        assert_eq!(result.unwrap_err(), bsl_height::spot::NO_SPOT);
        assert_eq!(n, 2);
        let mut pos = 0;
        let result = stationary_sample(table, None, || {
            pos += 1;
            Ok((blank(), [0, pos]))
        });
        assert!(result.unwrap_err().contains("lift moved"));
        let mut first = true;
        let result = stationary_sample(table, None, || {
            if std::mem::take(&mut first) {
                Ok((blank(), [0, 0]))
            } else {
                Err(STOPPED.into())
            }
        });
        assert_eq!(result.unwrap_err(), STOPPED);
    }

    #[test]
    fn stationary_retry_accepts_one_clear_reading_after_a_miss() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        let mut n = 0;
        let (_, _, sample) = stationary_sample(table, Some([2, 3]), || {
            n += 1;
            let mut img = image::RgbImage::new(3264, 2448);
            if n == 2 {
                for y in 892u32..=908 {
                    for x in 992u32..=1008 {
                        let core = x.abs_diff(1000) <= 3 && y.abs_diff(900) <= 3;
                        img.put_pixel(
                            x,
                            y,
                            image::Rgb(if core { [250; 3] } else { [20, 40, 230] }),
                        );
                    }
                }
            }
            Ok((img, [2, 3]))
        })
        .unwrap();
        assert_eq!(n, 2);
        assert_eq!(sample.0, Some(900.));
    }

    #[test]
    fn paired_focus_uses_the_profile_source_and_calibrated_lift() {
        let mut profile = MachineProfile {
            firmware_type: "bsl".into(),
            ..Default::default()
        };
        let g = profile.galvo.get_or_insert_with(Default::default);
        g.sources = vec![beambench_core::galvo::GalvoSource {
            id: "mopa".into(),
            kind: beambench_core::galvo::GalvoSourceKind::Fiber,
            ..Default::default()
        }];
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = Some(-2400);
        assert!(supports_paired_focus(&profile, "mopa"));
        assert!(!supports_paired_focus(&profile, "fiber"));
        profile.galvo.as_mut().unwrap().cover_check_disabled = true;
        assert!(!supports_paired_focus(&profile, "mopa"));
        let g = profile.galvo.as_mut().unwrap();
        g.cover_check_disabled = false;
        g.g3_z_axis_index = Some(0);
        assert!(!supports_paired_focus(&profile, "mopa"));
        let g = profile.galvo.as_mut().unwrap();
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = None;
        assert!(!supports_paired_focus(&profile, "mopa"));
    }

    #[test]
    fn focus_steps_follow_signed_pitch_and_driver_limits() {
        assert_eq!(lift_pulses(-2400, 0.5), Ok(-2400));
        assert_eq!(lift_pulses(2400, -0.2), Ok(-960));
        assert_eq!(max_lift_step_mm(-3200), 1.);
        assert_eq!(max_lift_step_mm(6400), 0.5);
        assert_eq!(max_lift_step_mm(-1200), 2.);
        assert!(lift_pulses(400, 0.2).is_err());
        assert!(lift_pulses(-6400, 1.).is_err());
    }

    #[test]
    fn focus_preparation_requires_acknowledgement_and_honors_stop() {
        let ctx = ServiceContext::new();
        let profile = MachineProfile {
            firmware_type: "bsl".to_owned(),
            ..Default::default()
        };
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.active_profile_id = Some(profile.id);
            settings.machine_profiles = vec![profile.clone()];
        }
        let setup = Setup {
            profile,
            tolerance_mm: 0.25,
            axis: 1,
            half_mm: 3200,
            camera: String::new(),
            #[cfg(not(windows))]
            window_camera: false,
            files: Files {
                reference: PathBuf::new(),
                table: PathBuf::new(),
            },
        };
        let (_cancel, requests) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let run = Run {
            cover: beambench_galvo::bsl::cover::DoorInput::controller_only(&"a".repeat(64))
                .unwrap(),
            ctx: &ctx,
            setup: &setup,
            port: "test".into(),
            generation: 0,
            epoch: ctx.session_epoch.load(Ordering::Acquire),
            requests,
            stopped: Cell::new(false),
            #[cfg(windows)]
            camera_worker: std::cell::OnceCell::new(),
            _release: release,
        };
        let acked = run
            .prepare(|_| Ok(()))
            .unwrap_or_else(|_| panic!("expected acknowledgement"));
        assert!(acked.prepare(|_| Err("No acknowledgement".into())).is_err());
        assert!(matches!(
            released.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));

        for before in [false, true] {
            let (_cancel, requests) = mpsc::channel();
            let (release, _released) = mpsc::channel();
            let run = Run {
                cover: beambench_galvo::bsl::cover::DoorInput::controller_only(&"a".repeat(64))
                    .unwrap(),
                ctx: &ctx,
                setup: &setup,
                port: "test".into(),
                generation: 0,
                epoch: ctx.session_epoch.load(Ordering::Acquire),
                requests,
                stopped: Cell::new(false),
                #[cfg(windows)]
                camera_worker: std::cell::OnceCell::new(),
                _release: release,
            };
            assert!(
                run.prepare(|_| {
                    assert!(!before, "must not center after Stop");
                    ctx.emergency_stop_generation.fetch_add(1, Ordering::AcqRel);
                    Ok(())
                })
                .is_err()
            );
        }
    }

    #[test]
    fn factory_focus_checks_both_controller_files_and_rejects_ambiguous_diode_settings() {
        use beambench_galvo::bsl::{board_files::BoardFile, settings_file::encode_settings};
        let mut files = vec![
            BoardFile {
                path: "ccd/calib1/hcalib.cfg".into(),
                bytes: b"table".to_vec(),
            },
            BoardFile {
                path: "config/uiparam.cfg".into(),
                bytes: encode_settings(
                    &json!({"fBestFocalDistance":115.5, "fBestFocalDistance_B":0.}),
                ),
            },
        ];
        for kind in [GalvoSourceKind::Fiber, GalvoSourceKind::Diode] {
            assert!(verify_factory_files(&files, "table", 115.5, kind).is_ok());
            assert!(verify_factory_files(&files, "wrong", 115.5, kind).is_err());
            assert!(verify_factory_files(&files, "table", 80., kind).is_err());
            assert!(verify_factory_files(&files[..1], "table", 115.5, kind).is_err());
            assert!(verify_factory_files(&files[1..], "table", 115.5, kind).is_err());
        }
        files[1].bytes =
            encode_settings(&json!({"fBestFocalDistance":115.5,"fBestFocalDistance_B":125.}));
        assert!(verify_factory_files(&files, "table", 115.5, GalvoSourceKind::Diode).is_err());
        files[1].bytes.clear();
        assert!(verify_factory_files(&files, "table", 115.5, GalvoSourceKind::Fiber).is_err());
    }

    #[test]
    fn factory_focus_resolves_imported_sources_without_any_manual_reference() {
        use beambench_core::galvo::{BslFocusDistance, GalvoSource};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("setup.cfg");
        let table =
            b"[HCALIB]\nPointCount=3\nPoint0=1000,800,200\nPoint1=1000,900,120\nPoint2=1000,1000,0";
        std::fs::write(&path, table).unwrap();
        let mut profile = MachineProfile {
            firmware_type: "bsl".into(),
            ..Default::default()
        };
        let g = profile.galvo.get_or_insert_with(Default::default);
        g.g3_focus_distance = Some(BslFocusDistance {
            mm: 108.,
            table_sha256: format!("{:x}", Sha256::digest(table)),
        });
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = Some(-2400);
        g.sources = vec![
            GalvoSource {
                id: "primary".into(),
                kind: GalvoSourceKind::Fiber,
                ..Default::default()
            },
            GalvoSource {
                id: "second".into(),
                kind: GalvoSourceKind::Diode,
                ..Default::default()
            },
        ];
        let mut setup = Setup {
            profile,
            axis: 1,
            half_mm: -2400,
            tolerance_mm: 0.25,
            camera: "camera".into(),
            #[cfg(not(windows))]
            window_camera: cfg!(target_os = "macos"),
            files: Files {
                table: tmp.path().join("old.cfg"),
                reference: tmp.path().join("save.json"),
            },
        };
        let status = factory_status(&setup.profile, Some(table));
        assert_eq!(status.factory_sources.unwrap(), ["primary", "second"]);
        assert!(status.sources.is_empty());
        assert_eq!(imported_target(&setup.profile, table), Some((108., 910.)));
        assert_eq!(imported_target(&setup.profile, b"changed"), None);
        assert!(
            factory_status(&setup.profile, None)
                .factory_sources
                .unwrap()
                .is_empty()
        );
        assert!(factory_source(&setup.profile, "unknown").is_none());
        if factory_mode(&setup.profile) {
            for id in ["primary", "second"] {
                let plan = focus_plan(&setup, id, Some(path.clone())).unwrap();
                assert_eq!(plan.target, 108.);
                assert!(matches!(plan.origin, PlanOrigin::Imported(_)));
            }
            std::fs::write(&setup.files.reference, b"stale").unwrap();
            std::fs::write(&setup.files.table, b"old").unwrap();
            assert!(focus_plan(&setup, "primary", Some(path.clone())).is_ok());
            assert!(focus_plan(&setup, "primary", None).is_err());
            assert!(focus_plan(&setup, "unknown", Some(path.clone())).is_err());
            std::fs::write(&path, b"different").unwrap();
            assert!(focus_plan(&setup, "primary", Some(path)).is_err());
        }
        let g = setup.profile.galvo.as_mut().unwrap();
        g.cover_check_disabled = true;
        assert!(factory_source(&setup.profile, "primary").is_none());
        for bad in [-1., 0., 201., f64::NAN, f64::INFINITY] {
            setup
                .profile
                .galvo
                .as_mut()
                .unwrap()
                .g3_focus_distance
                .as_mut()
                .unwrap()
                .mm = bad;
            assert_eq!(imported_target(&setup.profile, table), None);
        }
    }

    #[test]
    fn imported_distance_only_compares_with_its_own_table_and_keeps_saves_separate() {
        let table = b"[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0";
        let mut profile = MachineProfile::default();
        let digest = format!("{:x}", Sha256::digest(table));
        profile
            .galvo
            .get_or_insert_with(Default::default)
            .g3_focus_distance = Some(beambench_core::galvo::BslFocusDistance {
            mm: 100.5,
            table_sha256: digest.clone(),
        });
        let empty = reference_status(&profile, Some(table), None);
        assert_eq!(empty.imported_distance_mm, Some(100.5));
        assert!(empty.sources.is_empty());
        let saved = merged(
            None,
            "port",
            "machine",
            digest.clone(),
            "fiber",
            (Some(900.), None),
        );
        let saved = merged(
            Some(saved),
            "port",
            "machine",
            digest,
            "diode",
            (None, Some(pilots(920.))),
        );
        let status = reference_status(&profile, Some(table), Some(&saved));
        assert_eq!(status.saved_heights_mm["fiber"], 100.);
        assert_eq!(status.saved_heights_mm["diode"], 80.);
        let changed = reference_status(&profile, Some(b"another table"), None);
        assert_eq!(changed.imported_distance_mm, None);
        assert!(changed.saved_heights_mm.is_empty());
    }

    #[test]
    fn saves_a_stable_blue_spot_with_a_separate_red_pointer_but_rejects_ambiguity() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0";
        let mut frame = image::RgbImage::new(3264, 2448);
        let paint = |img: &mut image::RgbImage, y: u32, halo| {
            for i in 992_u32..=1008 {
                for j in y - 8..=y + 8 {
                    let core = i.abs_diff(1000) < 4 && j.abs_diff(y) < 4;
                    img.put_pixel(i, j, image::Rgb(if core { [255; 3] } else { halo }));
                }
            }
        };
        paint(&mut frame, 830, [240, 20, 30]);
        assert!(focus_sample(table, &frame).is_err());
        paint(&mut frame, 900, [0, 25, 230]);
        assert_eq!(check_pilots(table, &frame, 900.), PilotCheck::Separated);
        let sample = focus_sample(table, &frame).unwrap();
        assert_eq!(agree(&[sample; 3]).unwrap(), (Some(900.), None));
        paint(&mut frame, 950, [0, 25, 230]);
        assert!(focus_sample(table, &frame).is_err());
    }

    #[test]
    fn no_lift_step_with_an_unstable_initial_reading() {
        for second in [f64::NAN, 96., 88., 92.1] {
            let mut readings = [93., second].into_iter();
            assert!(
                converge(0.25, 92., 2., || Ok(readings.next().unwrap()), |_| panic!()).is_err()
            );
        }
    }

    #[test]
    fn checks_direction_then_closes_the_loop_in_both_directions() {
        for start in [53.0, 131.5] {
            let height = Cell::new(start);
            let mut steps = Vec::new();
            let report = converge(
                0.25,
                92.04,
                2.,
                || Ok(height.get()),
                |delta| {
                    steps.push(delta);
                    height.set(height.get() + delta);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(steps[0].abs(), 0.2);
            assert!(steps.iter().all(|s| s.abs() <= 2.0));
            assert!(report.residual_mm.abs() <= 0.25);
            assert_eq!(report.moves as usize, steps.len());
        }
    }

    #[test]
    fn never_retries_a_stalled_reversed_or_unobserved_move() {
        for next in [130., 130.5, f64::NAN] {
            let mut frames = [130., 130., next].into_iter();
            let mut moves = 0;
            assert!(
                converge(
                    0.25,
                    100.,
                    2.,
                    || Ok(frames.next().unwrap()),
                    |_| {
                        moves += 1;
                        Ok(())
                    }
                )
                .is_err()
            );
            assert_eq!(moves, 1);
        }
        let mut frames = [Ok(130.), Ok(130.), Err("Spot lost.".into())].into_iter();
        assert_eq!(
            converge(0.25, 100., 2., || frames.next().unwrap(), |_| Ok(())).unwrap_err(),
            "Spot lost."
        );
    }

    #[test]
    fn verifies_small_final_corrections_at_rest() {
        let mut readings = [0.26, 0.26, 0.23, 0.21].into_iter();
        let result = converge(0.25, 0., 1., || Ok(readings.next().unwrap()), |_| Ok(())).unwrap();
        assert_eq!(result.moves, 1);
        assert_eq!(result.residual_mm, -0.21);

        let mut readings = [0.26, 0.26, 0.23, 0.28].into_iter();
        let mut moves = 0;
        let failed = converge(
            0.25,
            0.,
            1.,
            || Ok(readings.next().unwrap()),
            |_| {
                moves += 1;
                Ok(())
            },
        );
        assert!(failed.is_err());
        assert_eq!(moves, 1);
    }

    fn pilots(row_px: f64) -> bsl_height::compact::CompactReference {
        bsl_height::compact::CompactReference {
            row_px,
            blue_from_red_px: [4., -5.],
        }
    }

    #[test]
    fn a_focus_position_is_what_every_picture_agrees_on() {
        // Readings every picture has are averaged.
        let (row, compact) = agree(&[
            (Some(900.2), Some(pilots(898.))),
            (Some(900.4), Some(pilots(898.3))),
            (Some(900.6), Some(pilots(898.6))),
        ])
        .unwrap();
        assert!((row.unwrap() - 900.4).abs() < 1e-9);
        assert!((compact.unwrap().row_px - 898.3).abs() < 1e-9);
        // A reading one picture lacks is left out.
        let (row, compact) =
            agree(&[(Some(900.), Some(pilots(898.))), (None, Some(pilots(898.)))]).unwrap();
        assert_eq!((row, compact), (None, Some(pilots(898.))));
        // Pictures that disagree, or show no spot at all, save nothing.
        assert!(agree(&[(Some(900.), None), (Some(901.5), None)]).is_err());
        assert!(agree(&[(None, Some(pilots(898.))), (None, Some(pilots(899.5)))]).is_err());
        assert!(agree(&[(None, None), (Some(900.), None)]).is_err());
    }

    #[test]
    fn saving_one_source_keeps_the_other_and_replaces_its_own() {
        let first = merged(
            None,
            "port a",
            "id a",
            "table".into(),
            "fiber",
            (Some(900.), None),
        );
        assert_eq!(first.sources(), ["fiber"]);
        assert!(first.height_increases_up);
        let both = merged(
            Some(first.clone()),
            "port b",
            "id a",
            "table".into(),
            "diode",
            (None, Some(pilots(898.))),
        );
        assert_eq!(both.sources(), ["diode", "fiber"]);
        assert_eq!(both.controller_port, "port b");
        assert_eq!(both.source_rows_px["fiber"], 900.);
        // A source saved again loses the reading the new pictures do not have.
        let again = merged(
            Some(both.clone()),
            "port b",
            "id a",
            "table".into(),
            "fiber",
            (None, Some(pilots(897.))),
        );
        assert!(!again.source_rows_px.contains_key("fiber"));
        assert_eq!(again.compact_pilots["fiber"], pilots(897.));
        assert_eq!(again.compact_pilots["diode"], pilots(898.));
        // References for another height table are not carried over.
        let other = merged(
            Some(both),
            "port b",
            "id a",
            "new table".into(),
            "fiber",
            (Some(1.), None),
        );
        assert_eq!(other.sources(), ["fiber"]);
        // What is saved is what autofocus reads back.
        let text = serde_json::to_string(&again).unwrap();
        assert_eq!(serde_json::from_str::<Calibration>(&text).unwrap(), again);
    }

    #[test]
    fn names_focus_files_after_the_camera() {
        assert_eq!(focus_key("camera-native:0").as_deref(), Some("0"));
        assert_eq!(focus_key("camera-native:007").as_deref(), Some("7"));
        assert_eq!(
            focus_key("camera-native:0x14aa00c4-2").as_deref(),
            Some("0x14aa00c4-2")
        );
        for camera in [
            "camera-native:",
            "camera-native:../up",
            "camera-native:a b",
            "camera-mock-overhead",
        ] {
            assert_eq!(focus_key(camera), None, "{camera}");
        }
        assert_eq!(
            focus_key(&format!("camera-native:{}", "a".repeat(65))),
            None
        );
    }

    #[test]
    fn hands_the_windows_focus_image_to_the_waiting_run() {
        let ctx = ServiceContext::new();
        let mut events = ctx.events.subscribe();
        let (request, rx) = request_window_frame(&ctx, "camera-native:bsl");
        let event: serde_json::Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(event["type"], "bsl.focus_frame.requested");
        assert_eq!(event["payload"]["request_id"], request.as_str());
        assert_eq!(event["payload"]["camera_id"], "camera-native:bsl");

        // An answer to another request is refused and the run keeps waiting.
        assert!(complete_focus_frame(&ctx, "other", Ok(vec![1])).is_err());
        assert!(rx.try_recv().is_err());
        complete_focus_frame(&ctx, &request, Ok(vec![1, 2, 3])).unwrap();
        assert_eq!(await_frame(&rx, &|| false).unwrap(), vec![1, 2, 3]);
        assert!(complete_focus_frame(&ctx, &request, Ok(vec![1])).is_err());

        // The window's own failure reaches the run as it is.
        let (request, rx) = request_window_frame(&ctx, "camera-native:bsl");
        complete_focus_frame(&ctx, &request, Err("Camera not found.".into())).unwrap();
        assert_eq!(
            await_frame(&rx, &|| false).unwrap_err(),
            "Camera not found."
        );
    }

    #[test]
    fn stops_waiting_for_a_focus_image_on_stop() {
        let ctx = ServiceContext::new();
        let (request, rx) = request_window_frame(&ctx, "camera-native:bsl");
        assert_eq!(await_frame(&rx, &|| true).unwrap_err(), STOPPED);
        abandon_window_frame(&ctx, &request);
        assert!(complete_focus_frame(&ctx, &request, Ok(vec![1])).is_err());
        // A newer request replaces a stale one.
        let (stale, _stale_rx) = request_window_frame(&ctx, "camera-native:bsl");
        let (request, rx) = request_window_frame(&ctx, "camera-native:bsl");
        assert!(complete_focus_frame(&ctx, &stale, Ok(vec![1])).is_err());
        complete_focus_frame(&ctx, &request, Ok(vec![9])).unwrap();
        assert_eq!(await_frame(&rx, &|| false).unwrap(), vec![9]);
    }

    #[test]
    fn requires_two_final_readings_and_handles_stop() {
        let mut frames = [91.95, 92.08].into_iter();
        assert_eq!(
            converge(0.25, 92., 2., || Ok(frames.next().unwrap()), |_| panic!())
                .unwrap()
                .moves,
            0
        );
        let mut frames = [92., 93.].into_iter();
        assert!(converge(0.25, 92., 2., || Ok(frames.next().unwrap()), |_| panic!()).is_err());
        assert!(converge(0.25, 92., 2., || Ok(97.), |_| Err("Stopped".into())).is_err());
    }

    #[test]
    fn migrates_legacy_macos_and_numeric_focus_files_to_canonical_camera_key() {
        // 1. macOS legacy 0x<loc><vid><pid> -> uvc-<vid>-<pid>.
        let dir = std::env::temp_dir().join(format!("beambench-autofocus-mac-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy_ref = dir.join("g3-0x1422200c45636d-focus.json");
        let legacy_table = dir.join("g3-0x1422200c45636d-height.cfg");
        std::fs::write(&legacy_ref, "{\"test\":true}").unwrap();
        std::fs::write(&legacy_table, "height-table").unwrap();

        let files = resolve_focus_files_in_dir(&dir, "uvc-0c45-636d", true);
        assert_eq!(files.reference, dir.join("g3-uvc-0c45-636d-focus.json"));
        assert_eq!(files.table, dir.join("g3-uvc-0c45-636d-height.cfg"));
        assert_eq!(
            std::fs::read_to_string(&files.reference).unwrap(),
            "{\"test\":true}"
        );
        assert_eq!(
            std::fs::read_to_string(&files.table).unwrap(),
            "height-table"
        );
        assert!(!legacy_ref.exists());
        assert!(!legacy_table.exists());
        let _ = std::fs::remove_dir_all(&dir);

        // 2. Windows/Linux legacy numeric -> usb-<vid>-<pid>-mi00 for the BSL factory camera.
        let dir = std::env::temp_dir().join(format!("beambench-autofocus-win-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy_ref = dir.join("g3-0-focus.json");
        let legacy_table = dir.join("g3-0-height.cfg");
        std::fs::write(&legacy_ref, "{\"source\":\"fiber\"}").unwrap();
        std::fs::write(&legacy_table, "win-table").unwrap();

        let files = resolve_focus_files_in_dir(&dir, "usb-0c45-636d-mi00", true);
        assert_eq!(
            files.reference,
            dir.join("g3-usb-0c45-636d-mi00-focus.json")
        );
        assert_eq!(
            std::fs::read_to_string(&files.reference).unwrap(),
            "{\"source\":\"fiber\"}"
        );
        assert_eq!(std::fs::read_to_string(&files.table).unwrap(), "win-table");
        assert!(!legacy_ref.exists());
        assert!(!legacy_table.exists());
        let _ = std::fs::remove_dir_all(&dir);

        // 3. Ambiguous multiple numeric legacy files are not blindly migrated.
        let dir =
            std::env::temp_dir().join(format!("beambench-autofocus-ambig-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("g3-0-focus.json"), "a").unwrap();
        std::fs::write(dir.join("g3-2-focus.json"), "b").unwrap();

        let files = resolve_focus_files_in_dir(&dir, "usb-0c45-636d-mi00", true);
        assert!(!files.reference.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unrelated_usb_camera_does_not_claim_legacy_numeric_autofocus_files() {
        let dir =
            std::env::temp_dir().join(format!("beambench-autofocus-other-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy_ref = dir.join("g3-0-focus.json");
        let legacy_table = dir.join("g3-0-height.cfg");
        std::fs::write(&legacy_ref, "{\"source\":\"fiber\"}").unwrap();
        std::fs::write(&legacy_table, "factory-table").unwrap();

        // An unrelated Logitech webcam (not FACTORY_CAMERA) must NOT claim legacy numeric files.
        let webcam_files = resolve_focus_files_in_dir(&dir, "usb-046d-085e-mi00", false);
        assert!(!webcam_files.reference.exists());
        assert!(!webcam_files.table.exists());
        assert!(legacy_ref.exists());
        assert!(legacy_table.exists());

        // When the factory camera is later identified, it claims the preserved legacy files.
        let factory_files = resolve_focus_files_in_dir(&dir, "usb-0c45-636d-mi00", true);
        assert!(factory_files.reference.exists());
        assert!(factory_files.table.exists());
        assert_eq!(
            std::fs::read_to_string(&factory_files.table).unwrap(),
            "factory-table"
        );
        assert!(!legacy_ref.exists());
        assert!(!legacy_table.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn focus_request_capture_rejects_emergency_stop_or_reconnect_during_camera_discovery() {
        let profile = MachineProfile::default();
        let settings = beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        // Emergency Stop fired during camera discovery must reject the FocusRequest.
        let stop_err = FocusRequest::capture_with_reconcile(&ctx, |ctx| {
            ctx.emergency_stop_generation.fetch_add(1, Ordering::AcqRel);
        })
        .err()
        .expect("stop during camera discovery must cancel autofocus");
        assert!(stop_err.to_string().contains(STOPPED), "{stop_err}");

        // Session reconnect during camera discovery must also reject the FocusRequest.
        let epoch_err = FocusRequest::capture_with_reconcile(&ctx, |ctx| {
            ctx.session_epoch.fetch_add(1, Ordering::AcqRel);
        })
        .err()
        .expect("session change during camera discovery must cancel autofocus");
        assert!(epoch_err.to_string().contains(STOPPED), "{epoch_err}");

        // With no stop or reconnect, capture succeeds with the pre-discovery counters.
        let ok = FocusRequest::capture_with_reconcile(&ctx, |_| {}).unwrap();
        assert_eq!(
            ok.generation,
            ctx.emergency_stop_generation.load(Ordering::Acquire)
        );
        assert_eq!(ok.epoch, ctx.session_epoch.load(Ordering::Acquire));
    }

    #[test]
    fn autofocus_requires_the_saved_laser_even_if_only_one_board_is_attached() {
        use ControllerMatch::*;
        let mut saved = merged(
            None,
            "port a",
            "id a",
            "table".into(),
            "fiber",
            (Some(900.), None),
        );
        assert_eq!(saved.controller("port b", "id a"), Same);
        assert_eq!(saved.controller("port b", "id b"), Different);
        assert_eq!(saved.controller("port a", "id b"), Different);
        let other = merged(
            Some(saved.clone()),
            "port b",
            "id b",
            "table".into(),
            "diode",
            (Some(901.), None),
        );
        assert_eq!(other.sources(), ["diode"]);
        saved.controller_fingerprint = None;
        assert_eq!(saved.controller("port a", "id a"), Same);
        assert_eq!(saved.controller("port b", "id b"), Confirm);
        let other = merged(
            Some(saved.clone()),
            "port b",
            "id b",
            "table".into(),
            "diode",
            (Some(901.), None),
        );
        assert_eq!(other.sources(), ["diode"]);
        let fallback = format!("{:x}", Sha256::digest("usb port port a"));
        saved.controller_fingerprint = Some(fallback.clone());
        assert_eq!(saved.controller("port a", &fallback), Same);
        assert_eq!(saved.controller("port b", "id b"), Confirm);
        saved.controller_port.clear();
        assert_eq!(saved.controller("port b", "id b"), Different);
    }

    #[test]
    fn confirmation_requires_exactly_one_controller_at_the_connected_port() {
        use beambench_galvo::usb_identity::{GalvoUsbBoardHint, GalvoUsbIdentity};
        let board = GalvoUsbIdentity {
            vendor_id: 0x04b4,
            product_id: 0x1004,
            usb_version: None,
            device_version: None,
            hint: GalvoUsbBoardHint::Bsl,
            manufacturer: None,
            product: None,
            device_class: 0,
            device_subclass: 0,
            device_protocol: 0,
            interfaces: vec![],
            bus_id: "00".into(),
            port_numbers: vec![1, 2],
            driver: None,
        };
        let port = board.port_path();
        assert!(single_controller(&port, &[]).is_err());
        assert!(single_controller("00 / 2", std::slice::from_ref(&board)).is_err());
        assert!(single_controller(&port, std::slice::from_ref(&board)).is_ok());
        let mut other = board.clone();
        other.port_numbers = vec![2];
        assert!(single_controller(&port, &[board, other]).is_err());
    }

    #[test]
    fn confirmation_is_specific_to_the_connection_and_reference() {
        let profile = MachineProfile::default();
        let mut saved = merged(
            None,
            "old",
            "id",
            "table".into(),
            "fiber",
            (Some(900.), None),
        );
        saved.controller_fingerprint = None;
        let key = confirmation_key(&profile, 1, "new", "id", &saved).unwrap();
        assert_ne!(
            key,
            confirmation_key(&profile, 2, "new", "id", &saved).unwrap()
        );
        assert_ne!(
            key,
            confirmation_key(&profile, 1, "new", "other", &saved).unwrap()
        );
        saved.source_rows_px.insert("fiber".into(), 910.);
        assert_ne!(
            key,
            confirmation_key(&profile, 1, "new", "id", &saved).unwrap()
        );
    }

    #[test]
    fn read_height_table_falls_back_to_setup_table_when_camera_copy_is_missing() {
        let dir =
            std::env::temp_dir().join(format!("beambench-autofocus-table-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = Files {
            reference: dir.join("g3-uvc-0c45-636d-focus.json"),
            table: dir.join("g3-uvc-0c45-636d-height.cfg"),
        };
        let setup_table = dir.join("setup-height.cfg");

        // Missing both -> NotFound.
        let err = read_height_table(Some(setup_table.clone()), &files).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);

        // Present in setup only -> falls back to setup table (matching bsl_focus_reference).
        std::fs::write(&setup_table, "setup-table").unwrap();
        assert_eq!(
            read_height_table(Some(setup_table.clone()), &files).unwrap(),
            b"setup-table"
        );

        // Present beside reference -> prefers camera-specific copy.
        std::fs::write(&files.table, "camera-table").unwrap();
        assert_eq!(
            read_height_table(Some(setup_table), &files).unwrap(),
            b"camera-table"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
