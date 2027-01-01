use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use beambench_common::controller_choice::ControllerConnectionEndpoint;
use beambench_common::feedback::{
    DiagnosticConnectionEvent, DiagnosticLogEntry, DiagnosticPanic, DiagnosticTerminalJob,
};
use beambench_common::machine::{DiscoveryScanState, JobProgress};
use beambench_common::{
    CameraDeviceInfo, CameraFrameHandle, CameraOverlayRenderResult, CameraOverlayRuntimeState,
    ConsoleEntry,
};
use beambench_core::{
    AppSettings, ArtLibraryDocument, ArtLibraryItem, ArtLibraryItemKind, CutEntry, LayerId,
    MachineProfileId, MacroDefinition, MaterialPreset, Project,
};
use beambench_planner::{ExecutionPlan, OptimizationRuntime};
use chrono::{DateTime, Utc};
use image::GrayImage;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::agent::AgentSelectionSnapshot;
use crate::error::{ServiceError, ServiceResult};
use crate::events::ServiceEventEnvelope;
use crate::history::{ProjectHistory, UndoState};
use crate::material_apply::{
    MaterialApplyResponse, MaterialApplyWarning, MaterialApplyWarningCode,
};
use crate::runtime::{ActiveJobHandle, MachineSessionHandle, PendingControllerConnection};

type SettingsApplier =
    dyn Fn(Option<&AppSettings>, &AppSettings) -> Result<(), String> + Send + Sync;

/// Maximum number of entries in the log buffer.
const LOG_BUFFER_CAP: usize = 500;
/// Maximum number of entries in the active errors list.
const ACTIVE_ERRORS_CAP: usize = 100;
/// Maximum number of connection lifecycle events retained for diagnostics.
const CONNECTION_EVENTS_CAP: usize = 128;
const FRAME_DIAGNOSTICS_CAP: usize = 24;
const FRAME_DIAGNOSTICS_BYTES_CAP: usize = 256 * 1024;
/// Maximum number of entries in the console log.
const CONSOLE_LOG_CAP: usize = 2000;
/// Maximum number of decoded grayscale trace-preview sources to retain.
const TRACE_PREVIEW_SOURCE_CACHE_CAP: usize = 8;

#[derive(Debug, Clone)]
pub struct StoredPanicReport {
    pub report: DiagnosticPanic,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveErrorEntry {
    pub ts: DateTime<Utc>,
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TracePreviewSourceKey {
    pub asset_key: String,
    pub trace_alpha: bool,
}

struct ColorTraceSource {
    grayscale: std::sync::Weak<Vec<u8>>,
    original: Arc<Vec<u8>>,
}

#[derive(Default)]
pub struct TracePreviewSourceCache {
    color_sources: VecDeque<ColorTraceSource>,
    order: VecDeque<TracePreviewSourceKey>,
    entries: HashMap<TracePreviewSourceKey, Arc<GrayImage>>,
}

pub struct PendingCameraCaptureRequest {
    pub request_id: String,
    pub tx: tokio::sync::oneshot::Sender<ServiceResult<CameraFrameHandle>>,
}

/// The focus image the autofocus is waiting for from the window. Where the
/// window owns the camera, it takes the image and hands over the encoded bytes.
pub struct PendingBslFocusFrame {
    pub request_id: String,
    pub tx: std::sync::mpsc::SyncSender<Result<Vec<u8>, String>>,
}

pub struct PendingCameraOverlayRenderRequest {
    pub frame: Option<CameraFrameHandle>,
    pub request_id: String,
    pub view: beambench_common::CameraOverlayRenderView,
    pub temporary: bool,
    pub tx: tokio::sync::oneshot::Sender<ServiceResult<CameraOverlayRenderResult>>,
}

#[derive(Debug, Clone)]
pub struct LaserFireState {
    pub token: String,
    pub expires_at: Instant,
    pub max_expires_at: Instant,
    pub stop_requested: bool,
}

impl TracePreviewSourceCache {
    // The project stores engraving grayscale only. Keep a small, session-local
    // cache bound to the exact imported bytes so replacements cannot reuse it.
    pub(crate) fn remember_colors(&mut self, gray: &Arc<Vec<u8>>, original: Vec<u8>) {
        const BUDGET: usize = 32 * 1024 * 1024;
        if original.len() > BUDGET {
            return;
        }
        self.color_sources
            .retain(|s| s.grayscale.strong_count() > 0);
        self.color_sources.push_back(ColorTraceSource {
            grayscale: Arc::downgrade(gray),
            original: Arc::new(original),
        });
        while self.color_sources.len() > TRACE_PREVIEW_SOURCE_CACHE_CAP
            || self
                .color_sources
                .iter()
                .map(|s| s.original.len())
                .sum::<usize>()
                > BUDGET
        {
            self.color_sources.pop_front();
        }
    }

    pub(crate) fn original_colors(&self, gray: &Arc<Vec<u8>>) -> Option<Arc<Vec<u8>>> {
        self.color_sources
            .iter()
            .find(|s| s.grayscale.ptr_eq(&Arc::downgrade(gray)))
            .map(|s| Arc::clone(&s.original))
    }

    pub fn get(&mut self, key: &TracePreviewSourceKey) -> Option<Arc<GrayImage>> {
        let image = self.entries.get(key)?.clone();
        self.touch(key.clone());
        Some(image)
    }

    pub fn put(&mut self, key: TracePreviewSourceKey, image: Arc<GrayImage>) {
        self.entries.insert(key.clone(), image);
        self.touch(key);
    }

    pub fn remove_asset(&mut self, asset_key: &str) {
        self.entries.retain(|key, _| key.asset_key != asset_key);
        self.order.retain(|key| key.asset_key != asset_key);
    }

    fn touch(&mut self, key: TracePreviewSourceKey) {
        self.order.retain(|existing| existing != &key);
        self.order.push_back(key.clone());
        while self.order.len() > TRACE_PREVIEW_SOURCE_CACHE_CAP {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }
}

/// Keep preview annotations tied to the exact plan, including session-only builds.
#[derive(Clone)]
pub struct CachedPlan {
    pub plan: Arc<ExecutionPlan>,
    pub offsets: Arc<beambench_planner::builder::KerfOffsets>,
}

impl From<ExecutionPlan> for CachedPlan {
    fn from(plan: ExecutionPlan) -> Self {
        Self {
            plan: Arc::new(plan),
            offsets: Default::default(),
        }
    }
}

impl std::ops::Deref for CachedPlan {
    type Target = Arc<ExecutionPlan>;
    fn deref(&self) -> &Self::Target {
        &self.plan
    }
}

/// Framework-agnostic service context that owns all runtime state.
/// Shared by Tauri (via `Arc`), HTTP API, and CLI.
pub struct ServiceContext {
    /// Prevent new connections after the desktop has begun a verified shutdown.
    pub shutting_down: Arc<AtomicBool>,
    /// A macro is being sent line by line and is waiting on the controller.
    pub macro_running: AtomicBool,
    /// Counts requests to end the running macro early. Disconnect raises it.
    pub(crate) macro_interrupt_requests: AtomicU64,
    pub project: Mutex<Option<Project>>,
    /// Serializes document mutations and their history commit/rollback.
    project_edit_gate: Mutex<()>,
    pub project_path: Mutex<Option<PathBuf>>,
    /// What the project file looked like when this window last read or wrote
    /// it, so a save can tell that someone else has changed it since.
    pub(crate) project_file_stamp: Mutex<Option<crate::ops::persistence::ProjectFileStamp>>,
    pub settings: Mutex<AppSettings>,
    /// Serialize settings activation, persistence and rollback across interfaces.
    pub(crate) settings_edit_gate: Mutex<()>,
    pub plan_cache: Mutex<Option<CachedPlan>>,
    pub history: Mutex<ProjectHistory>,
    pub session: Mutex<Option<MachineSessionHandle>>,
    /// Serializes connect, decision, cancel, and disconnect operations so an
    /// open challenge cannot race a second connection into the same runtime.
    pub controller_connection_gate: Mutex<()>,
    pub(crate) lumos_monitor: Mutex<Option<crate::ops::device_transfer::Monitor>>,
    /// Backend-owned open session retained while the desktop resolves a
    /// controller selection or mismatch challenge. Never persisted.
    pub pending_controller_connection: Mutex<Option<PendingControllerConnection>>,
    pub job: Mutex<Option<ActiveJobHandle>>,
    /// Access only while holding `job`; retains power protection and a frozen frame.
    pub(crate) job_resources: Mutex<crate::job_lifecycle::JobResources>,
    /// Records the running job so it can be continued after a stop. Lives as
    /// long as the job: take it last and briefly, never wait for `job` or
    /// `session` while holding it.
    pub job_recovery: Mutex<Option<crate::ops::job_recovery::recorder::JobRecoveryRecorder>>,
    /// Why the latest job, which was not recorded, cannot be continued if it
    /// stops. Taken briefly; never held while taking `job` or `session`.
    pub job_recovery_blocker: Mutex<Option<crate::ops::job_recovery::ContinueBlocker>>,
    /// Short note on the outcome of the latest continue check, start or frame,
    /// for bug reports. In memory only; taken briefly.
    pub job_recovery_last_check: Mutex<Option<String>>,
    /// True while the backend-owned job ticker is active. Jobs must keep
    /// streaming even if no frontend panel or CLI command polls progress.
    pub job_tick_loop_running: AtomicBool,
    /// True while a backend-issued continuous jog is outstanding.
    pub active_jog: AtomicBool,
    /// Bumped by every emergency stop, before it waits on any lock. A job or
    /// frame start that began planning before the stop must not proceed.
    pub emergency_stop_generation: Arc<AtomicU64>,
    /// A Stop pressed while a failed GRBL job owns the port shares that
    /// cleanup's confirmation. Only the matching Stop request can consume it.
    pub(crate) failed_grbl_stop: Mutex<Option<(u64, Result<(), String>)>>,
    /// Bumped each time a machine session is installed, so work prepared for
    /// one connection is never started on another.
    pub session_epoch: AtomicU64,
    /// Changes whenever a document is opened, created, closed or recovered.
    pub document_epoch: AtomicU64,
    /// Changes to artwork invalidate an armed repeat. Counting a completed
    /// part and advancing its serial number deliberately leave this unchanged.
    pub artwork_epoch: AtomicU64,
    /// The connected xTool's address, readable without the session lock so
    /// Emergency Stop can reach it while the session is busy.
    pub xtool_stop_endpoint: Mutex<Option<(String, u16, beambench_common::ControllerDriverId)>>,
    pub(crate) xtool_d1_serial_stop: Mutex<Option<crate::xtool_d1_serial::D1SerialStop>>,
    /// Cooperative stop flag for the active xTool V2 or Ruida USB session, readable without the
    /// session lock so Emergency Stop / Cancel can immediately abort in-flight I/O.
    pub transport_stop_flag: Mutex<Option<Arc<AtomicBool>>>,
    /// True only after the current connection has established machine
    /// coordinates. G53 absolute machine-coordinate moves require this.
    pub machine_coordinates_valid: AtomicBool,
    /// Fingerprint of the most recent completed frame for an unhomed,
    /// relative-positioned job. A matching frame is required before Start.
    pub relative_frame_confirmation: Mutex<Option<String>>,
    /// Frame fingerprint awaiting successful job completion.
    pub pending_relative_frame_confirmation: Mutex<Option<String>>,
    /// Active manual fire session. Fire is backend-deadman protected and must
    /// be explicitly stopped or renewed before this state expires.
    pub fire_stop_generation: std::sync::atomic::AtomicU64,
    pub active_laser_fire: Mutex<Option<LaserFireState>>,
    pub discovery_state: Mutex<DiscoveryScanState>,
    pub(crate) e3_targets:
        Mutex<std::collections::HashMap<String, beambench_galvo::bsl::native::E3Target>>,
    pub camera_devices_override: Mutex<Option<Vec<CameraDeviceInfo>>>,
    pub camera_frames: Mutex<HashMap<MachineProfileId, CameraFrameHandle>>,
    /// The last few pictures replaced by a newer one, oldest first, kept so a
    /// line-up can compare a picture from before a burn with one after it.
    pub camera_recent_frames: Mutex<Vec<(MachineProfileId, CameraFrameHandle)>>,
    /// Frontend/CLI-visible camera overlay display state. This is committed
    /// session state only; frontend pointer drags keep local uncommitted state
    /// and commit on pointer-up.
    pub camera_overlay_runtime: Mutex<HashMap<MachineProfileId, CameraOverlayRuntimeState>>,
    /// Last visual artifacts produced by the agent-facing camera commands.
    pub camera_latest_capture_artifact: Mutex<Option<beambench_common::CameraArtifactInfo>>,
    pub camera_latest_render_artifact: Mutex<Option<beambench_common::CameraArtifactInfo>>,
    /// True while the Tauri frontend has registered the browser/canvas camera bridge.
    pub camera_agent_bridge_connected: AtomicBool,
    /// Single-flight reverse-RPC requests for browser capture and canvas render.
    pub pending_camera_capture_request: Mutex<Option<PendingCameraCaptureRequest>>,
    pub pending_camera_overlay_render_request: Mutex<Option<PendingCameraOverlayRenderRequest>>,
    pub(crate) focus_test: Arc<Mutex<Option<crate::bsl_runtime::autofocus::height::CompletedTest>>>,
    pub(crate) height_draft: Mutex<Option<crate::bsl_runtime::autofocus::height::Draft>>,
    pub pending_bsl_focus_frame: Mutex<Option<PendingBslFocusFrame>>,
    /// Last emitted job progress snapshot to avoid noisy websocket churn.
    pub last_job_progress: Mutex<Option<JobProgress>>,
    /// Last terminal job evidence retained for feedback after live job/session
    /// state has been cleared.
    pub last_terminal_job: Mutex<Option<DiagnosticTerminalJob>>,
    /// Last passing live API review. The ID matches a snapshot, never a permission.
    pub(crate) job_review: Mutex<Option<(uuid::Uuid, [u8; 32])>>,
    /// Bounded, host-local run receipts. Never include diagnostic console traffic.
    pub(crate) job_receipts: Mutex<VecDeque<(uuid::Uuid, serde_json::Value)>>,
    // A toast from a failed job can outlive a reconnect and a new job.
    pub(crate) previous_failed_job: Mutex<Option<DiagnosticTerminalJob>>,
    /// Frame requests and frozen command traces, independent of polling/reconnect logs.
    pub(crate) frame_diagnostics: Mutex<VecDeque<DiagnosticLogEntry>>,
    /// Broadcast channel for pushing events to WebSocket clients.
    pub events: broadcast::Sender<String>,
    /// Monotonic event sequence for websocket consumers.
    pub event_seq: Arc<AtomicU64>,
    /// Ring-style log buffer (capped at [`LOG_BUFFER_CAP`] entries).
    pub log_buffer: Mutex<VecDeque<String>>,
    /// Recent WARN/ERROR entries (capped at [`ACTIVE_ERRORS_CAP`] entries).
    pub active_errors: Mutex<VecDeque<ActiveErrorEntry>>,
    /// Recent connection lifecycle events for bug reports and diagnostics.
    pub connection_events: Mutex<VecDeque<DiagnosticConnectionEvent>>,
    /// Panic reports loaded from disk at startup. Save-to-file keeps them;
    /// successful server submission deletes the included files.
    pub panic_reports: Mutex<Vec<StoredPanicReport>>,
    /// Optional runtime hook for applying settings side effects (for example
    /// reconfiguring the local API server in the desktop app).
    pub settings_applier: Mutex<Option<Arc<SettingsApplier>>>,
    /// Material presets for cut/engrave operations.
    pub material_presets: Mutex<Vec<MaterialPreset>>,
    /// User-defined G-code macros.
    pub macros: Mutex<Vec<MacroDefinition>>,
    /// Console log entries (sent/received G-code, capped at [`CONSOLE_LOG_CAP`]).
    pub console_log: Mutex<VecDeque<ConsoleEntry>>,
    /// Ephemeral runtime state that lives alongside the persisted
    /// `Project.optimization` block. Today this carries `current_position`
    /// (live machine work position captured at plan time when
    /// `StartFromMode::CurrentPosition` is active); future runtime-only
    /// fields land here. **Never persisted** — survives only for the
    /// lifetime of the machine session.
    pub optimization_runtime: Mutex<OptimizationRuntime>,
    /// Loaded art library documents (reusable design asset collections).
    pub art_libraries: Mutex<Vec<super::persist::LoadedArtLibrary>>,
    /// Pending art-library load/persistence warnings surfaced to the UI on the next fetch.
    pub art_library_warnings: Mutex<Vec<String>>,
    /// Notices for the user, such as a damaged settings file at startup or
    /// layers split while opening a project. The frontend takes them once.
    pub pending_notices: Mutex<Vec<String>>,
    /// Counts completed project saves, so an autosave written at the same
    /// time can tell that its recovery copy is already out of date.
    pub project_save_count: AtomicU64,
    /// Content-addressed cache for processed raster results (planner only).
    pub raster_cache: Arc<beambench_raster::cache::RasterCache>,
    /// Separate preview cache — avoids evicting planner entries with transient slider settings.
    pub preview_cache: Arc<beambench_raster::cache::RasterCache>,
    /// Staged decode+scale cache — shared between preview and planner for slider responsiveness.
    pub scaled_image_cache: Arc<beambench_raster::cache::ScaledImageCache>,
    /// Small LRU of decoded grayscale trace sources used by the trace dialog.
    pub trace_preview_source_cache: Mutex<TracePreviewSourceCache>,
    /// Latest frontend-owned trace preview request id used for cooperative cancellation.
    pub latest_trace_preview_request_id: AtomicU64,
    /// Latest frontend-owned image-adjustment preview id used to discard obsolete work.
    pub latest_adjust_preview_request_id: AtomicU64,
    /// Latest frontend-owned plan/preview request id used for cooperative cancellation.
    pub latest_planning_request_id: Arc<AtomicU64>,
    /// Separate counter for Start/Export builds, so a routine preview refresh
    /// never cancels them. `cancel_planning` bumps both.
    pub latest_job_planning_request_id: Arc<AtomicU64>,
    /// Serializes agent design transactions so two apply/dry-run requests cannot
    /// race through the same project snapshot.
    pub design_transaction_lock: Mutex<()>,
    /// Last accepted frontend-owned selection snapshot. This is advisory context
    /// for agents and never gates normal app or hardware commands.
    pub agent_selection: Mutex<Option<AgentSelectionSnapshot>>,
    /// Active unsupported-laser onboarding session (in-memory only).
    pub onboarding_session: Mutex<Option<crate::ops::onboarding::OnboardingSessionState>>,
    /// The last galvo setup read, kept outside the onboarding session so that
    /// closing the wizard cannot lose it before it is sent.
    pub last_galvo_setup: Mutex<Option<beambench_common::onboarding::GalvoSetupRecord>>,
    /// Recent galvo setup/handshake records indexed by `record_id` (bounded) so
    /// a report always attaches the exact board read the user clicked Send on.
    pub galvo_setup_history: Mutex<Vec<beambench_common::onboarding::GalvoSetupRecord>>,
    /// Runtime state for galvo external IO triggers and pin detection.
    pub galvo_io: Mutex<crate::ops::galvo_io::GalvoIoRuntime>,
    /// True while the background galvo IO monitor thread is running.
    pub galvo_io_monitor_running: AtomicBool,
    /// Ephemeral 2-point Print & Cut registration session state (never persisted;
    /// auto-cleared on project close/new/replace or workspace/bed change).
    pub print_and_cut: Mutex<crate::ops::print_and_cut::PrintAndCutSessionState>,
}

impl ServiceContext {
    pub fn new() -> Self {
        let (tx, _rx) = broadcast::channel(256);
        let art_library_state = super::persist::load_art_libraries();
        let (settings, settings_notices) = super::persist::load_settings_with_notices();
        let (material_presets, presets_notice) =
            super::persist::load_material_presets_with_notice();
        let (macros, macros_notice) = super::persist::load_macros_with_notice();
        let pending_notices = settings_notices
            .into_iter()
            .chain(presets_notice)
            .chain(macros_notice)
            .collect();
        Self {
            project: Mutex::new(None),
            project_edit_gate: Mutex::new(()),
            project_path: Mutex::new(None),
            project_file_stamp: Mutex::new(None),
            settings: Mutex::new(settings),
            settings_edit_gate: Mutex::new(()),
            plan_cache: Mutex::new(None),
            history: Mutex::new(ProjectHistory::default()),
            session: Mutex::new(None),
            controller_connection_gate: Mutex::new(()),
            lumos_monitor: Mutex::new(None),
            pending_controller_connection: Mutex::new(None),
            job: Mutex::new(None),
            job_resources: Mutex::new(Default::default()),
            job_recovery: Mutex::new(None),
            job_recovery_blocker: Mutex::new(None),
            job_recovery_last_check: Mutex::new(None),
            job_tick_loop_running: AtomicBool::new(false),
            shutting_down: Arc::new(AtomicBool::new(false)),
            macro_running: AtomicBool::new(false),
            macro_interrupt_requests: AtomicU64::new(0),
            active_jog: AtomicBool::new(false),
            emergency_stop_generation: Arc::new(AtomicU64::new(0)),
            failed_grbl_stop: Mutex::new(None),
            session_epoch: AtomicU64::new(0),
            document_epoch: AtomicU64::new(0),
            artwork_epoch: AtomicU64::new(0),
            xtool_stop_endpoint: Mutex::new(None),
            xtool_d1_serial_stop: Mutex::new(None),
            transport_stop_flag: Mutex::new(None),
            machine_coordinates_valid: AtomicBool::new(false),
            relative_frame_confirmation: Mutex::new(None),
            pending_relative_frame_confirmation: Mutex::new(None),
            fire_stop_generation: std::sync::atomic::AtomicU64::new(0),
            active_laser_fire: Mutex::new(None),
            discovery_state: Mutex::new(DiscoveryScanState::default()),
            e3_targets: Mutex::new(Default::default()),
            camera_devices_override: Mutex::new(None),
            camera_frames: Mutex::new(HashMap::new()),
            camera_recent_frames: Mutex::new(Vec::new()),
            camera_overlay_runtime: Mutex::new(HashMap::new()),
            camera_latest_capture_artifact: Mutex::new(None),
            camera_latest_render_artifact: Mutex::new(None),
            camera_agent_bridge_connected: AtomicBool::new(false),
            pending_camera_capture_request: Mutex::new(None),
            pending_camera_overlay_render_request: Mutex::new(None),
            focus_test: Arc::default(),
            height_draft: Mutex::new(None),
            pending_bsl_focus_frame: Mutex::new(None),
            last_job_progress: Mutex::new(None),
            last_terminal_job: Mutex::new(None),
            job_review: Mutex::new(None),
            job_receipts: Mutex::new(VecDeque::new()),
            previous_failed_job: Mutex::new(None),
            frame_diagnostics: Mutex::new(VecDeque::new()),
            events: tx,
            event_seq: Arc::new(AtomicU64::new(0)),
            log_buffer: Mutex::new(VecDeque::new()),
            active_errors: Mutex::new(VecDeque::new()),
            connection_events: Mutex::new(VecDeque::new()),
            panic_reports: Mutex::new(Vec::new()),
            settings_applier: Mutex::new(None),
            material_presets: Mutex::new(material_presets),
            macros: Mutex::new(macros),
            console_log: Mutex::new(VecDeque::new()),
            optimization_runtime: Mutex::new(OptimizationRuntime::default()),
            art_libraries: Mutex::new(art_library_state.libraries),
            art_library_warnings: Mutex::new(art_library_state.warnings),
            pending_notices: Mutex::new(pending_notices),
            project_save_count: AtomicU64::new(0),
            raster_cache: Arc::new(beambench_raster::cache::RasterCache::new(32)),
            preview_cache: Arc::new(beambench_raster::cache::RasterCache::new(16)),
            scaled_image_cache: Arc::new(beambench_raster::cache::ScaledImageCache::new(16)),
            trace_preview_source_cache: Mutex::new(TracePreviewSourceCache::default()),
            latest_trace_preview_request_id: AtomicU64::new(0),
            latest_adjust_preview_request_id: AtomicU64::new(0),
            latest_planning_request_id: Arc::new(AtomicU64::new(0)),
            latest_job_planning_request_id: Arc::new(AtomicU64::new(0)),
            design_transaction_lock: Mutex::new(()),
            agent_selection: Mutex::new(None),
            onboarding_session: Mutex::new(None),
            last_galvo_setup: Mutex::new(None),
            galvo_setup_history: Mutex::new(Vec::new()),
            galvo_io: Mutex::new(crate::ops::galvo_io::GalvoIoRuntime::default()),
            galvo_io_monitor_running: AtomicBool::new(false),
            print_and_cut: Mutex::new(crate::ops::print_and_cut::PrintAndCutSessionState::default()),
        }
    }

    pub fn with_settings(settings: AppSettings) -> Self {
        let (tx, _rx) = broadcast::channel(256);
        Self {
            project: Mutex::new(None),
            project_edit_gate: Mutex::new(()),
            project_path: Mutex::new(None),
            project_file_stamp: Mutex::new(None),
            settings: Mutex::new(settings),
            settings_edit_gate: Mutex::new(()),
            plan_cache: Mutex::new(None),
            history: Mutex::new(ProjectHistory::default()),
            session: Mutex::new(None),
            controller_connection_gate: Mutex::new(()),
            lumos_monitor: Mutex::new(None),
            pending_controller_connection: Mutex::new(None),
            job: Mutex::new(None),
            job_resources: Mutex::new(Default::default()),
            job_recovery: Mutex::new(None),
            job_recovery_blocker: Mutex::new(None),
            job_recovery_last_check: Mutex::new(None),
            job_tick_loop_running: AtomicBool::new(false),
            shutting_down: Arc::new(AtomicBool::new(false)),
            macro_running: AtomicBool::new(false),
            macro_interrupt_requests: AtomicU64::new(0),
            active_jog: AtomicBool::new(false),
            emergency_stop_generation: Arc::new(AtomicU64::new(0)),
            failed_grbl_stop: Mutex::new(None),
            session_epoch: AtomicU64::new(0),
            document_epoch: AtomicU64::new(0),
            artwork_epoch: AtomicU64::new(0),
            xtool_stop_endpoint: Mutex::new(None),
            xtool_d1_serial_stop: Mutex::new(None),
            transport_stop_flag: Mutex::new(None),
            machine_coordinates_valid: AtomicBool::new(false),
            relative_frame_confirmation: Mutex::new(None),
            pending_relative_frame_confirmation: Mutex::new(None),
            fire_stop_generation: std::sync::atomic::AtomicU64::new(0),
            active_laser_fire: Mutex::new(None),
            discovery_state: Mutex::new(DiscoveryScanState::default()),
            e3_targets: Mutex::new(Default::default()),
            camera_devices_override: Mutex::new(None),
            camera_frames: Mutex::new(HashMap::new()),
            camera_recent_frames: Mutex::new(Vec::new()),
            camera_overlay_runtime: Mutex::new(HashMap::new()),
            camera_latest_capture_artifact: Mutex::new(None),
            camera_latest_render_artifact: Mutex::new(None),
            camera_agent_bridge_connected: AtomicBool::new(false),
            pending_camera_capture_request: Mutex::new(None),
            pending_camera_overlay_render_request: Mutex::new(None),
            focus_test: Arc::default(),
            height_draft: Mutex::new(None),
            pending_bsl_focus_frame: Mutex::new(None),
            last_job_progress: Mutex::new(None),
            last_terminal_job: Mutex::new(None),
            job_review: Mutex::new(None),
            job_receipts: Mutex::new(VecDeque::new()),
            previous_failed_job: Mutex::new(None),
            frame_diagnostics: Mutex::new(VecDeque::new()),
            events: tx,
            event_seq: Arc::new(AtomicU64::new(0)),
            log_buffer: Mutex::new(VecDeque::new()),
            active_errors: Mutex::new(VecDeque::new()),
            connection_events: Mutex::new(VecDeque::new()),
            panic_reports: Mutex::new(Vec::new()),
            settings_applier: Mutex::new(None),
            material_presets: Mutex::new(Vec::new()),
            macros: Mutex::new(Vec::new()),
            console_log: Mutex::new(VecDeque::new()),
            optimization_runtime: Mutex::new(OptimizationRuntime::default()),
            art_libraries: Mutex::new(Vec::new()),
            art_library_warnings: Mutex::new(Vec::new()),
            pending_notices: Mutex::new(Vec::new()),
            project_save_count: AtomicU64::new(0),
            raster_cache: Arc::new(beambench_raster::cache::RasterCache::new(32)),
            preview_cache: Arc::new(beambench_raster::cache::RasterCache::new(16)),
            scaled_image_cache: Arc::new(beambench_raster::cache::ScaledImageCache::new(16)),
            trace_preview_source_cache: Mutex::new(TracePreviewSourceCache::default()),
            latest_trace_preview_request_id: AtomicU64::new(0),
            latest_adjust_preview_request_id: AtomicU64::new(0),
            latest_planning_request_id: Arc::new(AtomicU64::new(0)),
            latest_job_planning_request_id: Arc::new(AtomicU64::new(0)),
            design_transaction_lock: Mutex::new(()),
            agent_selection: Mutex::new(None),
            onboarding_session: Mutex::new(None),
            last_galvo_setup: Mutex::new(None),
            galvo_setup_history: Mutex::new(Vec::new()),
            galvo_io: Mutex::new(crate::ops::galvo_io::GalvoIoRuntime::default()),
            galvo_io_monitor_running: AtomicBool::new(false),
            print_and_cut: Mutex::new(crate::ops::print_and_cut::PrintAndCutSessionState::default()),
        }
    }

    /// Push a formatted log line into the buffer, evicting the oldest entry
    /// when the buffer exceeds [`LOG_BUFFER_CAP`].
    pub fn push_log(&self, line: String) {
        if let Ok(mut buf) = self.log_buffer.lock() {
            buf.push_back(line);
            if buf.len() > LOG_BUFFER_CAP {
                buf.pop_front();
            }
        }
    }

    pub(crate) fn record_frame_diagnostic(&self, stage: &str, payload: serde_json::Value) {
        let level = if stage == "rejected" { "WARN" } else { "INFO" };
        self.record_diagnostic("beambench::frame", level, stage, payload);
    }

    /// Keep a note for a later bug report about a machine Beam Bench has not
    /// been run on: what it was sent, what it answered and what setup found.
    /// Its owner cannot be expected to tell us, so the report has to.
    pub(crate) fn record_support_diagnostic(
        &self,
        target: &str,
        stage: &str,
        payload: serde_json::Value,
    ) {
        let level = if stage == "failed" { "WARN" } else { "INFO" };
        self.record_diagnostic(target, level, stage, payload);
    }

    fn record_diagnostic(
        &self,
        target: &str,
        level: &str,
        stage: &str,
        payload: serde_json::Value,
    ) {
        let message = serde_json::json!({ "stage": stage, "context": payload }).to_string();
        // Keep diagnostic-only memory bounded even for oversized custom commands/errors.
        let message = if message.len() > 32 * 1024 {
            serde_json::json!({
                "stage": stage, "truncated": true,
                "excerpt": message.chars().take(4 * 1024).collect::<String>(),
            })
            .to_string()
        } else {
            message
        };
        if let Ok(mut entries) = self.frame_diagnostics.lock() {
            entries.push_back(DiagnosticLogEntry {
                ts: Utc::now().to_rfc3339(),
                level: level.into(),
                target: target.into(),
                message,
            });
            while entries.len() > FRAME_DIAGNOSTICS_CAP
                || entries
                    .iter()
                    .map(|entry| entry.message.len())
                    .sum::<usize>()
                    > FRAME_DIAGNOSTICS_BYTES_CAP
            {
                entries.pop_front();
            }
        }
    }

    /// Push an error/warning entry, evicting the oldest when the list
    /// exceeds [`ACTIVE_ERRORS_CAP`].
    pub fn push_error(&self, line: String) {
        self.push_error_at(line, Utc::now());
    }

    /// Push an error/warning entry with an explicit timestamp.
    pub fn push_error_at(&self, line: String, ts: DateTime<Utc>) {
        if let Ok(mut errs) = self.active_errors.lock() {
            errs.push_back(ActiveErrorEntry { ts, line });
            if errs.len() > ACTIVE_ERRORS_CAP {
                errs.pop_front();
            }
        }
    }

    pub fn push_connection_event(
        &self,
        stage: impl Into<String>,
        port_name: Option<String>,
        baud_rate: Option<u32>,
        message: Option<String>,
        error: Option<String>,
    ) {
        let error_code = error.as_deref().and_then(connection_error_code);
        self.push_connection_event_entry(DiagnosticConnectionEvent {
            ts: Utc::now().to_rfc3339(),
            stage: stage.into(),
            error_code,
            port_name,
            baud_rate,
            transport_kind: None,
            vendor_id: None,
            product_id: None,
            usb_driver: None,
            message,
            error,
        });
    }

    pub fn push_udp_connection_event(
        &self,
        stage: impl Into<String>,
        endpoint: String,
        message: Option<String>,
        error: Option<String>,
    ) {
        let error_code = error.as_deref().and_then(connection_error_code);
        self.push_connection_event_entry(DiagnosticConnectionEvent {
            ts: Utc::now().to_rfc3339(),
            stage: stage.into(),
            error_code,
            port_name: Some(endpoint),
            baud_rate: None,
            transport_kind: Some("udp".to_owned()),
            vendor_id: None,
            product_id: None,
            usb_driver: None,
            message,
            error,
        });
    }

    pub fn push_endpoint_connection_event(
        &self,
        stage: &str,
        endpoint: &ControllerConnectionEndpoint,
        message: Option<String>,
        error: Option<String>,
    ) {
        self.push_connection_event_entry(DiagnosticConnectionEvent {
            ts: Utc::now().to_rfc3339(),
            stage: stage.to_owned(),
            error_code: error.as_deref().and_then(connection_error_code),
            port_name: Some(endpoint.display_name()),
            baud_rate: endpoint.baud_rate(),
            transport_kind: serde_json::to_value(endpoint.transport_kind())
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned)),
            vendor_id: None,
            product_id: None,
            usb_driver: None,
            message,
            error,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_usb_connection_event(
        &self,
        stage: impl Into<String>,
        device_id: String,
        vendor_id: u16,
        product_id: u16,
        usb_driver: Option<String>,
        message: Option<String>,
        error_code: Option<String>,
        error: Option<String>,
    ) {
        self.push_connection_event_entry(DiagnosticConnectionEvent {
            ts: Utc::now().to_rfc3339(),
            stage: stage.into(),
            error_code,
            port_name: Some(device_id),
            baud_rate: None,
            transport_kind: Some("usb".to_owned()),
            vendor_id: Some(format!("0x{vendor_id:04x}")),
            product_id: Some(format!("0x{product_id:04x}")),
            usb_driver,
            message,
            error,
        });
    }

    pub(crate) fn push_connection_event_entry(&self, event: DiagnosticConnectionEvent) {
        if let Ok(mut events) = self.connection_events.lock() {
            events.push_back(event);
            while events.len() > CONNECTION_EVENTS_CAP {
                events.pop_front();
            }
        }
    }

    pub fn recent_connection_events(&self) -> Vec<DiagnosticConnectionEvent> {
        self.connection_events
            .lock()
            .map(|events| events.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn set_panic_reports(&self, reports: Vec<StoredPanicReport>) {
        if let Ok(mut guard) = self.panic_reports.lock() {
            *guard = reports;
        }
    }

    pub fn recent_panic_reports(&self) -> Vec<StoredPanicReport> {
        self.panic_reports
            .lock()
            .map(|reports| reports.clone())
            .unwrap_or_default()
    }

    pub fn cleanup_tracked_camera_frame_files(&self) -> usize {
        let Ok(mut frames) = self.camera_frames.lock() else {
            return 0;
        };
        let mut recent = self
            .camera_recent_frames
            .lock()
            .map(|mut recent| std::mem::take(&mut *recent))
            .unwrap_or_default();
        let mut deleted = 0usize;
        for (_, frame) in frames.drain().chain(recent.drain(..)) {
            if frame.file_path.is_empty() {
                continue;
            }
            if std::fs::remove_file(&frame.file_path).is_ok() {
                deleted += 1;
            }
        }
        deleted
    }

    /// Emit a JSON event to all connected WebSocket clients.
    /// Silently ignores send failures (no subscribers).
    pub fn next_event_id(&self) -> u64 {
        self.event_seq.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn build_event(
        &self,
        event_type: &str,
        payload: serde_json::Value,
    ) -> ServiceEventEnvelope {
        ServiceEventEnvelope {
            id: self.next_event_id(),
            event_type: event_type.to_string(),
            timestamp: crate::events::timestamp(),
            payload,
        }
    }

    pub fn event_message(&self, event_type: &str, payload: serde_json::Value) -> String {
        self.build_event(event_type, payload).to_json()
    }

    /// A way to emit events from a thread that outlives this borrow, with
    /// ids from the same sequence.
    pub(crate) fn event_emitter(&self) -> impl Fn(&str, serde_json::Value) + Send + 'static {
        let events = self.events.clone();
        let seq = Arc::clone(&self.event_seq);
        move |event_type, payload| {
            let event = ServiceEventEnvelope {
                id: seq.fetch_add(1, Ordering::Relaxed) + 1,
                event_type: event_type.to_string(),
                timestamp: crate::events::timestamp(),
                payload,
            };
            let _ = events.send(event.to_json());
        }
    }

    pub fn emit_event(&self, event_type: &str, payload: serde_json::Value) {
        let msg = self.event_message(event_type, payload);
        // Ignore error — means no active subscribers
        let _ = self.events.send(msg);
    }

    /// Capture the current project state before a mutation so undo/redo is
    /// owned by the shared service layer instead of a frontend snapshot stack.
    pub fn push_project_undo_snapshot(&self, project: &Project) -> Result<(), String> {
        let mut history = self
            .history
            .lock()
            .map_err(|e| format!("Failed to lock history: {e}"))?;
        history.push_snapshot(project);
        Ok(())
    }

    /// Clear the poison a panic left on the machine-control locks. Returns
    /// whether any lock needed it.
    ///
    /// A poisoned lock fails every later `lock()`, which would turn one crash
    /// into a machine that cannot be stopped from the app. Every stop path
    /// calls this first: reaching the controller matters more than the state
    /// a crashed operation left behind, and the stop paths discard that state.
    pub(crate) fn recover_machine_locks(&self) -> bool {
        let mut recovered = false;
        macro_rules! clear_poison {
            ($($lock:ident),+ $(,)?) => {$(
                if self.$lock.is_poisoned() {
                    self.$lock.clear_poison();
                    recovered = true;
                }
            )+};
        }
        clear_poison!(
            session,
            job,
            job_resources,
            job_recovery,
            job_recovery_blocker,
            job_recovery_last_check,
            active_laser_fire,
            controller_connection_gate,
            pending_controller_connection,
            xtool_stop_endpoint,
            xtool_d1_serial_stop,
            transport_stop_flag,
            relative_frame_confirmation,
            pending_relative_frame_confirmation,
            last_job_progress,
            last_terminal_job,
            job_receipts,
            job_review,
            previous_failed_job,
            frame_diagnostics,
            optimization_runtime,
            settings,
            settings_edit_gate,
            active_errors,
            connection_events,
            console_log,
            log_buffer,
        );
        if recovered {
            tracing::error!(
                "Recovered machine locks after an internal crash so the machine can still be stopped"
            );
        }
        recovered
    }

    /// Serialize every change to the settings.
    ///
    /// A preference change reads the settings, applies side effects that can
    /// take a second or more, then stores its result. Any writer that slipped
    /// in between would be overwritten by that stored copy. Every writer
    /// therefore holds this gate for its read-change-store. Take it before
    /// the settings lock, never while holding it, and do not hold it across
    /// a call into another settings writer.
    pub fn lock_settings_edits(&self) -> std::sync::MutexGuard<'_, ()> {
        self.settings_edit_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Always acquire this before project/history locks when writing the document.
    pub(crate) fn lock_project_edits(&self) -> std::sync::MutexGuard<'_, ()> {
        self.project_edit_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Serialize an edit with document replacement, save and undo, and restore
    /// both document and history on failure. Long searches belong outside this
    /// section; only their stale check and commit need an atomic edit.
    pub fn atomic_edit<T, E: From<ServiceError>>(
        &self,
        edit: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let _edit_guard = self.lock_project_edits();
        self.project.clear_poison();
        self.history.clear_poison();
        let before = self
            .project
            .lock()
            .map_err(|e| {
                E::from(ServiceError::internal(format!(
                    "Failed to lock project: {e}"
                )))
            })?
            .clone();
        self.history
            .lock()
            .map_err(|e| {
                E::from(ServiceError::internal(format!(
                    "Failed to lock history: {e}"
                )))
            })?
            .begin_edit();
        let mut result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(edit)) {
            Ok(result) => result,
            Err(_) => {
                self.project.clear_poison();
                self.history.clear_poison();
                Err(ServiceError::internal(
                    "[edit_internal_error] This edit hit an internal error and was undone. Your project is unchanged; please report this.",
                ).into())
            }
        };
        let mut project = self.project.lock().unwrap_or_else(|e| e.into_inner());
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        if result.is_ok()
            && history.has_edit_snapshot()
            && let Some(project) = project.as_mut()
        {
            // A group stores its frame separately from the artwork inside it.
            // Refit the frames here, after every edit, so no operation has to
            // remember to do it and the frame cannot drift from the artwork.
            beambench_core::operations::refresh_group_bounds(project);
        }
        if result.is_ok()
            && history.has_edit_snapshot()
            && project
                .as_ref()
                .and_then(Project::first_non_finite_object)
                .is_some()
        {
            result = Err(ServiceError::invalid_input(
                "[edit_invalid_geometry] This change would move or size an object outside the range Beam Bench can store, so it was not applied.",
            ).into());
        }
        if result.is_err() {
            *project = before;
            history.rollback_edit();
        } else {
            if history.has_edit_snapshot() {
                self.artwork_epoch.fetch_add(1, Ordering::AcqRel);
            }
            history.commit_edit(before);
        }
        result
    }

    pub fn clear_project_history(&self) -> Result<(), String> {
        let mut history = self
            .history
            .lock()
            .map_err(|e| format!("Failed to lock history: {e}"))?;
        history.clear();
        Ok(())
    }

    pub fn undo_state(&self) -> Result<UndoState, String> {
        let history = self
            .history
            .lock()
            .map_err(|e| format!("Failed to lock history: {e}"))?;
        Ok(history.state())
    }

    pub fn set_settings_applier<F>(&self, applier: F) -> Result<(), String>
    where
        F: Fn(Option<&AppSettings>, &AppSettings) -> Result<(), String> + Send + Sync + 'static,
    {
        let mut guard = self
            .settings_applier
            .lock()
            .map_err(|e| format!("Failed to lock settings_applier: {e}"))?;
        *guard = Some(Arc::new(applier));
        Ok(())
    }

    /// `previous` is absent at startup and otherwise describes the settings
    /// whose effects are being replaced, including during rollback.
    pub fn apply_settings_side_effects(
        &self,
        previous: Option<&AppSettings>,
        settings: &AppSettings,
    ) -> Result<(), String> {
        let applier = self
            .settings_applier
            .lock()
            .map_err(|e| format!("Failed to lock settings_applier: {e}"))?
            .clone();
        if let Some(applier) = applier {
            applier(previous, settings)?;
        }
        Ok(())
    }

    // --- Material Presets CRUD ---

    pub fn get_materials(&self) -> Result<Vec<MaterialPreset>, String> {
        let presets = self
            .material_presets
            .lock()
            .map_err(|e| format!("Failed to lock material_presets: {e}"))?;
        Ok(presets.clone())
    }

    pub fn save_material(&self, preset: MaterialPreset) -> Result<(), String> {
        let mut presets = self
            .material_presets
            .lock()
            .map_err(|e| format!("Failed to lock material_presets: {e}"))?;

        // Update existing or insert new
        if let Some(existing) = presets.iter_mut().find(|p| p.id == preset.id) {
            *existing = preset;
        } else {
            presets.push(preset);
        }

        Ok(())
    }

    pub fn replace_materials(&self, presets: Vec<MaterialPreset>) -> Result<(), String> {
        let mut stored = self
            .material_presets
            .lock()
            .map_err(|e| format!("Failed to lock material_presets: {e}"))?;
        *stored = presets;
        Ok(())
    }

    pub fn delete_material(&self, id: Uuid) -> Result<(), String> {
        let mut presets = self
            .material_presets
            .lock()
            .map_err(|e| format!("Failed to lock material_presets: {e}"))?;
        presets.retain(|p| p.id != id);
        Ok(())
    }

    // --- Macro Definitions CRUD ---

    pub fn get_macros(&self) -> Result<Vec<MacroDefinition>, String> {
        let macros = self
            .macros
            .lock()
            .map_err(|e| format!("Failed to lock macros: {e}"))?;
        Ok(macros.clone())
    }

    pub fn save_macro(&self, m: MacroDefinition) -> Result<(), String> {
        let mut macros = self
            .macros
            .lock()
            .map_err(|e| format!("Failed to lock macros: {e}"))?;

        // Update existing or insert new
        if let Some(existing) = macros.iter_mut().find(|mac| mac.id == m.id) {
            *existing = m;
        } else {
            macros.push(m);
        }

        Ok(())
    }

    pub fn replace_macros(&self, macros: Vec<MacroDefinition>) -> Result<(), String> {
        let mut stored = self
            .macros
            .lock()
            .map_err(|e| format!("Failed to lock macros: {e}"))?;
        *stored = macros;
        Ok(())
    }

    pub fn delete_macro(&self, id: Uuid) -> Result<(), String> {
        let mut macros = self
            .macros
            .lock()
            .map_err(|e| format!("Failed to lock macros: {e}"))?;
        macros.retain(|m| m.id != id);
        Ok(())
    }

    // --- Console Log ---

    pub fn get_console_log(&self, limit: usize) -> Result<Vec<ConsoleEntry>, String> {
        self.sync_session_console_log()?;
        let log = self
            .console_log
            .lock()
            .map_err(|e| format!("Failed to lock console_log: {e}"))?;

        // Return the last `limit` entries
        let start = log.len().saturating_sub(limit);
        Ok(log.iter().skip(start).cloned().collect())
    }

    fn sync_session_console_log(&self) -> Result<(), String> {
        // A busy job lock means a job is being prepared or a macro is waiting
        // on the controller. Either way this must neither wait for the lock
        // nor read the controller's replies.
        let job_active = match self.job.try_lock() {
            Ok(job) => job.is_some(),
            Err(std::sync::TryLockError::WouldBlock) => true,
            Err(std::sync::TryLockError::Poisoned(e)) => {
                return Err(format!("Failed to lock job: {e}"));
            }
        } || self.macro_running.load(Ordering::Acquire);
        let mut session = self
            .session
            .lock()
            .map_err(|e| format!("Failed to lock session: {e}"))?;
        let Some(session) = session.as_mut() else {
            return Ok(());
        };

        // During a job, only the streamer may consume controller responses;
        // polling here would steal acknowledgements from its byte accounting.
        if !job_active {
            let _ = session.poll();
        }
        let mut session_entries = session.console_entries(CONSOLE_LOG_CAP);

        // Session logs are newest-first. The desktop console expects chronological
        // order, and the service log retains entries across panel close/reopen.
        session_entries.reverse();
        if session_entries.is_empty() {
            return Ok(());
        }

        let mut log = self
            .console_log
            .lock()
            .map_err(|e| format!("Failed to lock console_log: {e}"))?;
        if log.back() == session_entries.last() {
            return Ok(());
        }

        let first_new = session_entries
            .iter()
            .rposition(|entry| log.iter().any(|existing| existing == entry))
            .map_or(0, |index| index + 1);
        for entry in session_entries.into_iter().skip(first_new) {
            log.push_back(entry);
            if log.len() > CONSOLE_LOG_CAP {
                log.pop_front();
            }
        }
        Ok(())
    }

    pub fn clear_console_log(&self) -> Result<(), String> {
        {
            let mut session = self
                .session
                .lock()
                .map_err(|e| format!("Failed to lock session: {e}"))?;
            if let Some(session) = session.as_mut() {
                session.clear_console_entries();
            }
        }
        self.console_log
            .lock()
            .map_err(|e| format!("Failed to lock console_log: {e}"))?
            .clear();
        Ok(())
    }

    pub fn send_gcode_line(&self, line: &str) -> Result<(), String> {
        // One line means one command. A line break would send a second
        // command that the checks made on this text did not read.
        // A tab is ordinary spacing in pasted G-code.
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return Err(
                "G-code must be one line with no line breaks or control characters.".to_string(),
            );
        }
        // A macro is waiting on the controller's replies line by line. A
        // line sent in between would have its reply counted for the macro.
        if self.macro_running.load(Ordering::Acquire) {
            return Err(format!(
                "[{}] A macro is running. Wait for it to finish, or stop it with Emergency Stop.",
                crate::ops::machine::MACRO_RUNNING_CODE
            ));
        }
        // Raw G-code (console, macros, API) must never be injected while a job
        // is streaming: it bypasses the streamer's byte-budget accounting and
        // desyncs ack tracking against GRBL's 128-byte RX buffer.
        {
            let job = self
                .job
                .lock()
                .map_err(|e| format!("Failed to lock job: {e}"))?;
            if job.is_some() {
                return Err(
                    "Cannot send G-code while a job is active. Cancel the job or wait for it to finish first."
                        .to_string(),
                );
            }
        }

        {
            let mut session = self
                .session
                .lock()
                .map_err(|e| format!("Failed to lock session: {e}"))?;
            let Some(session) = session.as_mut() else {
                return Err("[machine_not_connected] No active machine session".to_string());
            };
            match session {
                crate::runtime::MachineSessionHandle::Grbl(grbl) => {
                    grbl.send_command(line)
                        .map_err(|e| format!("Failed to send command: {e}"))?;
                }
                _ => {
                    return Err("Only GRBL sessions support sending arbitrary G-code".to_string());
                }
            }
        }

        // GrblSession records the sent line. Synchronize that authoritative
        // entry instead of creating a second service-side copy.
        self.sync_session_console_log()?;
        Ok(())
    }

    // --- Material Application ---

    pub fn apply_material(
        &self,
        preset_id: Uuid,
        layer_id: LayerId,
        project: &mut Project,
    ) -> Result<MaterialApplyResponse, String> {
        use beambench_core::OperationType;

        let presets = self
            .material_presets
            .lock()
            .map_err(|e| format!("Failed to lock material_presets: {e}"))?;

        let preset = presets
            .iter()
            .find(|p| p.id == preset_id)
            .ok_or_else(|| format!("Material preset {preset_id} not found"))?
            .clone();
        drop(presets);

        let index = project
            .layers
            .iter()
            .position(|layer| layer.id == layer_id)
            .ok_or_else(|| format!("Layer {layer_id} not found"))?;
        let layer = &project.layers[index];
        if layer.is_tool_layer {
            return Err("Tool layers do not support material presets".to_string());
        }
        let images = crate::ops::image_layers::layer_images(project, layer_id);

        let mut warnings = Vec::new();
        let mut updated = layer.clone();
        if preset.entries.is_empty() {
            if layer.entries.len() > 1 {
                warnings.push(MaterialApplyWarning {
                    code: MaterialApplyWarningCode::MultiEntryLayerTargetedPrimary,
                    message: "Material preset applied to the primary sub-layer only".to_string(),
                });
            }
            let (entry, entry_warnings) =
                crate::material_apply::apply_material_to_entry(&preset, layer.primary_entry());
            warnings.extend(entry_warnings);
            *updated.primary_entry_mut() = entry;
        } else {
            if preset.entries.len() > 11
                || preset
                    .entries
                    .iter()
                    .any(|e| e.operation == OperationType::Tool)
            {
                return Err("Material recipes must contain at most 11 non-tool sub-layers".into());
            }
            if images.present
                && !preset
                    .entries
                    .iter()
                    .any(|entry| entry.operation == OperationType::Image)
            {
                return Err(
                    "This layer contains images. Choose a material preset with an Image operation."
                        .into(),
                );
            }
            // A recipe replaces the complete stack, with fresh IDs on each application.
            beambench_core::validate_global_passes(preset.global_passes)?;
            beambench_core::validate_focus_step(preset.focus_step_mm)?;
            updated.global_passes = preset.global_passes;
            updated.focus_step_mm = preset.focus_step_mm;
            updated.entries = preset
                .entries
                .into_iter()
                .map(|entry| entry.into_entry())
                .collect();
        }
        crate::material_apply::preserve_image_settings(
            &layer.entries,
            &mut updated.entries,
            images.present,
            images.inverted,
            &mut warnings,
        );
        let targeted_entry_id = updated.primary_entry().id;

        // Validate before changing undo history. Both desktop and API use this path.
        self.push_project_undo_snapshot(project)?;
        let old_rs = layer.entries[layer.image_entry_index()]
            .raster_settings
            .clone();
        let new_rs = updated.entries[updated.image_entry_index()]
            .raster_settings
            .clone();
        project.layers[index] = updated;
        if let Some(new_rs) = new_rs {
            crate::ops::project::sync_passthrough_bounds(
                project,
                layer_id,
                old_rs.as_ref(),
                &new_rs,
            );
        }
        project.dirty = true;

        Ok(MaterialApplyResponse {
            applied_layer_id: layer_id,
            targeted_entry_id,
            warnings,
        })
    }

    /// Transient preset application — pure path used by quality-test dialogs.
    ///
    /// Looks up the preset by id, applies it to a caller-supplied seed entry, returns the updated
    /// entry plus warnings. Does not touch any project state, plan cache, undo, or events.
    pub fn apply_preset_to_seed(
        &self,
        preset_id: Uuid,
        seed: CutEntry,
    ) -> Result<(CutEntry, Vec<MaterialApplyWarning>), String> {
        let presets = self
            .material_presets
            .lock()
            .map_err(|e| format!("Failed to lock material_presets: {e}"))?;
        let preset = presets
            .iter()
            .find(|p| p.id == preset_id)
            .ok_or_else(|| format!("Material preset {preset_id} not found"))?
            .clone();
        drop(presets);
        Ok(crate::material_apply::apply_material_to_entry(
            &preset, &seed,
        ))
    }

    // --- Art Library CRUD ---

    fn queue_art_library_warning(&self, warning: impl Into<String>) -> Result<(), String> {
        let mut warnings = self
            .art_library_warnings
            .lock()
            .map_err(|e| format!("Failed to lock art_library_warnings: {e}"))?;
        warnings.push(warning.into());
        Ok(())
    }

    fn persist_art_library_manifest(
        &self,
        libraries: &[super::persist::LoadedArtLibrary],
    ) -> Result<(), String> {
        let manifest = super::persist::ArtLibraryManifest {
            format_version: beambench_core::ART_LIBRARY_FORMAT_VERSION.to_string(),
            loaded_paths: libraries
                .iter()
                .map(|library| library.path.clone())
                .collect(),
        };
        super::persist::save_art_library_manifest(&manifest)
    }

    fn persist_loaded_art_library(
        &self,
        library: &mut super::persist::LoadedArtLibrary,
    ) -> Result<(), String> {
        match super::persist::save_art_library_document(&library.path, &library.document) {
            Ok(()) => {
                library.save_error = None;
                Ok(())
            }
            Err(err) => {
                library.save_error = Some(err.clone());
                self.queue_art_library_warning(format!(
                    "Failed to save art library {}: {err}",
                    library.path.display()
                ))?;
                Ok(())
            }
        }
    }

    pub fn get_art_libraries(&self) -> Result<super::persist::ArtLibraryLoadState, String> {
        let libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?
            .clone();
        let warnings = {
            let mut guard = self
                .art_library_warnings
                .lock()
                .map_err(|e| format!("Failed to lock art_library_warnings: {e}"))?;
            std::mem::take(&mut *guard)
        };
        Ok(super::persist::ArtLibraryLoadState {
            libraries: libs,
            warnings,
        })
    }

    pub fn create_art_library(
        &self,
        path: PathBuf,
        name: &str,
    ) -> Result<super::persist::LoadedArtLibrary, String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        if libs.iter().any(|l| l.path == path) {
            return Err(format!(
                "Library path '{}' is already loaded",
                path.display()
            ));
        }
        let document = ArtLibraryDocument::new(name);
        super::persist::save_art_library_document(&path, &document)?;
        let library = super::persist::LoadedArtLibrary {
            document,
            path,
            save_error: None,
        };
        libs.push(library.clone());
        self.persist_art_library_manifest(&libs)?;
        Ok(library)
    }

    pub fn load_art_library(
        &self,
        path: PathBuf,
    ) -> Result<super::persist::LoadedArtLibrary, String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        if let Some(existing) = libs.iter().find(|library| library.path == path) {
            return Ok(existing.clone());
        }

        let mut document = super::persist::load_art_library_document(&path)?;
        let mut save_error = None;
        if libs
            .iter()
            .any(|library| library.document.library_id == document.library_id)
        {
            document.library_id = Uuid::new_v4();
            match super::persist::save_art_library_document(&path, &document) {
                Ok(()) => self.queue_art_library_warning(format!(
                    "Detected duplicate library id in {}, assigned a new id and saved it.",
                    path.display()
                ))?,
                Err(err) => {
                    save_error = Some(err.clone());
                    self.queue_art_library_warning(format!(
                        "Detected duplicate library id in {} but failed to persist the new id: {err}",
                        path.display()
                    ))?;
                }
            }
        }

        let library = super::persist::LoadedArtLibrary {
            document,
            path,
            save_error,
        };
        libs.push(library.clone());
        self.persist_art_library_manifest(&libs)?;
        Ok(library)
    }

    pub fn unload_art_library(&self, library_id: Uuid) -> Result<(), String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        libs.retain(|library| library.document.library_id != library_id);
        self.persist_art_library_manifest(&libs)
    }

    pub fn save_art_library_as(
        &self,
        library_id: Uuid,
        path: PathBuf,
    ) -> Result<super::persist::LoadedArtLibrary, String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        if libs
            .iter()
            .any(|library| library.path == path && library.document.library_id != library_id)
        {
            return Err(format!(
                "Library path '{}' is already loaded",
                path.display()
            ));
        }
        let idx = libs
            .iter()
            .position(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;
        let updated = {
            let library = &mut libs[idx];
            super::persist::save_art_library_document(&path, &library.document)?;
            library.path = path;
            library.save_error = None;
            library.clone()
        };
        self.persist_art_library_manifest(&libs)?;
        Ok(updated)
    }

    pub fn delete_art_library(&self, library_id: Uuid) -> Result<(), String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let Some(idx) = libs
            .iter()
            .position(|library| library.document.library_id == library_id)
        else {
            return Err(format!("Library '{library_id}' not found"));
        };
        let path = libs[idx].path.clone();
        super::persist::delete_art_library_document(&path)?;
        libs.remove(idx);
        self.persist_art_library_manifest(&libs)
    }

    pub fn rename_art_library(
        &self,
        library_id: Uuid,
        name: &str,
    ) -> Result<super::persist::LoadedArtLibrary, String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let library = libs
            .iter_mut()
            .find(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;
        library.document.name = name.to_string();
        self.persist_loaded_art_library(library)?;
        Ok(library.clone())
    }

    pub fn add_art_library_item(
        &self,
        library_id: Uuid,
        item: ArtLibraryItem,
    ) -> Result<super::persist::LoadedArtLibrary, String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let library = libs
            .iter_mut()
            .find(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;
        library.document.items.push(item);
        self.persist_loaded_art_library(library)?;
        Ok(library.clone())
    }

    pub fn add_art_library_item_dedupe_external(
        &self,
        library_id: Uuid,
        item: ArtLibraryItem,
    ) -> Result<(ArtLibraryItem, bool), String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let library = libs
            .iter_mut()
            .find(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;

        if let Some(existing) = library.document.items.iter().find(|existing| {
            // Only external-file items dedupe by stored source bytes. Snapshot
            // payloads are intentionally excluded from this check.
            existing.kind == ArtLibraryItemKind::ExternalFile
                && existing.media_type == item.media_type
                && existing.data == item.data
        }) {
            return Ok((existing.clone(), true));
        }

        library.document.items.push(item.clone());
        self.persist_loaded_art_library(library)?;
        Ok((item, false))
    }

    pub fn find_duplicate_art_library_external_item(
        &self,
        library_id: Uuid,
        media_type: &str,
        data: &str,
    ) -> Result<Option<ArtLibraryItem>, String> {
        let libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let library = libs
            .iter()
            .find(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;
        Ok(library
            .document
            .items
            .iter()
            .find(|item| {
                // Only external-file items dedupe by stored source bytes. Snapshot
                // payloads are intentionally excluded from this check.
                item.kind == ArtLibraryItemKind::ExternalFile
                    && item.media_type == media_type
                    && item.data == data
            })
            .cloned())
    }

    pub fn rename_art_library_item(
        &self,
        library_id: Uuid,
        item_id: Uuid,
        name: &str,
    ) -> Result<super::persist::LoadedArtLibrary, String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let library = libs
            .iter_mut()
            .find(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;
        let item = library
            .document
            .items
            .iter_mut()
            .find(|item| item.id == item_id)
            .ok_or_else(|| format!("Item '{item_id}' not found"))?;
        item.name = name.to_string();
        self.persist_loaded_art_library(library)?;
        Ok(library.clone())
    }

    pub fn commit_art_library_thumbnail(
        &self,
        library_id: Uuid,
        item_id: Uuid,
        thumbnail: Option<String>,
    ) -> Result<super::persist::LoadedArtLibrary, String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let library = libs
            .iter_mut()
            .find(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;
        let item = library
            .document
            .items
            .iter_mut()
            .find(|item| item.id == item_id)
            .ok_or_else(|| format!("Item '{item_id}' not found"))?;
        item.thumbnail = thumbnail;
        self.persist_loaded_art_library(library)?;
        Ok(library.clone())
    }

    pub fn remove_art_library_item(
        &self,
        library_id: Uuid,
        item_id: uuid::Uuid,
    ) -> Result<super::persist::LoadedArtLibrary, String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let library = libs
            .iter_mut()
            .find(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;
        library.document.items.retain(|item| item.id != item_id);
        self.persist_loaded_art_library(library)?;
        Ok(library.clone())
    }

    pub fn copy_art_library_item(
        &self,
        source_library_id: Uuid,
        item_id: Uuid,
        target_library_id: Uuid,
        remove_source: bool,
    ) -> Result<(), String> {
        let mut libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let source_idx = libs
            .iter()
            .position(|library| library.document.library_id == source_library_id)
            .ok_or_else(|| format!("Library '{source_library_id}' not found"))?;
        let target_idx = libs
            .iter()
            .position(|library| library.document.library_id == target_library_id)
            .ok_or_else(|| format!("Library '{target_library_id}' not found"))?;
        if source_idx == target_idx {
            return Ok(());
        }

        let source_item = libs[source_idx]
            .document
            .items
            .iter()
            .find(|item| item.id == item_id)
            .cloned()
            .ok_or_else(|| format!("Item '{item_id}' not found"))?;
        let mut copied = source_item;
        copied.id = Uuid::new_v4();
        libs[target_idx].document.items.push(copied);
        self.persist_loaded_art_library(&mut libs[target_idx])?;
        if remove_source {
            libs[source_idx]
                .document
                .items
                .retain(|item| item.id != item_id);
            self.persist_loaded_art_library(&mut libs[source_idx])?;
        }
        Ok(())
    }

    pub fn art_library_item(
        &self,
        library_id: Uuid,
        item_id: Uuid,
    ) -> Result<ArtLibraryItem, String> {
        let libs = self
            .art_libraries
            .lock()
            .map_err(|e| format!("Failed to lock art_libraries: {e}"))?;
        let library = libs
            .iter()
            .find(|library| library.document.library_id == library_id)
            .ok_or_else(|| format!("Library '{library_id}' not found"))?;
        library
            .document
            .items
            .iter()
            .find(|item| item.id == item_id)
            .cloned()
            .ok_or_else(|| format!("Item '{item_id}' not found"))
    }
}

fn connection_error_code(detail: &str) -> Option<String> {
    [
        "serial_port_unavailable",
        "serial_open_timeout",
        "serial_device_not_functioning",
        "serial_open_no_response",
        "serial_data_no_status",
        "serial_status_write_failed",
        "serial_status_query_failed",
        "serial_status_read_failed",
        "serial_status_rejected",
        "serial_validation_failed",
        "controller_output_unconfirmed",
        "controller_output_active",
        "controller_busy_on_connect",
        "controller_paused_on_connect",
        "serial_protocol_unrecognized",
        "ruida_unknown_variant",
        "ruida_probe_inconclusive",
        "ruida_usb_probe_inconclusive",
    ]
    .into_iter()
    .find(|code| detail.contains(&format!("[{code}]")))
    .map(str::to_owned)
}

impl Default for ServiceContext {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ServiceContext {
    fn drop(&mut self) {
        let _ = self.cleanup_tracked_camera_frame_files();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist;
    use crate::runtime::MachineSessionHandle;
    use beambench_common::ConsoleDirection;
    use beambench_grbl::GrblSession;
    use beambench_serial::MockSerialTransport;

    #[test]
    fn raw_gcode_with_a_line_break_is_refused_and_a_tab_is_not() {
        let ctx = ServiceContext::new();
        for line in ["; note\nM3 S1000", "G1 X1\rM3 S1000", "G1 X1\u{0}"] {
            let error = ctx.send_gcode_line(line).unwrap_err();
            assert!(error.contains("one line"), "{line:?}: {error}");
        }
        // A tab gets past the check; with no laser connected it stops later.
        let error = ctx.send_gcode_line("G1 X10\tY20").unwrap_err();
        assert!(!error.contains("one line"), "{error}");
    }

    #[test]
    fn a_panicking_edit_is_rolled_back_and_leaves_save_working() {
        let ctx = ServiceContext::new();
        *ctx.project.lock().unwrap() = Some(Project::new("Panic"));
        let before = ctx.project.lock().unwrap().clone();

        let result: ServiceResult<()> = ctx.atomic_edit(|| {
            let mut guard = ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            ctx.push_project_undo_snapshot(project).unwrap();
            project.metadata.project_name = "half edited".into();
            panic!("edit bug");
        });

        assert!(result.is_err());
        assert!(!ctx.project.is_poisoned());
        assert_eq!(*ctx.project.lock().unwrap(), before);
        assert!(!ctx.undo_state().unwrap().can_undo);
    }

    #[test]
    fn new_context_has_no_project() {
        let ctx = ServiceContext::new();
        let guard = ctx.project.lock().unwrap();
        assert!(guard.is_none());
    }

    #[test]
    fn new_context_has_no_path() {
        let ctx = ServiceContext::new();
        let guard = ctx.project_path.lock().unwrap();
        assert!(guard.is_none());
    }

    #[test]
    fn new_context_has_default_settings() {
        let ctx = ServiceContext::new();
        let guard = ctx.settings.lock().unwrap();
        let expected = super::super::persist::load_settings();
        assert_eq!(guard.autosave_enabled, expected.autosave_enabled);
        assert_eq!(
            guard.autosave_interval_secs,
            expected.autosave_interval_secs
        );
    }

    #[test]
    fn with_settings_stores_custom_settings() {
        let settings = AppSettings {
            autosave_enabled: false,
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let guard = ctx.settings.lock().unwrap();
        assert!(!guard.autosave_enabled);
    }

    #[test]
    fn new_context_has_no_plan_cache() {
        let ctx = ServiceContext::new();
        let guard = ctx.plan_cache.lock().unwrap();
        assert!(guard.is_none());
    }

    #[test]
    fn new_context_has_empty_history() {
        let ctx = ServiceContext::new();
        let guard = ctx.history.lock().unwrap();
        let state = guard.state();
        assert!(!state.can_undo);
        assert!(!state.can_redo);
    }

    #[test]
    fn new_context_has_no_session() {
        let ctx = ServiceContext::new();
        let guard = ctx.session.lock().unwrap();
        assert!(guard.is_none());
    }

    #[test]
    fn new_context_has_no_job() {
        let ctx = ServiceContext::new();
        let guard = ctx.job.lock().unwrap();
        assert!(guard.is_none());
    }

    #[test]
    fn connection_events_keep_a_complete_multi_protocol_detection_run() {
        let ctx = ServiceContext::new();
        for index in 0..140 {
            ctx.push_connection_event(
                format!("stage_{index}"),
                Some(format!("port_{index}")),
                Some(115200),
                None,
                None,
            );
        }

        let events = ctx.recent_connection_events();
        assert_eq!(events.len(), 128);
        assert_eq!(events[0].stage, "stage_12");
        assert_eq!(events[127].stage, "stage_139");
    }

    #[test]
    fn new_context_has_idle_discovery_state() {
        let ctx = ServiceContext::new();
        let guard = ctx.discovery_state.lock().unwrap();
        assert!(guard.candidates.is_empty());
    }

    #[test]
    fn new_context_has_no_camera_frames() {
        let ctx = ServiceContext::new();
        let guard = ctx.camera_frames.lock().unwrap();
        assert!(guard.is_empty());
    }

    #[test]
    fn default_is_same_as_new() {
        let ctx = ServiceContext::default();
        assert!(ctx.project.lock().unwrap().is_none());
        let expected = super::super::persist::load_settings();
        assert_eq!(
            ctx.settings.lock().unwrap().autosave_enabled,
            expected.autosave_enabled
        );
    }

    #[test]
    fn emit_event_does_not_panic_without_subscribers() {
        let ctx = ServiceContext::new();
        ctx.emit_event("test", serde_json::json!({"key": "value"}));
        // Should not panic even with no subscribers
    }

    #[test]
    fn emit_event_sends_to_subscriber() {
        let ctx = ServiceContext::new();
        let mut rx = ctx.events.subscribe();
        ctx.emit_event("project.opened", serde_json::json!({"name": "demo"}));
        let msg = rx.try_recv().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(parsed["id"], 1);
        assert_eq!(parsed["type"], "project.opened");
        assert!(parsed["timestamp"].is_string());
        assert_eq!(parsed["payload"]["name"], "demo");
    }

    #[test]
    fn frame_diagnostics_are_bounded_and_do_not_become_active_errors() {
        let ctx = ServiceContext::new();
        for index in 0..100 {
            ctx.record_frame_diagnostic("rejected", serde_json::json!({"index": index}));
        }
        let entries = ctx.frame_diagnostics.lock().unwrap();
        assert_eq!(entries.len(), FRAME_DIAGNOSTICS_CAP);
        let first: serde_json::Value = serde_json::from_str(&entries[0].message).unwrap();
        assert_eq!(first["context"]["index"], 100 - FRAME_DIAGNOSTICS_CAP);
        assert!(ctx.active_errors.lock().unwrap().is_empty());
        assert!(ctx.log_buffer.lock().unwrap().is_empty());
        drop(entries);

        ctx.record_frame_diagnostic(
            "rejected",
            serde_json::json!({"error": "🌲".repeat(100_000)}),
        );
        let entries = ctx.frame_diagnostics.lock().unwrap();
        let last = &entries.back().unwrap().message;
        assert!(last.len() < 32 * 1024);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(last).unwrap()["truncated"],
            true
        );
        drop(entries);
        for _ in 0..30 {
            ctx.record_frame_diagnostic(
                "terminal",
                serde_json::json!({"trace": "x".repeat(30_000)}),
            );
        }
        let entries = ctx.frame_diagnostics.lock().unwrap();
        assert!(
            entries
                .iter()
                .map(|entry| entry.message.len())
                .sum::<usize>()
                <= FRAME_DIAGNOSTICS_BYTES_CAP
        );
        assert!(entries.len() < FRAME_DIAGNOSTICS_CAP);
    }

    #[test]
    fn new_context_has_empty_log_buffer() {
        let ctx = ServiceContext::new();
        let buf = ctx.log_buffer.lock().unwrap();
        assert!(buf.is_empty());
    }

    #[test]
    fn new_context_has_empty_active_errors() {
        let ctx = ServiceContext::new();
        let errs = ctx.active_errors.lock().unwrap();
        assert!(errs.is_empty());
    }

    #[test]
    fn push_log_appends_entry() {
        let ctx = ServiceContext::new();
        ctx.push_log("INFO test: hello".to_string());
        ctx.push_log("DEBUG test: world".to_string());
        let buf = ctx.log_buffer.lock().unwrap();
        assert_eq!(buf.len(), 2);
        assert_eq!(buf[0], "INFO test: hello");
        assert_eq!(buf[1], "DEBUG test: world");
    }

    #[test]
    fn push_log_caps_at_500() {
        let ctx = ServiceContext::new();
        for i in 0..510 {
            ctx.push_log(format!("line {i}"));
        }
        let buf = ctx.log_buffer.lock().unwrap();
        assert_eq!(buf.len(), 500);
        // Oldest entries (0..9) should have been evicted
        assert_eq!(buf[0], "line 10");
        assert_eq!(buf[499], "line 509");
    }

    #[test]
    fn push_error_appends_entry() {
        let ctx = ServiceContext::new();
        ctx.push_error("WARN test: something".to_string());
        let errs = ctx.active_errors.lock().unwrap();
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].line, "WARN test: something");
    }

    #[test]
    fn push_error_caps_at_100() {
        let ctx = ServiceContext::new();
        for i in 0..110 {
            ctx.push_error(format!("err {i}"));
        }
        let errs = ctx.active_errors.lock().unwrap();
        assert_eq!(errs.len(), 100);
        assert_eq!(errs[0].line, "err 10");
        assert_eq!(errs[99].line, "err 109");
    }

    #[test]
    fn push_error_preserves_timestamp() {
        let ctx = ServiceContext::new();
        let ts = DateTime::parse_from_rfc3339("2026-05-14T12:34:56Z")
            .unwrap()
            .with_timezone(&Utc);
        ctx.push_error_at("ERROR test: timed".to_string(), ts);

        let errs = ctx.active_errors.lock().unwrap();
        assert_eq!(errs[0].ts, ts);
        assert_eq!(errs[0].line, "ERROR test: timed");
    }

    // --- Material preset, macro, and console-log tests ---

    #[test]
    fn new_context_has_empty_material_presets() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let presets = ctx.material_presets.lock().unwrap();
        assert!(presets.is_empty());
    }

    #[test]
    fn new_context_has_empty_macros() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let macros = ctx.macros.lock().unwrap();
        assert!(macros.is_empty());
    }

    #[test]
    fn new_context_has_empty_console_log() {
        let ctx = ServiceContext::new();
        let log = ctx.console_log.lock().unwrap();
        assert!(log.is_empty());
    }

    #[test]
    fn save_material_inserts_new_preset() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let preset = MaterialPreset {
            global_passes: 1,
            focus_step_mm: 0.0,
            id: Uuid::new_v4(),
            name: "Plywood".to_string(),
            material: "Plywood".to_string(),
            thickness_mm: 3.0,
            operation: beambench_core::OperationType::Cut,
            speed_mm_min: 800.0,
            power_percent: 80.0,
            passes: 2,
            dpi: None,
            raster_mode: None,
            line_interval_mm: None,
            scan_angle: None,
            bidirectional: None,
            overscan_mm: None,
            flood_fill: None,
            angle_passes: None,
            angle_increment_deg: None,
            pass_through: None,
            halftone_cells_per_inch: None,
            halftone_angle_deg: None,
            newsprint_angle_deg: None,
            newsprint_frequency: None,
            invert: None,
            dot_width_correction_mm: None,
            ramp_length_mm: None,
            notes: String::new(),
            category: String::new(),
            device_profile: None,
            entries: Vec::new(),
        };
        let id = preset.id;

        ctx.save_material(preset).unwrap();

        let presets = ctx.get_materials().unwrap();
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].id, id);
        assert_eq!(presets[0].name, "Plywood");
    }

    #[test]
    fn save_material_updates_existing_preset() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let id = Uuid::new_v4();
        let preset1 = MaterialPreset {
            global_passes: 1,
            focus_step_mm: 0.0,
            id,
            name: "Old Name".to_string(),
            material: "Wood".to_string(),
            thickness_mm: 3.0,
            operation: beambench_core::OperationType::Cut,
            speed_mm_min: 800.0,
            power_percent: 80.0,
            passes: 1,
            dpi: None,
            raster_mode: None,
            line_interval_mm: None,
            scan_angle: None,
            bidirectional: None,
            overscan_mm: None,
            flood_fill: None,
            angle_passes: None,
            angle_increment_deg: None,
            pass_through: None,
            halftone_cells_per_inch: None,
            halftone_angle_deg: None,
            newsprint_angle_deg: None,
            newsprint_frequency: None,
            invert: None,
            dot_width_correction_mm: None,
            ramp_length_mm: None,
            notes: String::new(),
            category: String::new(),
            device_profile: None,
            entries: Vec::new(),
        };

        ctx.save_material(preset1).unwrap();

        let preset2 = MaterialPreset {
            global_passes: 1,
            focus_step_mm: 0.0,
            id,
            name: "New Name".to_string(),
            material: "Wood".to_string(),
            thickness_mm: 3.0,
            operation: beambench_core::OperationType::Cut,
            speed_mm_min: 900.0,
            power_percent: 85.0,
            passes: 2,
            dpi: None,
            raster_mode: None,
            line_interval_mm: None,
            scan_angle: None,
            bidirectional: None,
            overscan_mm: None,
            flood_fill: None,
            angle_passes: None,
            angle_increment_deg: None,
            pass_through: None,
            halftone_cells_per_inch: None,
            halftone_angle_deg: None,
            newsprint_angle_deg: None,
            newsprint_frequency: None,
            invert: None,
            dot_width_correction_mm: None,
            ramp_length_mm: None,
            notes: String::new(),
            category: String::new(),
            device_profile: None,
            entries: Vec::new(),
        };

        ctx.save_material(preset2).unwrap();

        let presets = ctx.get_materials().unwrap();
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].name, "New Name");
        assert_eq!(presets[0].speed_mm_min, 900.0);
    }

    #[test]
    fn delete_material_removes_preset() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let id1 = Uuid::new_v4();
        let id2 = Uuid::new_v4();

        let preset1 = MaterialPreset {
            id: id1,
            name: "Preset 1".to_string(),
            ..Default::default()
        };
        let preset2 = MaterialPreset {
            id: id2,
            name: "Preset 2".to_string(),
            ..Default::default()
        };

        ctx.save_material(preset1).unwrap();
        ctx.save_material(preset2).unwrap();

        ctx.delete_material(id1).unwrap();

        let presets = ctx.get_materials().unwrap();
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].id, id2);
    }

    #[test]
    fn save_macro_inserts_new_macro() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let macro_def = MacroDefinition {
            id: Uuid::new_v4(),
            name: "Home".to_string(),
            description: "Home the machine".to_string(),
            commands: vec!["$H".to_string()],
            hotkey: None,
            show_in_toolbar: false,
            toolbar_icon: None,
        };
        let id = macro_def.id;

        ctx.save_macro(macro_def).unwrap();

        let macros = ctx.get_macros().unwrap();
        assert_eq!(macros.len(), 1);
        assert_eq!(macros[0].id, id);
        assert_eq!(macros[0].name, "Home");
    }

    #[test]
    fn save_macro_updates_existing_macro() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let id = Uuid::new_v4();
        let macro1 = MacroDefinition {
            id,
            name: "Old".to_string(),
            description: "Old desc".to_string(),
            commands: vec!["G0 X0".to_string()],
            hotkey: None,
            show_in_toolbar: false,
            toolbar_icon: None,
        };

        ctx.save_macro(macro1).unwrap();

        let macro2 = MacroDefinition {
            id,
            name: "New".to_string(),
            description: "New desc".to_string(),
            commands: vec!["G0 X10".to_string()],
            hotkey: None,
            show_in_toolbar: false,
            toolbar_icon: None,
        };

        ctx.save_macro(macro2).unwrap();

        let macros = ctx.get_macros().unwrap();
        assert_eq!(macros.len(), 1);
        assert_eq!(macros[0].name, "New");
    }

    #[test]
    fn delete_macro_removes_macro() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let id1 = Uuid::new_v4();
        let id2 = Uuid::new_v4();

        let macro1 = MacroDefinition {
            id: id1,
            name: "Macro 1".to_string(),
            ..Default::default()
        };
        let macro2 = MacroDefinition {
            id: id2,
            name: "Macro 2".to_string(),
            ..Default::default()
        };

        ctx.save_macro(macro1).unwrap();
        ctx.save_macro(macro2).unwrap();

        ctx.delete_macro(id1).unwrap();

        let macros = ctx.get_macros().unwrap();
        assert_eq!(macros.len(), 1);
        assert_eq!(macros[0].id, id2);
    }

    #[test]
    fn get_console_log_returns_empty_when_empty() {
        let ctx = ServiceContext::new();
        let log = ctx.get_console_log(100).unwrap();
        assert!(log.is_empty());
    }

    #[test]
    fn get_console_log_returns_last_n_entries() {
        let ctx = ServiceContext::new();

        // Manually add entries to console log
        {
            let mut log = ctx.console_log.lock().unwrap();
            for i in 0..10 {
                log.push_back(ConsoleEntry {
                    timestamp: Utc::now(),
                    direction: ConsoleDirection::Sent,
                    content: format!("line {i}"),
                });
            }
        }

        let result = ctx.get_console_log(5).unwrap();
        assert_eq!(result.len(), 5);
        assert_eq!(result[0].content, "line 5");
        assert_eq!(result[4].content, "line 9");
    }

    #[test]
    fn console_log_syncs_raw_responses_without_duplicate_sent_entries() {
        let ctx = ServiceContext::new();
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("ok");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));

        ctx.send_gcode_line("T10M6").unwrap();
        let first = ctx.get_console_log(100).unwrap();

        assert_eq!(
            first
                .iter()
                .filter(|entry| {
                    entry.direction == ConsoleDirection::Sent && entry.content == "T10M6"
                })
                .count(),
            1
        );
        assert!(first.iter().any(|entry| {
            entry.direction == ConsoleDirection::Received && entry.content == "ok"
        }));
        assert_eq!(ctx.get_console_log(100).unwrap(), first);
    }

    #[test]
    fn clear_console_log_clears_service_and_session_backing_logs() {
        let ctx = ServiceContext::new();
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("ok");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));
        ctx.send_gcode_line("T10M6").unwrap();
        assert!(!ctx.get_console_log(100).unwrap().is_empty());

        ctx.clear_console_log().unwrap();

        assert!(ctx.get_console_log(100).unwrap().is_empty());
        assert!(ctx.console_log.lock().unwrap().is_empty());
        assert!(
            ctx.session
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .console_entries(100)
                .is_empty()
        );
    }

    #[test]
    fn apply_material_updates_layer_speed_power_passes() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut project = Project::new("Test");
        let layer_id = project.ensure_default_layer();

        let preset = MaterialPreset {
            global_passes: 1,
            focus_step_mm: 0.0,
            id: Uuid::new_v4(),
            name: "Acrylic".to_string(),
            material: "Acrylic".to_string(),
            thickness_mm: 3.0,
            operation: beambench_core::OperationType::Cut,
            speed_mm_min: 500.0,
            power_percent: 75.0,
            passes: 3,
            dpi: Some(300),
            raster_mode: None,
            line_interval_mm: None,
            scan_angle: None,
            bidirectional: None,
            overscan_mm: None,
            flood_fill: None,
            angle_passes: None,
            angle_increment_deg: None,
            pass_through: None,
            halftone_cells_per_inch: None,
            halftone_angle_deg: None,
            newsprint_angle_deg: None,
            newsprint_frequency: None,
            invert: None,
            dot_width_correction_mm: None,
            ramp_length_mm: None,
            notes: String::new(),
            category: String::new(),
            device_profile: None,
            entries: Vec::new(),
        };
        let preset_id = preset.id;
        ctx.save_material(preset).unwrap();

        ctx.apply_material(preset_id, layer_id, &mut project)
            .unwrap();

        let layer = &project.layers[0];
        assert_eq!(layer.primary_entry().speed_mm_min, 500.0);
        assert_eq!(layer.primary_entry().power_percent, 75.0);
        if let Some(ref vector_settings) = layer.primary_entry().vector_settings {
            assert_eq!(vector_settings.passes, 3);
        }
    }

    #[test]
    fn apply_material_recipe_sets_global_passes_and_older_presets_leave_them() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut project = Project::new("Test");
        let layer_id = project.ensure_default_layer();
        let recipe = |global_passes| MaterialPreset {
            entries: vec![beambench_core::CutEntryTemplate::from_entry(
                &beambench_core::CutEntry::new(beambench_core::OperationType::Line),
            )],
            global_passes,
            ..Default::default()
        };
        let apply = |preset: MaterialPreset, project: &mut Project| {
            let id = preset.id;
            ctx.save_material(preset).unwrap();
            ctx.apply_material(id, layer_id, project)
        };
        apply(recipe(20), &mut project).unwrap();
        assert_eq!(project.layers[0].global_passes, 20);
        // A preset from before recipes changes only what it names.
        apply(MaterialPreset::default(), &mut project).unwrap();
        assert_eq!(project.layers[0].global_passes, 20);
        // A recipe without global passes puts the layer back to one round.
        apply(recipe(1), &mut project).unwrap();
        assert_eq!(project.layers[0].global_passes, 1);
        assert!(apply(recipe(0), &mut project).is_err());
        // The focus step travels with the recipe in the same way.
        let stepped = |focus_step_mm| MaterialPreset {
            focus_step_mm,
            ..recipe(20)
        };
        apply(stepped(0.05), &mut project).unwrap();
        assert_eq!(project.layers[0].focus_step_mm, 0.05);
        apply(MaterialPreset::default(), &mut project).unwrap();
        assert_eq!(project.layers[0].focus_step_mm, 0.05);
        apply(recipe(20), &mut project).unwrap();
        assert_eq!(project.layers[0].focus_step_mm, 0.0);
        assert!(apply(stepped(1.5), &mut project).is_err());
        let saved = serde_json::to_value(stepped(0.05)).unwrap();
        assert_eq!(saved["focus_step_mm"], 0.05);
        assert!(
            serde_json::to_value(recipe(20))
                .unwrap()
                .get("focus_step_mm")
                .is_none()
        );
    }

    #[test]
    fn apply_material_keeps_negative_image_for_recipes_and_legacy_presets() {
        use beambench_core::{CutEntryTemplate, OperationType};

        for recipe in [true, false] {
            let ctx = ServiceContext::with_settings(AppSettings::default());
            let mut project = Project::new("Negative image");
            let layer_id = project.ensure_default_layer();
            let mut image = CutEntry::new(OperationType::Image);
            image.raster_settings.as_mut().unwrap().invert = true;
            project.layers[0].entries = vec![image];

            let mut source = CutEntry::new(OperationType::Image);
            source.speed_mm_min = 1350.0;
            source.raster_settings.as_mut().unwrap().line_interval_mm = 0.08;
            let preset = MaterialPreset {
                operation: OperationType::Image,
                speed_mm_min: source.speed_mm_min,
                line_interval_mm: Some(0.08),
                invert: Some(false),
                entries: if recipe {
                    vec![CutEntryTemplate::from_entry(&source)]
                } else {
                    Vec::new()
                },
                ..Default::default()
            };
            let id = preset.id;
            ctx.save_material(preset).unwrap();
            ctx.apply_material(id, layer_id, &mut project).unwrap();

            let entry = project.layers[0].primary_entry();
            let settings = entry.raster_settings.as_ref().unwrap();
            assert!(settings.invert, "recipe={recipe}");
            assert_eq!(entry.speed_mm_min, 1350.0);
            assert_eq!(settings.line_interval_mm, 0.08);
            let params = beambench_planner::build_image_raster_params(
                &project.layers[0],
                Default::default(),
                Vec::new(),
                (10.0, 10.0),
            );
            assert!(params.invert && !params.pass_through);
        }
    }

    fn photo_project(inverted: bool) -> (Project, LayerId) {
        use beambench_common::{Bounds, Point2D, RasterAdjustments};
        use beambench_core::{ObjectData, OperationType, ProjectObject};

        let mut project = Project::new("Photo");
        let layer_id = project.ensure_default_layer();
        project.layers[0].entries = vec![CutEntry::new(OperationType::Image)];
        let photo = ProjectObject::new(
            "Photo",
            layer_id,
            Bounds::new(Point2D::zero(), Point2D::new(10.0, 10.0)),
            ObjectData::RasterImage {
                asset_key: "photo".into(),
                original_width_px: 100,
                original_height_px: 100,
                adjustments: Some(RasterAdjustments {
                    invert: inverted,
                    brightness: 0.25,
                    gamma: 1.2,
                    sharpen: 0.5,
                    ..Default::default()
                }),
                masks: Vec::new(),
            },
        );
        project.objects.push(photo);
        (project, layer_id)
    }

    #[test]
    fn apply_material_preserves_image_processing_but_updates_machine_settings() {
        use beambench_common::RasterMode;
        use beambench_core::{CutEntryTemplate, DepthCleanup, OperationType, RasterSettings};

        for (mode, pass_through) in [
            (RasterMode::Halftone, false),
            (RasterMode::Newsprint, false),
            (RasterMode::DepthMap, false),
            (RasterMode::Threshold, true),
        ] {
            let ctx = ServiceContext::with_settings(AppSettings::default());
            let (mut project, layer_id) = photo_project(false);
            let photo = project.objects[0].clone();
            let original = RasterSettings {
                mode,
                pass_through,
                dpi: 508,
                line_interval_mm: 0.05,
                halftone_cells_per_inch: 23,
                halftone_angle_deg: 15.0,
                newsprint_angle_deg: 60.0,
                newsprint_frequency: 12.0,
                depth_layers: 64,
                depth_start_layer: 5,
                depth_focus_step_mm: 0.02,
                depth_cleanup: Some(DepthCleanup::default()),
                ..Default::default()
            };
            project.layers[0].primary_entry_mut().raster_settings = Some(original.clone());
            for recipe in [true, false] {
                let mut source = CutEntry::new(OperationType::Image);
                source.power_percent = 37.0;
                let rs = source.raster_settings.as_mut().unwrap();
                rs.invert = true;
                // Exercise both switching pass-through and changing only its DPI.
                rs.pass_through = !pass_through || recipe;
                rs.scan_angle = 45.0;
                rs.passes = 3;
                let preset = MaterialPreset {
                    operation: OperationType::Image,
                    power_percent: source.power_percent,
                    raster_mode: Some(rs.mode),
                    invert: Some(true),
                    pass_through: Some(rs.pass_through),
                    line_interval_mm: Some(0.1),
                    scan_angle: Some(45.0),
                    passes: 3,
                    halftone_cells_per_inch: Some(10),
                    newsprint_frequency: Some(10.0),
                    entries: if recipe {
                        vec![CutEntryTemplate::from_entry(&source)]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                };
                let id = preset.id;
                ctx.save_material(preset).unwrap();
                let result = ctx.apply_material(id, layer_id, &mut project).unwrap();
                assert_eq!(result.warnings.len(), 1);
                assert_eq!(
                    result.warnings[0].code,
                    MaterialApplyWarningCode::ImageSettingsPreserved
                );
                let entry = project.layers[0].primary_entry();
                let expected = RasterSettings {
                    dpi: if pass_through { 508 } else { 254 },
                    line_interval_mm: if pass_through { 0.05 } else { 0.1 },
                    scan_angle: 45.0,
                    passes: 3,
                    ..original.clone()
                };
                assert_eq!(
                    entry.raster_settings.as_ref(),
                    Some(&expected),
                    "recipe={recipe}"
                );
                assert_eq!(entry.power_percent, 37.0);
                assert_eq!(project.objects[0], photo);
            }
        }
    }

    #[test]
    fn apply_material_does_not_cancel_or_bypass_object_invert() {
        use beambench_core::{CutEntryTemplate, OperationType};

        let ctx = ServiceContext::with_settings(AppSettings::default());
        let (mut project, layer_id) = photo_project(true);
        let photo = project.objects[0].clone();

        let line = MaterialPreset {
            entries: vec![CutEntryTemplate::from_entry(&CutEntry::new(
                OperationType::Line,
            ))],
            ..Default::default()
        };
        let id = line.id;
        ctx.save_material(line).unwrap();
        let before = project.layers[0].clone();
        assert!(
            ctx.apply_material(id, layer_id, &mut project)
                .unwrap_err()
                .contains("Image operation")
        );
        assert_eq!(project.layers[0], before);
        assert!(!ctx.undo_state().unwrap().can_undo);

        for pass_through in [false, true] {
            let mut source = CutEntry::new(OperationType::Image);
            let settings = source.raster_settings.as_mut().unwrap();
            settings.invert = !pass_through;
            settings.pass_through = pass_through;
            let preset = MaterialPreset {
                operation: OperationType::Image,
                entries: vec![CutEntryTemplate::from_entry(&source)],
                ..Default::default()
            };
            let id = preset.id;
            ctx.save_material(preset).unwrap();
            let response = ctx.apply_material(id, layer_id, &mut project).unwrap();
            assert_eq!(response.warnings.len(), usize::from(pass_through));
            let settings = project.layers[0]
                .primary_entry()
                .raster_settings
                .as_ref()
                .unwrap();
            assert!(!settings.invert);
            assert!(!settings.pass_through);
            assert_eq!(project.objects[0], photo);
        }
    }

    #[test]
    fn apply_material_updates_raster_angle_settings() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut project = Project::new("Test");
        let layer_id = project.ensure_default_layer();
        if let Some(layer) = project.layers.iter_mut().find(|l| l.id == layer_id) {
            layer.primary_entry_mut().operation = beambench_core::OperationType::Image;
            layer.primary_entry_mut().raster_settings =
                Some(beambench_core::RasterSettings::default());
            layer.primary_entry_mut().vector_settings = None;
        }

        let preset = MaterialPreset {
            global_passes: 1,
            focus_step_mm: 0.0,
            id: Uuid::new_v4(),
            name: "Diagonal Raster".to_string(),
            material: "Birch".to_string(),
            thickness_mm: 3.0,
            operation: beambench_core::OperationType::Image,
            speed_mm_min: 1200.0,
            power_percent: 55.0,
            passes: 2,
            dpi: Some(254),
            raster_mode: Some(beambench_common::RasterMode::OrderedDither),
            line_interval_mm: Some(0.12),
            scan_angle: Some(45.0),
            bidirectional: Some(false),
            overscan_mm: Some(4.0),
            flood_fill: Some(true),
            angle_passes: Some(3),
            angle_increment_deg: Some(60.0),
            pass_through: None,
            halftone_cells_per_inch: None,
            halftone_angle_deg: None,
            newsprint_angle_deg: None,
            newsprint_frequency: None,
            invert: None,
            dot_width_correction_mm: None,
            ramp_length_mm: None,
            notes: String::new(),
            category: String::new(),
            device_profile: None,
            entries: Vec::new(),
        };
        let preset_id = preset.id;
        ctx.save_material(preset).unwrap();

        ctx.apply_material(preset_id, layer_id, &mut project)
            .unwrap();

        let layer = project.layers.iter().find(|l| l.id == layer_id).unwrap();
        let raster_settings = layer.primary_entry().raster_settings.as_ref().unwrap();
        assert_eq!(
            raster_settings.mode,
            beambench_common::RasterMode::OrderedDither
        );
        assert_eq!(raster_settings.line_interval_mm, 0.12);
        assert_eq!(raster_settings.scan_angle, 45.0);
        assert!(!raster_settings.bidirectional);
        assert_eq!(raster_settings.overscan_mm, 4.0);
        assert!(raster_settings.flood_fill);
        assert_eq!(raster_settings.angle_passes, 3);
        assert_eq!(raster_settings.angle_increment_deg, 60.0);
        assert!(!raster_settings.crosshatch);
    }

    #[test]
    fn apply_material_warns_when_targeting_primary_entry_of_multi_entry_layer() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut project = Project::new("Test");
        let layer_id = project.ensure_default_layer();
        let layer = project
            .layers
            .iter_mut()
            .find(|layer| layer.id == layer_id)
            .unwrap();
        layer.entries.push(beambench_core::CutEntry::new(
            beambench_core::OperationType::Line,
        ));
        let secondary_id = layer.entries[1].id;
        let secondary_speed = layer.entries[1].speed_mm_min;

        let preset = MaterialPreset {
            global_passes: 1,
            focus_step_mm: 0.0,
            id: Uuid::new_v4(),
            name: "Primary Only".to_string(),
            material: "Acrylic".to_string(),
            thickness_mm: 3.0,
            operation: beambench_core::OperationType::Cut,
            speed_mm_min: 333.0,
            power_percent: 44.0,
            passes: 2,
            dpi: Some(254),
            raster_mode: None,
            line_interval_mm: None,
            scan_angle: None,
            bidirectional: None,
            overscan_mm: None,
            flood_fill: None,
            angle_passes: None,
            angle_increment_deg: None,
            pass_through: None,
            halftone_cells_per_inch: None,
            halftone_angle_deg: None,
            newsprint_angle_deg: None,
            newsprint_frequency: None,
            invert: None,
            dot_width_correction_mm: None,
            ramp_length_mm: None,
            notes: String::new(),
            category: String::new(),
            device_profile: None,
            entries: Vec::new(),
        };
        let preset_id = preset.id;
        ctx.save_material(preset).unwrap();

        let response = ctx
            .apply_material(preset_id, layer_id, &mut project)
            .unwrap();

        assert_eq!(response.applied_layer_id, layer_id);
        assert_eq!(response.targeted_entry_id, project.layers[0].entries[0].id);
        assert_eq!(response.warnings.len(), 1);
        assert_eq!(
            response.warnings[0].code,
            crate::MaterialApplyWarningCode::MultiEntryLayerTargetedPrimary
        );

        let layer = project
            .layers
            .iter()
            .find(|layer| layer.id == layer_id)
            .unwrap();
        assert_eq!(layer.entries[0].speed_mm_min, 333.0);
        assert_eq!(layer.entries[1].id, secondary_id);
        assert_eq!(layer.entries[1].speed_mm_min, secondary_speed);
    }

    #[test]
    fn apply_material_returns_error_if_preset_not_found() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut project = Project::new("Test");
        let layer_id = project.ensure_default_layer();
        let nonexistent_id = Uuid::new_v4();

        let result = ctx.apply_material(nonexistent_id, layer_id, &mut project);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not found"));
    }

    #[test]
    fn complete_material_recipe_roundtrips_and_restores_the_full_stack_with_fresh_ids() {
        use beambench_core::{CutEntry, CutEntryTemplate, OperationType};
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut fill = CutEntry::new(OperationType::Fill);
        fill.speed_mm_min = 1800.0;
        fill.power_min_percent = 12.0;
        fill.air_assist = true;
        fill.z_offset_mm = -1.25;
        fill.gcode_prefix = "M8".into();
        fill.gcode_suffix = "M9".into();
        let rs = fill.raster_settings.as_mut().unwrap();
        rs.passes = 3;
        rs.scan_angle = 45.0;
        rs.line_interval_mm = 0.08;
        rs.overscan_mm = 4.0;
        let mut cut = CutEntry::new(OperationType::Line);
        cut.speed_mm_min = 600.0;
        cut.power_percent = 85.0;
        cut.output_enabled = false;
        let vs = cut.vector_settings.as_mut().unwrap();
        vs.kerf_offset_mm = 0.15;
        vs.tab_count = 3;
        vs.tab_width_mm = 0.8;
        vs.perforation_enabled = true;
        vs.perforation_on_ms = 35.0;
        let templates = vec![
            CutEntryTemplate::from_entry(&fill),
            CutEntryTemplate::from_entry(&cut),
        ];
        let preset = MaterialPreset {
            entries: templates.clone(),
            ..MaterialPreset::default()
        };
        let preset_id = preset.id;
        // The same representation is used by persisted libraries and JSON import/export.
        let encoded = serde_json::to_string(&vec![preset]).unwrap();
        ctx.replace_materials(serde_json::from_str(&encoded).unwrap())
            .unwrap();
        let mut project = Project::new("Recipe test");
        let layer_id = project.ensure_default_layer();
        let response = ctx
            .apply_material(preset_id, layer_id, &mut project)
            .unwrap();
        assert!(response.warnings.is_empty());
        let first_ids: Vec<_> = project.layers[0].entries.iter().map(|e| e.id).collect();
        let restored: Vec<_> = project.layers[0]
            .entries
            .iter()
            .map(CutEntryTemplate::from_entry)
            .collect();
        assert_eq!(restored, templates);
        assert_ne!(first_ids[0], fill.id);
        assert_ne!(first_ids[1], cut.id);
        ctx.apply_material(preset_id, layer_id, &mut project)
            .unwrap();
        assert_ne!(project.layers[0].entries[0].id, first_ids[0]);
        assert_ne!(project.layers[0].entries[1].id, first_ids[1]);
        assert_eq!(
            project.layers[0]
                .entries
                .iter()
                .map(CutEntryTemplate::from_entry)
                .collect::<Vec<_>>(),
            templates
        );
    }

    #[test]
    fn apply_material_returns_error_if_layer_not_found() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut project = Project::new("Test");

        let preset = MaterialPreset::default();
        let preset_id = preset.id;
        ctx.save_material(preset).unwrap();

        let nonexistent_layer_id = LayerId::new();
        let result = ctx.apply_material(preset_id, nonexistent_layer_id, &mut project);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not found"));
    }

    // --- Art Library Tests ---

    #[test]
    fn new_context_has_empty_art_libraries() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let libs = ctx.art_libraries.lock().unwrap();
        assert!(libs.is_empty());
    }

    #[test]
    fn create_and_get_art_library() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        {
            let mut libs = ctx.art_libraries.lock().unwrap();
            libs.push(persist::LoadedArtLibrary {
                document: beambench_core::ArtLibraryDocument::new("Test"),
                path: std::path::PathBuf::from("/tmp/Test.bbart"),
                save_error: None,
            });
        }
        let libs = ctx.get_art_libraries().unwrap();
        assert_eq!(libs.libraries.len(), 1);
        assert_eq!(libs.libraries[0].document.name, "Test");
    }

    #[test]
    fn delete_art_library_removes_from_memory() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        {
            let mut libs = ctx.art_libraries.lock().unwrap();
            libs.push(persist::LoadedArtLibrary {
                document: beambench_core::ArtLibraryDocument::new("Lib1"),
                path: std::path::PathBuf::from("/tmp/Lib1.bbart"),
                save_error: None,
            });
            libs.push(persist::LoadedArtLibrary {
                document: beambench_core::ArtLibraryDocument::new("Lib2"),
                path: std::path::PathBuf::from("/tmp/Lib2.bbart"),
                save_error: None,
            });
        }
        {
            let mut libs = ctx.art_libraries.lock().unwrap();
            libs.retain(|l| l.document.name != "Lib1");
        }
        let libs = ctx.get_art_libraries().unwrap();
        assert_eq!(libs.libraries.len(), 1);
        assert_eq!(libs.libraries[0].document.name, "Lib2");
    }

    #[test]
    fn find_duplicate_art_library_external_item_matches_by_media_type_and_data() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let library = persist::LoadedArtLibrary {
            document: beambench_core::ArtLibraryDocument::new("Shapes"),
            path: std::path::PathBuf::from("/tmp/Shapes.bbart"),
            save_error: None,
        };
        let library_id = library.document.library_id;
        let expected = ArtLibraryItem {
            id: Uuid::new_v4(),
            kind: ArtLibraryItemKind::ExternalFile,
            name: "Star".to_string(),
            category: "General".to_string(),
            tags: vec![],
            source_filename: "star.png".to_string(),
            media_type: "image/png".to_string(),
            data: "abc123".to_string(),
            thumbnail: None,
            created_at: Utc::now().to_rfc3339(),
        };
        let snapshot = ArtLibraryItem {
            id: Uuid::new_v4(),
            kind: ArtLibraryItemKind::SelectionSnapshot,
            name: "Selection".to_string(),
            category: "General".to_string(),
            tags: vec![],
            source_filename: "Selection".to_string(),
            media_type: "application/vnd.beambench.art-snapshot+json".to_string(),
            data: "abc123".to_string(),
            thumbnail: None,
            created_at: Utc::now().to_rfc3339(),
        };

        {
            let mut libs = ctx.art_libraries.lock().unwrap();
            let mut library = library;
            library.document.items.push(expected.clone());
            library.document.items.push(snapshot);
            libs.push(library);
        }

        let found = ctx
            .find_duplicate_art_library_external_item(library_id, "image/png", "abc123")
            .unwrap();

        assert_eq!(found, Some(expected));
        assert_eq!(
            ctx.find_duplicate_art_library_external_item(library_id, "image/jpeg", "abc123")
                .unwrap(),
            None
        );
    }

    #[test]
    fn add_art_library_item_dedupe_external_returns_existing_item_without_inserting_again() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let library = persist::LoadedArtLibrary {
            document: beambench_core::ArtLibraryDocument::new("Shapes"),
            path: std::path::PathBuf::from("/tmp/Shapes.bbart"),
            save_error: None,
        };
        let library_id = library.document.library_id;
        {
            let mut libs = ctx.art_libraries.lock().unwrap();
            libs.push(library);
        }

        let first = ArtLibraryItem {
            id: Uuid::new_v4(),
            kind: ArtLibraryItemKind::ExternalFile,
            name: "Star".to_string(),
            category: "General".to_string(),
            tags: vec!["a".to_string()],
            source_filename: "star.png".to_string(),
            media_type: "image/png".to_string(),
            data: "abc123".to_string(),
            thumbnail: None,
            created_at: Utc::now().to_rfc3339(),
        };
        let second = ArtLibraryItem {
            id: Uuid::new_v4(),
            kind: ArtLibraryItemKind::ExternalFile,
            name: "Star renamed".to_string(),
            category: "General".to_string(),
            tags: vec!["b".to_string()],
            source_filename: "renamed.png".to_string(),
            media_type: "image/png".to_string(),
            data: "abc123".to_string(),
            thumbnail: None,
            created_at: Utc::now().to_rfc3339(),
        };

        let (inserted, duplicate_first) = ctx
            .add_art_library_item_dedupe_external(library_id, first.clone())
            .unwrap();
        let (deduped, duplicate_second) = ctx
            .add_art_library_item_dedupe_external(library_id, second)
            .unwrap();

        assert!(!duplicate_first);
        assert_eq!(inserted, first);
        assert!(duplicate_second);
        assert_eq!(deduped, first);

        let libs = ctx.get_art_libraries().unwrap();
        let loaded = libs
            .libraries
            .into_iter()
            .find(|entry| entry.document.library_id == library_id)
            .unwrap();
        assert_eq!(loaded.document.items.len(), 1);
    }
}
