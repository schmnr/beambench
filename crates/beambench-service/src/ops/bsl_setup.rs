//! Galvo setup: add a laser with a BSL board as a machine profile.
//!
//! Each laser carries its own factory values: lens field and correction, power
//! curves, lift step, door input and the output that selects the source. A
//! [`BslFactorySource`] reads them from where they are saved on this computer
//! into a [`BslSetupDraft`]. Saving a draft copies the two lens tables, and the
//! autofocus height table and the camera calibration when the draft has
//! them, into the app's data folder and creates the profile. Setup only reads: it sends
//! nothing to the laser and changes no file it did not create.
//!
//! Where no reader is available, [`add_basic_bsl`] still adds a named galvo laser with
//! standard values, enough to connect and read status.

use std::fs;
use std::path::{Path, PathBuf};

use beambench_common::laser_catalog::{GalvoFact, GalvoFactEffect, fact_matches_file};
use beambench_common::onboarding::{BslSetupShape, GalvoSetupRecord};
use beambench_core::galvo::{
    BslFieldProvenance, BslImportRecord, GalvoProfileSettings, GalvoSource, GalvoSourceKind,
};
use beambench_core::{MachineProfile, MachineProfileId};
use beambench_galvo::bsl::calibration::AreaProfile;
use beambench_galvo::bsl::lens_map::LensMap;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::events;

/// Version of the draft format a reader and the setup screens agree on.
pub const SCHEMA_VERSION: u32 = 1;
/// Name offered for a new Gweike G3.
pub const DEFAULT_NAME: &str = "Gweike G3";

const AREA_FILE: &str = "area.json";
const RED_GRID: &str = "red.cor";
const BLUE_GRID: &str = "blue.cor";

const RED_LENS_MAP: &str = "red.lens.json";
const BLUE_LENS_MAP: &str = "blue.lens.json";
const HEIGHT_TABLE: &str = "focus-height.cfg";
const CAMERA_CALIBRATION: &str = "camera.calib";
/// What setup notes for a bug report goes under this name.
const SETUP_LOG: &str = "beambench::bsl_setup";
/// The camera calibration as the laser's software names it, in one folder
/// for each camera.
const CAMERA_FOLDERS: &str = "ccd";
const CAMERA_CALIBRATION_FILE: &str = "calib.calib";
/// The autofocus height table as the laser's software names it. It lies in
/// the same camera folder as the camera calibration.
const HEIGHT_TABLE_FILE: &str = "hcalib.cfg";

mod board_read;
mod factory_values;
mod findings;
#[cfg(target_os = "macos")]
mod mac_source;
mod native_reader;
pub(crate) fn evidence_map(
    g: &serde_json::Value,
    grid: &Path,
    setup: &beambench_galvo::bsl::calibration::CorrectionSetup,
) -> Option<LensMap> {
    native_reader::native_lens_map(g, grid, setup).ok()
}
pub(crate) fn evidence_camera(
    root: &Path,
) -> (
    Option<BslHeightTableDraft>,
    Option<BslCameraCalibrationDraft>,
) {
    (
        factory_values::height_table(root).map(|v| v.1),
        camera_calibration_in(root).map(|v| v.1),
    )
}

/// Use only the built-in decoder on the bounded, isolated configuration snapshot.
pub(crate) fn evidence_draft(root: &Path) -> ServiceResult<BslSetupDraft> {
    factory_values::read_folder(root, &native_reader::NativeReader)
}
#[cfg(all(windows, target_arch = "x86_64"))]
mod windows_source;

pub use board_read::{backup_bsl_board, read_bsl_from_board, read_bsl_from_board_with_record_id};
#[cfg(target_os = "macos")]
pub use mac_source::handle_reader_invocation;
#[cfg(all(windows, target_arch = "x86_64"))]
pub use windows_source::handle_reader_invocation;

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

/// A folder on this computer that holds one laser's saved settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslParameterRoot {
    pub dir: String,
    /// RFC 3339 time the settings were last written, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    /// Identifiers of the laser sources the folder holds settings for.
    #[serde(default)]
    pub sources: Vec<String>,
}

/// What setup found on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslSetupCandidates {
    /// A reader for a galvo laser's saved settings exists on this computer.
    pub import_supported: bool,
    /// This computer can read a galvo laser's own settings from the laser over USB.
    pub board_read_supported: bool,
    pub parameter_roots: Vec<BslParameterRoot>,
    /// The galvo board plugged in is not a Gweike G3's: it does not call itself
    /// SEA-LASER, as every Gweike G3 board has. Such a laser is saved as another laser.
    #[serde(default)]
    pub other_board: bool,
}

/// The owner's choice among the candidates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslSetupSelection {
    pub parameter_root: String,
}

/// Lens settings of one source and where its correction table is now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BslAlignment {
    pub offset_x_mm: f64,
    pub offset_y_mm: f64,
    pub rotation_deg: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BslAreaDraft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scanner_input: Option<beambench_galvo::bsl::lens_model::GalvoSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment: Option<BslAlignment>,
    pub profile: AreaProfile,
    /// Absolute path of the correction table. The draft never carries the
    /// table itself.
    pub grid_path: String,
    /// The source's lens map, read on a computer whose jobs need one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_map: Option<LensMap>,
}

/// Where the laser's autofocus height table is now. The draft never carries the
/// table itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslHeightTableDraft {
    /// Absolute path of the table.
    pub path: String,
    /// SHA-256 of the table, so a later change is seen before it is saved.
    pub sha256: String,
}

/// Where the laser's camera calibration is now. The draft never carries the
/// calibration itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslCameraCalibrationDraft {
    /// Absolute path of the calibration.
    pub path: String,
    /// SHA-256 of the calibration, so a later change is seen before it is saved.
    pub sha256: String,
}

/// The lens settings of each source. A Gweike G3 has both. A laser with one source
/// has the one that matches its kind: `red` for a fiber, `blue` for a diode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BslAreaDrafts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red: Option<BslAreaDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue: Option<BslAreaDraft>,
}

impl BslAreaDrafts {
    fn sources(&self) -> impl Iterator<Item = &BslAreaDraft> {
        self.red.iter().chain(&self.blue)
    }

    /// The field every source reaches.
    fn field_mm(&self) -> f64 {
        self.sources()
            .map(|source| source.profile.work_area_mm)
            .fold(f64::INFINITY, f64::min)
    }

    /// One source only, which no Gweike G3 has.
    fn is_single(&self) -> bool {
        self.sources().count() == 1
    }
}

/// Everything a reader found for one laser, before it is saved. A value that was
/// not found is left out and named in `unresolved`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BslSetupDraft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pen_timing: Option<beambench_core::galvo::GalvoTiming>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pen_timing_files: Vec<String>,
    #[serde(default)]
    pub use_pen_timing: bool,
    pub schema_version: u32,
    pub galvo: GalvoProfileSettings,
    #[serde(default)]
    pub area: Option<BslAreaDrafts>,
    /// The table autofocus reads heights from, when the reader found it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_table: Option<BslHeightTableDraft>,
    /// The calibration that places the camera picture, when the reader found it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_calibration: Option<BslCameraCalibrationDraft>,
    #[serde(default)]
    pub provenance: Vec<BslFieldProvenance>,
    #[serde(default)]
    pub unresolved: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// What the settings folder holds, in a few plain lines, for a bug report.
    /// Names and settings only, never a file's contents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
    /// What kind of laser the files that were read describe, which tells
    /// lasers with the same board apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<BslSetupShape>,
    /// What keeps jobs from starting on this laser, said at setup instead of
    /// at the first job.
    #[serde(default)]
    pub notices: Vec<BslSetupNotice>,
    /// The catalog facts that matched the files that were read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub catalog_facts: Vec<String>,
    /// Stable identifier of the galvo setup record stored for this read, so a
    /// quick report stays bound to this exact board attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
}

/// Something setup says about a laser before its first job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BslSetupNotice {
    /// A direct USB job cannot follow this fiber's power curve yet.
    PowerCurveNotPlain { source: String },
    /// This fiber's settings hold no power curve.
    PowerCurveMissing { source: String },
    /// A laser update turned jobs off for this laser. The note is by
    /// language code, with English always present.
    CatalogRefused {
        note: std::collections::BTreeMap<String, String>,
    },
}

/// Apply the laser catalog's galvo facts to what setup read. A fact is about
/// a settings file; it changes the source saved with that file's laser type.
/// Returns a finding line for each fact that applied.
fn apply_galvo_facts(draft: &mut BslSetupDraft, facts: &[GalvoFact]) -> Vec<String> {
    let files = draft
        .shape
        .as_ref()
        .map(|shape| shape.files.clone())
        .unwrap_or_default();
    let mut applied = Vec::new();
    for fact in facts {
        let mut used = false;
        if files.iter().any(|file| fact_matches_file(fact, file))
            && !draft.catalog_facts.contains(&fact.id)
        {
            draft.catalog_facts.push(fact.id.clone());
        }
        for file in files.iter().filter(|file| fact_matches_file(fact, file)) {
            let Some(source) = draft.galvo.sources.iter_mut().find(|source| {
                source.g3_laser_mode.is_some() && source.g3_laser_mode == file.laser_type
            }) else {
                continue;
            };
            used = true;
            match &fact.effect {
                GalvoFactEffect::Refuse { note } => {
                    // No lens map: the laser is saved, and its jobs do not start.
                    if let Some(area) = draft.area.as_mut() {
                        for side in [&mut area.blue, &mut area.red].into_iter().flatten() {
                            side.lens_map = None;
                        }
                    }
                    let notice = BslSetupNotice::CatalogRefused { note: note.clone() };
                    if !draft.notices.contains(&notice) {
                        draft.notices.push(notice);
                    }
                }
                GalvoFactEffect::FrequencyRange { min_khz, max_khz } => {
                    source.frequency_khz_min = *min_khz;
                    source.frequency_khz_max = *max_khz;
                    source.default_frequency_khz =
                        source.default_frequency_khz.clamp(*min_khz, *max_khz);
                    let lines = [
                        format!("sources.{}.frequency_khz_min", source.id),
                        format!("sources.{}.frequency_khz_max", source.id),
                    ];
                    draft.unresolved.retain(|field| !lines.contains(field));
                }
            }
        }
        if used {
            applied.push(format!("catalog fact {} applied", fact.id));
        }
    }
    applied
}

/// Settings read from a UV or CO₂ laser describe its source as a fiber or a
/// diode. When the laser in use is one, save the source as what it is. Its
/// own pulse curve is kept where the settings hold one.
fn use_pulse_source(draft: &mut BslSetupDraft, mut known: GalvoSource) {
    let [saved] = draft.galvo.sources.as_mut_slice() else {
        return;
    };
    let curve = saved.pwm_duty_map_percent.take();
    known.pwm_duty_map_percent = curve.or(known.pwm_duty_map_percent);
    known.g3_pen_pulses = saved.g3_pen_pulses.or(known.g3_pen_pulses);
    let old = format!("sources.{}.", saved.id);
    draft.provenance.retain_mut(|entry| {
        let Some(field) = entry.field.strip_prefix(&old) else {
            return true;
        };
        let kept = field.starts_with("g3_pen_pulses.")
            || (field == "pwm_duty_map_percent" && curve.is_some());
        entry.field = format!("sources.{}.{field}", known.id);
        kept
    });
    draft.unresolved.retain(|field| !field.starts_with(&old));
    draft.findings.push(format!(
        "source taken from the laser in use: {} (settings said {})",
        known.id, saved.id
    ));
    *saved = known;
}

/// What keeps a fiber source's jobs from starting. A diode's PWM curve is
/// followed already, so it is never noted.
fn power_curve_notices(galvo: &GalvoProfileSettings) -> Vec<BslSetupNotice> {
    galvo
        .sources
        .iter()
        .filter(|source| source.kind == GalvoSourceKind::Fiber)
        .filter_map(|source| {
            let name = if source.name.is_empty() {
                source.id.clone()
            } else {
                source.name.clone()
            };
            match &source.fiber_power_map_percent {
                None => Some(BslSetupNotice::PowerCurveMissing { source: name }),
                Some(map)
                    if !beambench_galvo::bsl::pulses::is_plain_power_curve(map)
                        && beambench_galvo::bsl::pulses::MopaPowerCurve::for_source(source)
                            .is_none() =>
                {
                    Some(BslSetupNotice::PowerCurveNotPlain { source: name })
                }
                Some(_) => None,
            }
        })
        .collect()
}

/// Reads a galvo laser's saved factory values on this computer.
pub trait BslFactorySource {
    fn discover(&self) -> ServiceResult<Vec<BslParameterRoot>>;
    /// The folder that holds the data of the installation at `root`.
    fn data_dir(&self, root: &Path) -> PathBuf {
        root.to_owned()
    }
    fn inspect(&self, selection: &BslSetupSelection) -> ServiceResult<BslSetupDraft>;
}

/// A made-up draft in a JSON file, for tests and for building the setup
/// screens. Correction table paths may be relative to the file's folder.
#[cfg(any(test, debug_assertions))]
struct FixtureSource {
    path: PathBuf,
}

#[cfg(any(test, debug_assertions))]
impl FixtureSource {
    fn dir(&self) -> PathBuf {
        self.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    fn draft(&self) -> ServiceResult<BslSetupDraft> {
        let text = fs::read_to_string(&self.path).map_err(|e| {
            ServiceError::invalid_input(format!("Reading the galvo setup draft: {e}"))
        })?;
        let mut draft: BslSetupDraft = serde_json::from_str(&text)
            .map_err(|e| ServiceError::invalid_input(format!("Invalid galvo setup draft: {e}")))?;
        if let Some(area) = draft.area.as_mut() {
            for source in [&mut area.red, &mut area.blue].into_iter().flatten() {
                source.grid_path = self
                    .dir()
                    .join(&source.grid_path)
                    .to_string_lossy()
                    .into_owned();
            }
        }
        Ok(draft)
    }
}

#[cfg(any(test, debug_assertions))]
impl BslFactorySource for FixtureSource {
    fn discover(&self) -> ServiceResult<Vec<BslParameterRoot>> {
        let draft = self.draft()?;
        Ok(vec![BslParameterRoot {
            dir: self.dir().to_string_lossy().into_owned(),
            modified: None,
            sources: draft.galvo.sources.into_iter().map(|s| s.id).collect(),
        }])
    }

    fn inspect(&self, _selection: &BslSetupSelection) -> ServiceResult<BslSetupDraft> {
        self.draft()
    }
}

/// The reader for this computer, when there is one. Debug builds can point at
/// a made-up draft with `BEAMBENCH_BSL_SETUP_FIXTURE`.
fn reader() -> Option<Box<dyn BslFactorySource>> {
    #[cfg(any(test, debug_assertions))]
    if let Some(path) = std::env::var_os("BEAMBENCH_BSL_SETUP_FIXTURE") {
        return Some(Box::new(FixtureSource { path: path.into() }));
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        Some(Box::new(windows_source::WindowsSource))
    }
    #[cfg(target_os = "macos")]
    {
        Some(Box::new(mac_source::MacSource))
    }
    #[cfg(not(any(all(windows, target_arch = "x86_64"), target_os = "macos")))]
    {
        None
    }
}

fn file_sha256(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Look for a galvo laser's saved settings on this computer.
pub fn discover_bsl_setup(_ctx: &ServiceContext) -> ServiceResult<BslSetupCandidates> {
    let reader = reader();
    let parameter_roots = match &reader {
        Some(reader) => reader.discover()?,
        None => Vec::new(),
    };
    // A laser that cannot be listed is not known to be another laser.
    let boards = beambench_galvo::usb_identity::list_galvo_usb_identities().unwrap_or_default();
    Ok(BslSetupCandidates {
        // Beam Bench reads a chosen settings folder itself where the
        // laser's software cannot.
        import_supported: true,
        board_read_supported: beambench_galvo::bsl::native::supported(),
        parameter_roots,
        other_board: other_board_plugged_in(&boards),
    })
}

/// The name every Gweike G3 board gives itself over USB.
const GWEIKE_G3_BOARD_NAME: &str = "SEA-LASER";

/// Every galvo board with the BSL USB identifier that is plugged in has a
/// name other than the Gweike G3's. With a Gweike G3 board among them, or none, nothing
/// shows that the laser is not a Gweike G3.
fn other_board_plugged_in(boards: &[beambench_galvo::usb_identity::GalvoUsbIdentity]) -> bool {
    let mut bsl = boards
        .iter()
        .filter(|board| board.is_bsl_board())
        .peekable();
    bsl.peek().is_some() && bsl.all(|board| board.product.as_deref() != Some(GWEIKE_G3_BOARD_NAME))
}

fn check_draft(draft: &BslSetupDraft) -> ServiceResult<()> {
    if draft.schema_version != SCHEMA_VERSION {
        return Err(ServiceError::invalid_input(format!(
            "This galvo setup draft is version {}. Beam Bench reads version {SCHEMA_VERSION}.",
            draft.schema_version
        )));
    }
    if draft
        .area
        .as_ref()
        .is_some_and(|area| area.sources().next().is_none())
    {
        return Err(ServiceError::invalid_input(
            "The laser settings are not usable: the lens settings name no source.",
        ));
    }
    draft.galvo.validate().map_err(|e| {
        ServiceError::invalid_input(format!("The laser settings are not usable: {e}."))
    })
}

/// Read one laser's saved settings into a draft. Nothing is saved.
///
/// What the folder held is kept for a later bug report, whether or not it
/// could be read: on a laser Beam Bench has not met, that is how we learn
/// what it is.
pub fn inspect_bsl_import(
    ctx: &ServiceContext,
    selection: BslSetupSelection,
) -> ServiceResult<BslSetupDraft> {
    inspect_bsl_import_with_record_id(ctx, selection, None)
}

/// Read one laser's saved settings into a draft, tagging the recorded setup
/// outcome with an optional caller-chosen `record_id` for correlation.
pub fn inspect_bsl_import_with_record_id(
    ctx: &ServiceContext,
    selection: BslSetupSelection,
    record_id: Option<&str>,
) -> ServiceResult<BslSetupDraft> {
    inspect_with_record_id(ctx, reader().as_deref(), &selection, record_id)
}

/// Read saved settings with the software that came with the laser where it
/// can, otherwise with Beam Bench's own reader: that software may be another
/// build than the one Beam Bench knows, or not run on this computer at all.
#[cfg(test)]
fn inspect_with(
    ctx: &ServiceContext,
    reader: Option<&dyn BslFactorySource>,
    selection: &BslSetupSelection,
) -> ServiceResult<BslSetupDraft> {
    inspect_with_record_id(ctx, reader, selection, None)
}

fn inspect_with_record_id(
    ctx: &ServiceContext,
    reader: Option<&dyn BslFactorySource>,
    selection: &BslSetupSelection,
    record_id: Option<&str>,
) -> ServiceResult<BslSetupDraft> {
    let root = Path::new(&selection.parameter_root);
    let read = match reader {
        Some(reader) => reader
            .inspect(selection)
            .or_else(|error| read_natively(&[reader.data_dir(root), root.to_owned()], Some(error))),
        None => read_natively(&[root.to_owned()], None),
    };
    record_read_with_id(ctx, read, None, record_id)
}

/// The first of `dirs` that holds a settings file, read by Beam Bench.
fn read_natively(dirs: &[PathBuf], missing: Option<ServiceError>) -> ServiceResult<BslSetupDraft> {
    let dir = dirs
        .iter()
        .find(|dir| {
            factory_values::FILES
                .iter()
                .any(|file| dir.join("config").join(file).is_file())
        })
        .ok_or_else(|| {
            missing.unwrap_or_else(|| {
                factory_values::fail("No settings file was found in this folder.")
            })
        })?;
    let mut draft = factory_values::read_folder(dir, &native_reader::NativeReader)?;
    draft
        .findings
        .insert(0, "read by Beam Bench, not by the laser's software".into());
    Ok(draft)
}

fn selected_board(
    selected: Option<&str>,
) -> Option<beambench_galvo::usb_identity::GalvoUsbIdentity> {
    let boards = super::usb_identity_diagnostics::current_listing().ok()?;
    let mut matching = boards
        .into_iter()
        .filter(|b| b.is_bsl_board() && selected.is_none_or(|p| b.port_path() == p));
    let board = matching.next()?;
    matching.next().is_none().then_some(board)
}

fn board_name(board: Option<&beambench_galvo::usb_identity::GalvoUsbIdentity>) -> Option<String> {
    board?
        .product
        .as_deref()
        .map(beambench_discovery::hardware_snapshot::sanitize_device_string)
        .filter(|name| !name.is_empty())
}

/// Remember the laser the files that were read came from, and give its
/// fingerprint. Setup goes on whether or not that works.
fn remember_shape(
    ctx: &ServiceContext,
    shape: Option<&BslSetupShape>,
) -> Option<beambench_common::onboarding::LaserFingerprint> {
    let shape = shape.filter(|shape| !shape.files.is_empty())?;
    match crate::ops::onboarding::remember_galvo_laser(ctx, shape) {
        Ok(laser) => Some(laser.fingerprint),
        Err(error) => {
            tracing::warn!(%error, "Could not remember the galvo laser setup read");
            None
        }
    }
}

/// The board's name in front of what setup found, and the shape named too.
fn name_board(
    board_name: Option<&String>,
    findings: &mut Vec<String>,
    shape: Option<&mut BslSetupShape>,
) {
    if let Some(name) = board_name {
        findings.insert(0, format!("board name: {name}"));
    }
    if let Some(shape) = shape {
        shape.board_name = board_name.cloned();
    }
}

fn sanitize_record_id(record_id: Option<&str>) -> Option<String> {
    record_id
        .map(str::trim)
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 64
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        })
        .map(str::to_owned)
}

/// Keep the last read for Send laser details, outside the wizard's session,
/// with a unique `record_id` in bounded history so another board read cannot
/// overwrite the diagnostics attached to a pending report.
fn keep_record(ctx: &ServiceContext, mut record: GalvoSetupRecord) -> String {
    static NEXT_RECORD_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    const MAX_HISTORY: usize = 16;
    record.record_id = sanitize_record_id(record.record_id.as_deref());
    let assigned = record.record_id.clone().unwrap_or_else(|| {
        let id = NEXT_RECORD_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("galvo-setup-{id}")
    });
    record.record_id = Some(assigned.clone());
    if let Ok(mut history) = ctx.galvo_setup_history.lock() {
        history.push(record.clone());
        if history.len() > MAX_HISTORY {
            let overflow = history.len() - MAX_HISTORY;
            history.drain(0..overflow);
        }
    }
    if let Ok(mut last) = ctx.last_galvo_setup.lock() {
        *last = Some(record);
    }
    assigned
}

/// Keep a scrubbed BSL connection handshake failure for quick onboarding reports.
/// Never carries identifying USB bus/port topology or configuration contents.
#[cfg(test)]
pub(crate) fn record_connect_failure(
    ctx: &ServiceContext,
    selected: Option<&str>,
    error: &str,
) -> String {
    record_connect_failure_with_id(ctx, selected, error, None)
}

pub(crate) fn record_connect_failure_with_id(
    ctx: &ServiceContext,
    selected: Option<&str>,
    error: &str,
    record_id: Option<&str>,
) -> String {
    let mut findings = vec!["step: connecting to the laser".to_owned()];
    let mut board = selected_board(selected);
    if let Some(identity) = &mut board {
        identity.device_version = None;
        findings.insert(0, identity.summary_line_without_location());
    }
    name_board(board_name(board.as_ref()).as_ref(), &mut findings, None);
    let scrubbed = super::onboarding::scrub_text(error);
    keep_record(
        ctx,
        GalvoSetupRecord {
            record_id: sanitize_record_id(record_id),
            fingerprint: None,
            shape: None,
            findings,
            outcome: format!("failed: {scrubbed}"),
        },
    )
}

/// Check a read draft and keep what was found for a bug report, whether or
/// not it could be read.
fn record_read_with_id(
    ctx: &ServiceContext,
    mut read: ServiceResult<BslSetupDraft>,
    selected: Option<&str>,
    record_id: Option<&str>,
) -> ServiceResult<BslSetupDraft> {
    let facts = super::laser_catalog::current_catalog().galvo_facts;
    let mut board = selected_board(selected);
    if let Some(identity) = &mut board {
        identity.device_version = None;
        let summary = [identity.summary_line_without_location()];
        match &mut read {
            Ok(d) => d.findings.extend(summary),
            Err(e) => *e = board_read::with_findings(e.clone(), &summary),
        }
    }
    record_read_with_record_id(ctx, read, board_name(board.as_ref()), &facts, record_id)
}

#[cfg(test)]
fn record_read_with(
    ctx: &ServiceContext,
    read: ServiceResult<BslSetupDraft>,
    board_name: Option<String>,
    facts: &[GalvoFact],
) -> ServiceResult<BslSetupDraft> {
    record_read_with_record_id(ctx, read, board_name, facts, None)
}

fn record_read_with_record_id(
    ctx: &ServiceContext,
    read: ServiceResult<BslSetupDraft>,
    board_name: Option<String>,
    facts: &[GalvoFact],
    record_id: Option<&str>,
) -> ServiceResult<BslSetupDraft> {
    let mut fingerprint = None;
    let mut named = false;
    let read = read.and_then(|mut draft| {
        name_board(
            board_name.as_ref(),
            &mut draft.findings,
            draft.shape.as_mut(),
        );
        named = true;
        fingerprint = remember_shape(ctx, draft.shape.as_ref());
        // Corrections published since this release, before anything is checked.
        let applied = apply_galvo_facts(&mut draft, facts);
        draft.findings.extend(applied);
        if let Some(source) = super::machine::active_profile(ctx)
            .ok()
            .and_then(|profile| profile.preset_id)
            .and_then(|id| super::profiles::bsl_pulse_source(&id))
        {
            use_pulse_source(&mut draft, source);
        }
        draft.notices.extend(power_curve_notices(&draft.galvo));
        for notice in &draft.notices {
            if let Ok(value) = serde_json::to_value(notice) {
                draft.findings.push(format!(
                    "notice: {} {}",
                    value["kind"],
                    value["source"].as_str().unwrap_or("")
                ));
            }
        }
        draft
            .findings
            .extend(draft.warnings.iter().map(|v| format!("warning: {v}")));
        draft
            .findings
            .extend(draft.unresolved.iter().map(|v| format!("unresolved: {v}")));
        check_draft(&draft).map_err(|mut error| {
            error.message = findings::attach(
                &error.message,
                &findings::Notes {
                    findings: draft.findings.clone(),
                    shape: draft.shape.clone(),
                },
            );
            error
        })?;
        Ok(draft)
    });
    match read {
        Ok(mut draft) => {
            ctx.record_support_diagnostic(
                SETUP_LOG,
                "read",
                json!({
                    "found": draft.findings,
                    "sources": draft.galvo.sources.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
                    "lens_settings": draft.area.is_some(),
                    "lens_maps": draft.area.as_ref().is_some_and(|area| {
                        area.sources().all(|source| source.lens_map.is_some())
                    }),
                    "door_input": draft.galvo.cover_input_bit.is_some(),
                    "source_switch": draft.galvo.g3_source_selector.is_some(),
                    "not_found": draft.unresolved,
                    "warnings": draft.warnings,
                }),
            );
            let assigned_id = keep_record(
                ctx,
                GalvoSetupRecord {
                    record_id: sanitize_record_id(record_id),
                    fingerprint,
                    shape: draft.shape.clone(),
                    findings: draft.findings.clone(),
                    outcome: "read".to_owned(),
                },
            );
            draft.record_id = Some(assigned_id);
            Ok(draft)
        }
        Err(mut error) => {
            let (message, mut notes) = findings::detach(&error.message);
            // A draft that was read but not usable was named and remembered above.
            if !named {
                name_board(
                    board_name.as_ref(),
                    &mut notes.findings,
                    notes.shape.as_mut(),
                );
                fingerprint = remember_shape(ctx, notes.shape.as_ref());
            }
            error.message = message;
            ctx.record_support_diagnostic(
                SETUP_LOG,
                "failed",
                json!({ "found": notes.findings, "error": error.message }),
            );
            keep_record(
                ctx,
                GalvoSetupRecord {
                    record_id: sanitize_record_id(record_id),
                    fingerprint,
                    shape: notes.shape,
                    findings: notes.findings,
                    outcome: format!("failed: {}", error.message),
                },
            );
            Err(error)
        }
    }
}

fn bsl_dir(profile_id: MachineProfileId) -> ServiceResult<PathBuf> {
    Ok(crate::persist::data_dir()
        .ok_or_else(|| ServiceError::persistence("Could not determine the app data folder"))?
        .join("g3")
        .join(profile_id.to_string()))
}

/// Read the imported table for offline review. No focus reference is changed.
pub fn bsl_height_points(profile_id: MachineProfileId) -> ServiceResult<Vec<[f64; 3]>> {
    let path = height_table_path(profile_id)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    use std::io::Read;
    let mut text = String::new();
    fs::File::open(path)?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    if text.len() > 1024 * 1024 {
        return Err(ServiceError::invalid_input("Height table exceeds 1 MiB."));
    }
    super::camera::bsl_height::check_table(&text).map_err(ServiceError::invalid_input)?;
    super::camera::bsl_height::parse_points(&text).map_err(ServiceError::invalid_input)
}

/// Where setup keeps a profile's autofocus height table.
pub(crate) fn height_table_path(profile_id: MachineProfileId) -> ServiceResult<PathBuf> {
    Ok(bsl_dir(profile_id)?.join(HEIGHT_TABLE))
}

/// Where setup keeps a profile's camera calibration.
pub(crate) fn camera_calibration_path(profile_id: MachineProfileId) -> ServiceResult<PathBuf> {
    Ok(bsl_dir(profile_id)?.join(CAMERA_CALIBRATION))
}

/// The camera calibration saved with an installation's data, with the name
/// of the camera folder it is in. Left out unless there is exactly one and it
/// reads as one that says where the camera is.
fn camera_calibration_in(data: &Path) -> Option<(String, BslCameraCalibrationDraft)> {
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    let mut found = fs::read_dir(data.join(CAMERA_FOLDERS))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path().join(CAMERA_CALIBRATION_FILE)))
        .filter(|path| path.is_file());
    let path = found.next()?;
    if found.next().is_some() || fs::metadata(&path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    super::camera::bsl_lens::parse_factory(&bytes)
        .ok()?
        .surface?;
    let folder = path.parent()?.file_name()?.to_string_lossy().into_owned();
    Some((
        folder,
        BslCameraCalibrationDraft {
            path: path.to_string_lossy().into_owned(),
            sha256: format!("{:x}", Sha256::digest(&bytes)),
        },
    ))
}

/// The camera calibration in `data`, when it is of the machine whose height
/// table setup saved at `saved_table`: the two lie side by side in the
/// installation, and every machine has its own height table.
fn calibration_of_the_same_machine(data: &Path, saved_table: &Path) -> Option<Vec<u8>> {
    let (_, found) = camera_calibration_in(data)?;
    let beside = Path::new(&found.path).with_file_name(HEIGHT_TABLE_FILE);
    if fs::read(saved_table).ok()? != fs::read(beside).ok()? {
        return None;
    }
    fs::read(&found.path).ok()
}

/// The camera calibration for a profile that setup saved before it copied
/// one: taken from this computer's installation when there is exactly one
/// and it is of the same machine, and saved with the profile.
pub(crate) fn fetch_camera_calibration(
    profile_id: MachineProfileId,
) -> ServiceResult<Option<Vec<u8>>> {
    let Some(reader) = reader() else {
        return Ok(None);
    };
    let roots = reader.discover().unwrap_or_default();
    let [root] = roots.as_slice() else {
        return Ok(None);
    };
    let Some(bytes) = calibration_of_the_same_machine(
        &reader.data_dir(Path::new(&root.dir)),
        &height_table_path(profile_id)?,
    ) else {
        return Ok(None);
    };
    let path = camera_calibration_path(profile_id)?;
    let persistence = |e: std::io::Error| {
        ServiceError::persistence(format!("Saving the camera calibration failed: {e}"))
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(persistence)?;
    }
    let staged = path.with_extension("tmp");
    fs::write(&staged, &bytes)
        .and_then(|()| fs::rename(&staged, &path))
        .map_err(persistence)?;
    Ok(Some(bytes))
}

/// What setup copies from the laser's saved settings into the profile's
/// own folder.
#[derive(Clone, Copy)]
struct FactoryFiles<'a> {
    area: &'a BslAreaDrafts,
    /// What the laser's source is, when it has only one.
    only_source: Option<GalvoSourceKind>,
    height_table: Option<&'a BslHeightTableDraft>,
    camera_calibration: Option<&'a BslCameraCalibrationDraft>,
}

/// Copy both correction tables beside a new Area file in `staging`, and the
/// height table and the camera calibration when there is one, each checked
/// against the fingerprint the draft recorded for it.
fn write_area(staging: &Path, files: &FactoryFiles) -> ServiceResult<()> {
    let FactoryFiles {
        area,
        only_source,
        height_table,
        camera_calibration,
    } = *files;
    let persistence = |what: &str, e: std::io::Error| {
        ServiceError::persistence(format!("Saving the {what} failed: {e}"))
    };
    fs::create_dir_all(staging).map_err(|e| persistence("lens settings", e))?;
    let mut profiles = serde_json::Map::new();
    for (key, name, lens_name, source) in [
        ("red", RED_GRID, RED_LENS_MAP, &area.red),
        ("blue", BLUE_GRID, BLUE_LENS_MAP, &area.blue),
    ] {
        let Some(source) = source else {
            continue;
        };
        let bytes = fs::read(&source.grid_path).map_err(|e| {
            ServiceError::invalid_input(format!(
                "Reading the {key} lens correction table failed: {e}"
            ))
        })?;
        let digest = format!("{:x}", Sha256::digest(&bytes));
        if !source.profile.grid_sha256.eq_ignore_ascii_case(&digest) {
            return Err(ServiceError::invalid_input(format!(
                "The {key} lens correction table changed since it was read. Run galvo setup again."
            )));
        }
        fs::write(staging.join(name), &bytes).map_err(|e| persistence("lens correction", e))?;
        let mut profile = source.profile.clone();
        profile.grid_file = PathBuf::from(name);
        profile.lens_map_file = None;
        if let Some(map) = &source.lens_map {
            let text = serde_json::to_string(map)
                .map_err(|e| ServiceError::internal(format!("Encoding the lens map: {e}")))?;
            fs::write(staging.join(lens_name), text).map_err(|e| persistence("lens map", e))?;
            profile.lens_map_file = Some(PathBuf::from(lens_name));
        }
        // Lens settings are found again by the kind of their source.
        let key = match only_source {
            Some(GalvoSourceKind::Uv) => "uv",
            Some(GalvoSourceKind::Co2) => "co2",
            _ => key,
        };
        profiles.insert(
            key.to_owned(),
            serde_json::to_value(profile)
                .map_err(|e| ServiceError::internal(format!("Encoding lens settings: {e}")))?,
        );
    }
    let text = serde_json::to_string_pretty(&serde_json::Value::Object(profiles))
        .map_err(|e| ServiceError::internal(format!("Encoding lens settings: {e}")))?;
    fs::write(staging.join(AREA_FILE), text).map_err(|e| persistence("lens settings", e))?;
    if let Some(table) = height_table {
        let unusable = |why: &dyn std::fmt::Display| {
            ServiceError::invalid_input(format!("Reading the autofocus height table failed: {why}"))
        };
        let bytes = fs::read(&table.path).map_err(|e| unusable(&e))?;
        if !table
            .sha256
            .eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(&bytes)))
        {
            return Err(ServiceError::invalid_input(
                "The autofocus height table changed since it was read. Run galvo setup again.",
            ));
        }
        std::str::from_utf8(&bytes)
            .map_err(|e| e.to_string())
            .and_then(super::camera::bsl_height::check_table)
            .map_err(|e| unusable(&e))?;
        fs::write(staging.join(HEIGHT_TABLE), bytes)
            .map_err(|e| persistence("autofocus height table", e))?;
    }
    if let Some(calibration) = camera_calibration {
        let unusable = |why: &dyn std::fmt::Display| {
            ServiceError::invalid_input(format!("Reading the camera calibration failed: {why}"))
        };
        let bytes = fs::read(&calibration.path).map_err(|e| unusable(&e))?;
        if !calibration
            .sha256
            .eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(&bytes)))
        {
            return Err(ServiceError::invalid_input(
                "The camera calibration changed since it was read. Run galvo setup again.",
            ));
        }
        super::camera::bsl_lens::parse_factory(&bytes).map_err(|e| unusable(&e))?;
        fs::write(staging.join(CAMERA_CALIBRATION), bytes)
            .map_err(|e| persistence("camera calibration", e))?;
    }
    // Read the copy back the way a job will, so a table that does not cover
    // its field is refused here and not at the first job.
    super::bsl_calibration::read_source_grids(&staging.join(AREA_FILE)).map(|_| ())
}

fn unique_name(name: &str, existing: &[MachineProfile]) -> String {
    let base = match name.trim() {
        "" => DEFAULT_NAME,
        name => name,
    };
    let taken = |candidate: &str| existing.iter().any(|profile| profile.name == candidate);
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|candidate| !taken(candidate))
        .expect("an unused number exists")
}

// A USB ID or a user-editable name cannot identify a machine. Catalog
// corrections can update a prior import only when its calibration matches.
fn matches_import(profile: &MachineProfile, files: &FactoryFiles) -> bool {
    let Some(galvo) = profile.galvo.as_ref().filter(|g| g.g3_import.is_some()) else {
        return false;
    };
    // A local calibration or pen-timing variant is a separate profile. A later
    // catalog correction must not silently replace it or collide with the
    // original import.
    if galvo.g3_import.as_ref().is_some_and(|r| {
        r.provenance
            .iter()
            .any(|p| p.field == "area.local_alignment" || p.field == "timing.pen_import")
    }) {
        return false;
    }
    let Ok(dir) = bsl_dir(profile.id) else {
        return false;
    };
    if galvo.g3_area_profile.as_deref().map(Path::new) != Some(dir.join(AREA_FILE).as_path()) {
        return false;
    }
    for (grid, source) in [(RED_GRID, &files.area.red), (BLUE_GRID, &files.area.blue)] {
        let path = dir.join(grid);
        match source {
            Some(s)
                if file_sha256(&path)
                    .is_ok_and(|h| h.eq_ignore_ascii_case(&s.profile.grid_sha256)) => {}
            None if !path.exists() => {}
            _ => return false,
        }
    }
    files.height_table.is_none_or(|h| {
        file_sha256(&dir.join(HEIGHT_TABLE))
            .is_ok_and(|digest| digest.eq_ignore_ascii_case(&h.sha256))
    })
}

/// Keep input wiring independent from the end-of-job output. A user can
/// change the factory mapping or explicitly turn off an imported signal.
fn corrected_io(
    saved: beambench_core::galvo::GalvoIoConfig,
    imported: beambench_core::galvo::GalvoIoConfig,
    previously_imported: bool,
) -> beambench_core::galvo::GalvoIoConfig {
    use beambench_core::galvo::GalvoIoConfig;
    let output = |io: GalvoIoConfig| (io.done_output_bit, io.done_active_high, io.done_pulse_ms);
    let previous = output(saved);
    if (previously_imported && previous == output(GalvoIoConfig::mecpow_x1()))
        || (!previously_imported && previous == output(GalvoIoConfig::default()))
    {
        GalvoIoConfig {
            done_output_bit: imported.done_output_bit,
            done_active_high: imported.done_active_high,
            done_pulse_ms: imported.done_pulse_ms,
            ..saved
        }
    } else {
        saved
    }
}

/// Create the profile, with its lens files when the draft has them, and make
/// it the active machine. Either everything is saved or nothing is.
fn install(
    ctx: &ServiceContext,
    name: &str,
    mut galvo: GalvoProfileSettings,
    files: Option<FactoryFiles>,
    correction: bool,
    notes: &str,
) -> ServiceResult<MachineProfile> {
    galvo.validate().map_err(|e| {
        ServiceError::invalid_input(format!("The laser settings are not usable: {e}."))
    })?;

    let settings_edit = ctx.lock_settings_edits();
    let existing = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .machine_profiles
        .clone();
    let mut matches = existing
        .iter()
        .filter(|p| correction && files.as_ref().is_some_and(|f| matches_import(p, f)));
    let previous = matches.next();
    if matches.next().is_some() {
        return Err(ServiceError::invalid_state(
            "Multiple profiles use this calibration. Resolve duplicate profiles before applying the setup update.",
        ));
    }
    let (id, name) = match previous {
        Some(p) => (p.id, p.name.clone()),
        None => (
            super::profiles::fresh_profile_id(&existing),
            unique_name(name, &existing),
        ),
    };
    let dir = bsl_dir(id)?;
    // Never delete or overwrite a backup left behind by an interrupted
    // update. A separate path also avoids reusing a locked Windows directory.
    let backup = dir.with_extension(format!("previous-{}", uuid::Uuid::new_v4()));
    if let Some(saved) = previous.and_then(|p| p.galvo.as_ref()) {
        galvo.pointer_offset_x_mm = saved.pointer_offset_x_mm;
        galvo.pointer_offset_y_mm = saved.pointer_offset_y_mm;
        galvo.pointer_scale_x_pct = saved.pointer_scale_x_pct;
        galvo.pointer_scale_y_pct = saved.pointer_scale_y_pct;
        galvo.mirror_distance_mm = saved.mirror_distance_mm;
        galvo.z_axis = saved.z_axis;
        galvo.relative_lift_blocked |= saved.relative_lift_blocked;
        if galvo.relative_lift_blocked {
            galvo.z_axis.enabled = false;
        }
        galvo.timing = saved.timing;
        // A correction update keeps the owner's wiring, including a
        // completion signal they switched off after an earlier import.
        let had_completion = saved.g3_import.as_ref().is_some_and(|import| {
            import
                .provenance
                .iter()
                .any(|field| field.field == "io.done_output_bit")
        });
        // Keep the original source of an explicitly disabled signal across
        // a correction that no longer includes the output assignment.
        if had_completion
            && saved.io.done_output_bit.is_none()
            && galvo.io.done_output_bit.is_none()
            && let (Some(old), Some(new)) = (&saved.g3_import, &mut galvo.g3_import)
        {
            new.provenance.extend(
                old.provenance
                    .iter()
                    .filter(|field| field.field == "io.done_output_bit")
                    .cloned(),
            );
        }
        galvo.io = corrected_io(saved.io, galvo.io, had_completion);
        galvo
            .validate()
            .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
        if saved.cover_input_bit == galvo.cover_input_bit
            && saved.cover_alarm_high == galvo.cover_alarm_high
        {
            galvo.cover_check_disabled = saved.cover_check_disabled;
        }
    }
    let field = match files {
        Some(files) => {
            let area = files.area;
            let staging = dir.with_extension("tmp");
            let _ = fs::remove_dir_all(&staging);
            let staged = write_area(&staging, &files).and_then(|()| {
                if previous.is_some() {
                    for name in [HEIGHT_TABLE, CAMERA_CALIBRATION] {
                        let old = dir.join(name);
                        let new = staging.join(name);
                        if !new.exists() && old.try_exists()? {
                            fs::copy(old, new)?;
                        }
                    }
                    fs::rename(&dir, &backup).map_err(|e| {
                        ServiceError::persistence(format!(
                            "Keeping previous lens settings failed: {e}"
                        ))
                    })?;
                }
                fs::rename(&staging, &dir).map_err(|e| {
                    if previous.is_some() {
                        let _ = fs::rename(&backup, &dir);
                    }
                    ServiceError::persistence(format!("Saving the lens settings failed: {e}"))
                })
            });
            if let Err(error) = staged {
                let _ = fs::remove_dir_all(&staging);
                return Err(error);
            }
            galvo.g3_area_profile = Some(dir.join(AREA_FILE).to_string_lossy().into_owned());
            let field = area.field_mm();
            (field, field)
        }
        None => (galvo.field_width_mm, galvo.field_height_mm),
    };
    let mut defaults = previous.cloned().unwrap_or_default();
    if previous.is_none() {
        defaults.frame_continuously = true;
    }
    let profile = MachineProfile {
        id,
        name,
        bed_width_mm: field.0,
        bed_height_mm: field.1,
        max_speed_mm_min: beambench_core::machine_profile::BSL_MAX_SPEED_MM_MIN,
        firmware_type: "bsl".to_owned(),
        notes: previous.map_or_else(|| notes.to_owned(), |p| p.notes.clone()),
        galvo: Some(galvo),
        ..defaults
    };

    let published = (|| {
        let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        let mut candidate = settings.clone();
        if let Some(saved) = candidate.machine_profiles.iter_mut().find(|p| p.id == id) {
            *saved = profile.clone();
        } else {
            candidate.machine_profiles.push(profile.clone());
        }
        candidate.active_profile_id = Some(id);
        // Persist before publishing in memory, so a disk failure leaves the
        // profile list and the active machine as they were.
        crate::persist::save_settings(&candidate).map_err(|e| {
            ServiceError::persistence(format!("Failed to persist the galvo machine profile: {e}"))
        })?;
        *settings = candidate;
        Ok(())
    })();
    if let Err(error) = published {
        if files.is_some() {
            let _ = fs::remove_dir_all(&dir);
            if previous.is_some() {
                fs::rename(&backup, &dir).map_err(|e| {
                    ServiceError::persistence(format!(
                        "Restoring previous lens settings failed: {e}"
                    ))
                })?;
            }
        }
        return Err(error);
    }
    if previous.is_some() {
        let _ = fs::remove_dir_all(backup);
    }
    drop(settings_edit);

    super::machine::refresh_bsl_session(ctx);
    super::planning::invalidate_plan_cache(ctx)?;
    ctx.emit_event(
        "profile.saved",
        json!({ "profile": events::profile_summary(&profile) }),
    );
    ctx.emit_event("profile.activated", json!({ "profile_id": id }));
    Ok(profile)
}

// Build a new local map only from a table that reproduces the reviewed map.
// An unavailable or refused map must never become usable through an edit.
fn align_source(side: &mut BslAreaDraft, change: BslAlignment) -> ServiceResult<()> {
    use beambench_galvo::bsl::lens_model::{CorrectionTable, LensModel};
    let err = ServiceError::invalid_input;
    let mut input = side
        .scanner_input
        .clone()
        .ok_or_else(|| err("Missing lens inputs.".to_owned()))?;
    let mut profile = side.profile.clone();
    let path = Path::new(&side.grid_path);
    let dir = path
        .parent()
        .ok_or_else(|| err("Missing table folder.".to_owned()))?;
    profile.grid_file = PathBuf::from(
        path.file_name()
            .ok_or_else(|| err("Missing table name.".to_owned()))?,
    );
    let setup = profile.load(dir).map_err(err)?.setup();
    let bytes = fs::read(path)?;
    if format!("{:x}", Sha256::digest(&bytes)) != setup.grid_sha256 {
        return Err(err("The correction table changed.".to_owned()));
    }
    let table = CorrectionTable::parse(&bytes).map_err(err)?;
    let original = LensModel::new(&table, &input)
        .and_then(|m| m.sample(&setup))
        .map_err(err)?;
    if side.lens_map.as_ref() != Some(&original)
        || input.offset.x != profile.offset_x_mm
        || input.offset.y != profile.offset_y_mm
        || input.rotate_angle != profile.rotation_deg
    {
        return Err(err(
            "The original lens map cannot be verified. Read the settings again.".to_owned(),
        ));
    }
    if ![change.offset_x_mm, change.offset_y_mm, change.rotation_deg]
        .iter()
        .all(|v| v.is_finite())
        || (change.offset_x_mm - input.offset.x).hypot(change.offset_y_mm - input.offset.y) > 2.0
        || (change.rotation_deg - input.rotate_angle).abs() > 2.0
    {
        return Err(err("Local alignment is limited to 2 mm translation and 2 degrees from the imported values.".to_owned()));
    }
    input.offset.x = change.offset_x_mm;
    input.offset.y = change.offset_y_mm;
    input.rotate_angle = change.rotation_deg;
    profile.offset_x_mm = input.offset.x;
    profile.offset_y_mm = input.offset.y;
    profile.rotation_deg = input.rotate_angle;
    let updated = profile.load(dir).map_err(err)?.setup();
    let map = LensModel::new(&table, &input)
        .and_then(|m| m.sample(&updated))
        .map_err(err)?;
    side.profile = profile;
    side.lens_map = Some(map);
    side.scanner_input = Some(input);
    Ok(())
}

/// Save a reviewed draft as a new machine profile and make it active.
///
/// `other_machine` records that the owner said the laser is not a Gweike G3.
pub fn apply_bsl_import(
    ctx: &ServiceContext,
    draft: BslSetupDraft,
    name: String,
    other_machine: bool,
) -> ServiceResult<MachineProfile> {
    check_draft(&draft)?;
    let mut draft = draft;
    let mut notes = String::from("Added by galvo setup from this laser's own saved settings.");
    let mut adjusted = false;
    if let Some(area) = draft.area.as_mut() {
        for (color, side) in [("red", &mut area.red), ("blue", &mut area.blue)] {
            if let Some(side) = side
                && let Some(change) = side.alignment.take()
            {
                align_source(side, change)?;
                adjusted = true;
                draft.provenance.retain(|p| {
                    !["offset_x_mm", "offset_y_mm", "rotation_deg"]
                        .iter()
                        .any(|key| p.field == format!("area.{color}.{key}"))
                });
                notes.push_str(&format!(
                    " Local {color} alignment (X mm, Y mm, degrees) = {}, {}, {}.",
                    side.profile.offset_x_mm, side.profile.offset_y_mm, side.profile.rotation_deg
                ));
            }
        }
    }
    if adjusted {
        draft.provenance.push(BslFieldProvenance {
            field: "area.local_alignment".into(),
            file: AREA_FILE.into(),
            key: "offset_x_mm, offset_y_mm, rotation_deg".into(),
            units: None,
            kind: beambench_core::galvo::BslProvenanceKind::Derived,
        });
    }
    if draft.use_pen_timing {
        let timing = draft
            .pen_timing
            .ok_or_else(|| ServiceError::invalid_input("No common saved timing."))?;
        super::profiles::validate_bsl_timing(&timing)?;
        draft.galvo.timing = beambench_core::galvo::GalvoTiming {
            mark_end_delay_us: draft.galvo.timing.mark_end_delay_us,
            stroke_end_delay_us: draft.galvo.timing.stroke_end_delay_us,
            ..timing
        };
        let timing_file = if draft.pen_timing_files.is_empty() {
            "lcsparam.cfg".to_owned()
        } else {
            draft.pen_timing_files.join(", ")
        };
        draft.provenance.push(BslFieldProvenance {
            field: "timing.pen_import".into(),
            file: timing_file,
            key: "penPars.params".into(),
            units: None,
            kind: beambench_core::galvo::BslProvenanceKind::Derived,
        });
        adjusted = true;
        notes.push_str(" Scanner timing taken from the common saved pens.");
    }
    if adjusted
        && ctx
            .session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .is_some()
    {
        return Err(ServiceError::invalid_state(
            "Disconnect before changing laser parameters.",
        ));
    }
    let shape = draft.shape.clone();
    let facts = draft.catalog_facts.clone();
    let mut galvo = draft.galvo;
    // Every Gweike G3 has two sources, a door input and a switch between the
    // sources, so a laser without one of them is another laser. So is one
    // with a laser type other than its MOPA fiber (3) and PWM diode (0).
    galvo.other_bsl_machine = other_machine
        || draft.area.as_ref().is_some_and(BslAreaDrafts::is_single)
        || galvo.cover_input_bit.is_none()
        || galvo.g3_source_selector.is_none()
        || galvo.sources.iter().any(|source| {
            source
                .g3_laser_mode
                .is_some_and(|mode| !matches!(mode, 0 | 3))
        });
    // Factory source selection alone does not establish the motor command
    // or its direction. A two-source X1 takes absolute thickness.
    if galvo.other_bsl_machine && galvo.sources.len() > 1 {
        galvo.relative_lift_blocked = true;
        galvo.z_axis.enabled = false;
    }
    galvo.g3_import = Some(BslImportRecord {
        schema_version: draft.schema_version,
        imported_at: Utc::now().to_rfc3339(),
        provenance: draft.provenance,
        unresolved: draft.unresolved,
    });
    galvo.include_g3_color_pulse();
    let only_source = match galvo.sources.as_slice() {
        [source] => Some(source.kind),
        _ => None,
    };
    install(
        ctx,
        &name,
        galvo,
        draft.area.as_ref().map(|area| FactoryFiles {
            area,
            only_source,
            height_table: draft.height_table.as_ref(),
            camera_calibration: draft.camera_calibration.as_ref(),
        }),
        !adjusted && !facts.is_empty(),
        &notes,
    )
    .inspect(|profile| name_remembered(ctx, shape.as_ref(), &profile.name, &facts))
}

/// The standard two-source galvo laser with none of the machine's own values.
fn basic_galvo() -> GalvoProfileSettings {
    let source = |id: &str, name: &str, kind| GalvoSource {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        ..GalvoSource::default()
    };
    GalvoProfileSettings {
        sources: vec![
            source("fiber", "Fiber", GalvoSourceKind::Fiber),
            source("diode", "Diode", GalvoSourceKind::Diode),
        ],
        ..GalvoProfileSettings::default()
    }
}

/// Add a named galvo laser with standard values and make it active. It can connect and
/// read status. Framing, the lift and jobs need the machine's own values.
///
/// `other_machine` records that the owner said the laser is not a Gweike G3.
pub fn add_basic_bsl(
    ctx: &ServiceContext,
    name: String,
    other_machine: bool,
) -> ServiceResult<MachineProfile> {
    let shape = ctx
        .last_galvo_setup
        .lock()
        .ok()
        .and_then(|last| last.as_ref().and_then(|record| record.shape.clone()));
    install(
        ctx,
        &name,
        GalvoProfileSettings {
            other_bsl_machine: other_machine,
            ..basic_galvo()
        },
        None,
        false,
        "Added by galvo setup with standard values. Jobs need this laser's own settings.",
    )
    .inspect(|profile| name_remembered(ctx, shape.as_ref(), &profile.name, &[]))
}

/// Give the remembered laser setup read the name it was saved with, and note
/// the catalog facts its setup ran with.
fn name_remembered(
    ctx: &ServiceContext,
    shape: Option<&BslSetupShape>,
    name: &str,
    facts: &[String],
) {
    let Some(shape) = shape else {
        return;
    };
    let signature = shape.signature();
    if let Err(error) = crate::ops::onboarding::name_galvo_laser(ctx, &signature, name) {
        tracing::warn!(%error, "Could not name the remembered galvo laser");
    }
    if let Err(error) = crate::ops::onboarding::galvo_setup_ran_for_name(&signature, name, facts) {
        tracing::warn!(%error, "Could not note that galvo setup ran");
    }
}

/// Remove the lens files setup saved for a profile that no longer exists.
pub(crate) fn remove_profile_files(profile_id: MachineProfileId) {
    #[cfg(test)]
    if !crate::test_support::persistence_enabled_for_current_test() {
        return;
    }
    if let Ok(dir) = bsl_dir(profile_id) {
        let _ = fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::PersistTestGuard;
    use beambench_core::AppSettings;

    /// A made-up correction table: the header a real one starts with and the
    /// two sizes Beam Bench reads from it.
    fn grid(galvo_size_mm: f64, work_area_mm: f64) -> Vec<u8> {
        let mut grid = vec![0u8; 256];
        grid[..7].copy_from_slice(b"BSLCLDT");
        grid[10..18].copy_from_slice(&galvo_size_mm.to_le_bytes());
        grid[18..26].copy_from_slice(&work_area_mm.to_le_bytes());
        grid
    }

    fn area_draft(dir: &Path, file: &str, work_area_mm: f64) -> BslAreaDraft {
        let bytes = grid(185.0, 170.0);
        let path = dir.join(file);
        fs::write(&path, &bytes).unwrap();
        BslAreaDraft {
            scanner_input: None,
            alignment: None,
            profile: AreaProfile {
                work_area_mm,
                galvo_size_mm: 185.0,
                swap_xy: false,
                reverse_x: false,
                reverse_y: true,
                rotation_deg: 0.0,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
                grid_file: PathBuf::from(file),
                grid_sha256: format!("{:x}", Sha256::digest(&bytes)),
                lens_map_file: None,
            },
            grid_path: path.to_string_lossy().into_owned(),
            lens_map: None,
        }
    }

    use beambench_common::laser_catalog::GalvoShapeMatch;

    fn draft(dir: &Path) -> BslSetupDraft {
        BslSetupDraft {
            pen_timing: None,
            pen_timing_files: Vec::new(),
            use_pen_timing: false,
            schema_version: SCHEMA_VERSION,
            galvo: GalvoProfileSettings {
                field_width_mm: 110.0,
                field_height_mm: 110.0,
                cover_input_bit: Some(7),
                cover_alarm_high: Some(false),
                g3_z_axis_index: Some(1),
                g3_lift_half_mm_pulses: Some(-3200),
                ..basic_galvo()
            },
            area: Some(BslAreaDrafts {
                red: Some(area_draft(dir, "one.cor", 110.0)),
                blue: Some(area_draft(dir, "two.cor", 100.0)),
            }),
            height_table: None,
            camera_calibration: None,
            provenance: vec![BslFieldProvenance {
                field: "g3_z_axis_index".to_owned(),
                file: "made-up.cfg".to_owned(),
                key: "lift.axis".to_owned(),
                units: None,
                kind: beambench_core::galvo::BslProvenanceKind::Copied,
            }],
            unresolved: vec!["sources.diode.frequency_khz_max".to_owned()],
            warnings: Vec::new(),
            findings: Vec::new(),
            shape: None,
            notices: Vec::new(),
            catalog_facts: Vec::new(),
            record_id: None,
        }
    }

    fn bsl_folders() -> Vec<String> {
        let root = crate::persist::data_dir().unwrap().join("g3");
        let mut names: Vec<String> = fs::read_dir(root)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// A made-up lens map for the table of `source`: a lattice of four points
    /// at the corners of its field.
    fn lens_map(source: &BslAreaDraft) -> LensMap {
        let half = source.profile.work_area_mm / 2.0;
        LensMap {
            format: beambench_galvo::bsl::lens_map::FORMAT.to_owned(),
            version: 1,
            grid_sha256: source.profile.grid_sha256.clone(),
            scanner: source.profile.load(Path::new("/")).unwrap().setup().scanner,
            origin_mm: -half,
            step_mm: half * 2.0,
            points_per_axis: 2,
            x: vec![1000, 60000, 1000, 60000],
            y: vec![60000, 60000, 1000, 1000],
        }
    }

    #[test]
    fn a_plugged_in_board_that_does_not_call_itself_sea_laser_is_not_a_bsl() {
        use beambench_galvo::usb_identity::{GalvoUsbBoardHint, GalvoUsbIdentity};
        let board = |vendor_id, product_id, hint, product: Option<&str>| GalvoUsbIdentity {
            vendor_id,
            product_id,
            usb_version: None,
            device_version: None,
            hint,
            manufacturer: None,
            product: product.map(str::to_owned),
            device_class: 0,
            device_subclass: 0,
            device_protocol: 0,
            interfaces: vec![],
            bus_id: "1".into(),
            port_numbers: vec![1],
            driver: None,
        };
        let bsl = board(0x04b4, 0x1004, GalvoUsbBoardHint::Bsl, Some("SEA-LASER"));
        let other = board(0x04b4, 0x1004, GalvoUsbBoardHint::Bsl, Some("OTHER-BSL"));
        let unnamed = board(0x04b4, 0x1004, GalvoUsbBoardHint::Bsl, None);
        let jcz = board(0x9588, 0x9899, GalvoUsbBoardHint::JczLmc, Some("USBLMCV4"));
        assert!(other_board_plugged_in(std::slice::from_ref(&other)));
        assert!(other_board_plugged_in(std::slice::from_ref(&unnamed)));
        assert!(other_board_plugged_in(&[jcz.clone(), other.clone()]));
        // A Gweike G3 board, no board, or a Gweike G3 beside another: nothing proves it is not a Gweike G3.
        assert!(!other_board_plugged_in(std::slice::from_ref(&bsl)));
        assert!(!other_board_plugged_in(&[]));
        assert!(!other_board_plugged_in(&[jcz]));
        assert!(!other_board_plugged_in(&[bsl, other]));
    }

    #[test]
    fn lens_maps_in_a_draft_are_saved_beside_the_tables_and_let_this_computer_run_jobs() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = draft(source.path());
        let area = draft.area.as_mut().unwrap();
        for source in [&mut area.red, &mut area.blue].into_iter().flatten() {
            source.profile.grid_file = PathBuf::from(&source.grid_path);
            source.lens_map = Some(lens_map(source));
        }
        let map = |source: &Option<BslAreaDraft>| source.as_ref().unwrap().lens_map.clone();
        let (red, blue) = (map(&area.red), map(&area.blue));

        let profile = apply_bsl_import(&ctx, draft, "With lens maps".to_owned(), false).unwrap();

        let area = PathBuf::from(profile.galvo.unwrap().g3_area_profile.unwrap());
        assert!(crate::ops::bsl_calibration::has_lens_maps(&area));
        let grids = crate::ops::bsl_calibration::read_source_grids(&area).unwrap();
        assert_eq!(grids.red.unwrap().lens_map(), red.as_ref());
        assert_eq!(grids.blue.unwrap().lens_map(), blue.as_ref());
        let folder = area.parent().unwrap();
        assert!(folder.join(RED_LENS_MAP).is_file() && folder.join(BLUE_LENS_MAP).is_file());
    }

    #[test]
    fn a_lens_map_for_another_table_is_refused_and_nothing_is_saved() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = draft(source.path());
        let red = draft.area.as_mut().unwrap().red.as_mut().unwrap();
        red.profile.grid_file = PathBuf::from(&red.grid_path);
        let mut map = lens_map(red);
        map.grid_sha256 = "0".repeat(64);
        red.lens_map = Some(map);

        let error = apply_bsl_import(&ctx, draft, "Refused".to_owned(), false).unwrap_err();

        assert!(error.to_string().contains("another grid"), "{error}");
        assert!(bsl_folders().is_empty());
        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
    }

    #[test]
    fn timing_import_is_explicit_and_does_not_replace_the_original() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let root = tempfile::tempdir().unwrap();
        let mut draft = draft(root.path());
        draft.pen_timing = Some(beambench_core::galvo::GalvoTiming {
            jump_delay_short_us: 55,
            ..Default::default()
        });
        draft.pen_timing_files = vec!["lcsparam_red.cfg".into()];
        let base = apply_bsl_import(&ctx, draft.clone(), "test".into(), false).unwrap();
        assert_ne!(base.galvo.unwrap().timing.jump_delay_short_us, 55);
        draft.use_pen_timing = true;
        let edited = apply_bsl_import(&ctx, draft.clone(), "test".into(), false).unwrap();
        assert_ne!(base.id, edited.id);
        let edited_galvo = edited.galvo.unwrap();
        assert_eq!(edited_galvo.timing.jump_delay_short_us, 55);
        let timing_prov = edited_galvo
            .g3_import
            .as_ref()
            .unwrap()
            .provenance
            .iter()
            .find(|entry| entry.field == "timing.pen_import")
            .unwrap();
        assert_eq!(timing_prov.file, "lcsparam_red.cfg");
        // A later catalog correction updates the base profile without colliding
        // with the separate timing-import variant.
        draft.use_pen_timing = false;
        draft.catalog_facts = vec!["fact-1".into()];
        let corrected = apply_bsl_import(&ctx, draft, "test".into(), false).unwrap();
        assert_eq!(corrected.id, base.id);
        assert_ne!(corrected.galvo.unwrap().timing.jump_delay_short_us, 55);
    }

    #[test]
    fn local_pointer_only_changes_framing_and_height_review_checks_monotonicity() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let root = tempfile::tempdir().unwrap();
        let profile = apply_bsl_import(&ctx, draft(root.path()), "test".into(), false).unwrap();
        let mut expected = profile.galvo.unwrap();
        expected.pointer_offset_x_mm = 0.7;
        expected.pointer_offset_y_mm = -0.2;
        for offset in [[f64::NAN, 0.], [25.1, 0.], [0., -25.1]] {
            assert!(super::super::profiles::set_bsl_pointer(&ctx, profile.id, offset).is_err());
        }
        let updated =
            super::super::profiles::set_bsl_pointer(&ctx, profile.id, [0.7, -0.2]).unwrap();
        assert_eq!(updated.galvo.unwrap(), expected);
        let table = height_table_path(profile.id).unwrap();
        fs::write(
            &table,
            "[HCALIB]\nPointCount=2\nPoint0=1,500,0\nPoint1=2,490,1",
        )
        .unwrap();
        assert_eq!(bsl_height_points(profile.id).unwrap().len(), 2);
        fs::write(
            &table,
            "[HCALIB]\nPointCount=2\nPoint0=1,500,0\nPoint1=2,500,1",
        )
        .unwrap();
        assert!(bsl_height_points(profile.id).is_err());
    }

    #[test]
    fn bsl_timing_saves_only_supported_parameters() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let root = tempfile::tempdir().unwrap();
        let profile = apply_bsl_import(&ctx, draft(root.path()), "test".into(), false).unwrap();
        let mut timing = profile.galvo.as_ref().unwrap().timing;
        timing.laser_on_delay_us = -1;
        assert!(super::super::profiles::set_bsl_timing(&ctx, profile.id, timing).is_err());
        timing.laser_on_delay_us = 71;
        let short_exceeds_long = beambench_core::galvo::GalvoTiming {
            jump_delay_short_us: 300,
            jump_delay_long_us: 200,
            ..timing
        };
        assert!(
            super::super::profiles::set_bsl_timing(&ctx, profile.id, short_exceeds_long).is_err()
        );
        let original = timing.mark_end_delay_us;
        timing.mark_end_delay_us = 99;
        let saved = super::super::profiles::set_bsl_timing(&ctx, profile.id, timing)
            .unwrap()
            .galvo
            .unwrap();
        assert_eq!(saved.timing.laser_on_delay_us, 71);
        assert_eq!(saved.timing.mark_end_delay_us, original);
        assert_eq!(saved.sources, profile.galvo.unwrap().sources);
    }

    #[test]
    fn a_draft_is_saved_as_the_active_machine_with_its_lens_files() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let draft = draft(source.path());

        let profile = apply_bsl_import(&ctx, draft.clone(), "  ".to_owned(), false).unwrap();

        assert_eq!(profile.name, DEFAULT_NAME);
        assert_eq!(profile.firmware_type, "bsl");
        // The smaller of the two source fields is the workspace.
        assert_eq!(
            (profile.bed_width_mm, profile.bed_height_mm),
            (100.0, 100.0)
        );
        let galvo = profile.galvo.clone().unwrap();
        assert_eq!(galvo.g3_lift_half_mm_pulses, Some(-3200));
        let record = galvo.g3_import.unwrap();
        assert_eq!(record.schema_version, SCHEMA_VERSION);
        assert_eq!(record.provenance, draft.provenance);
        assert_eq!(record.unresolved, draft.unresolved);

        let area = PathBuf::from(galvo.g3_area_profile.unwrap());
        assert_eq!(area, bsl_dir(profile.id).unwrap().join(AREA_FILE));
        let grids = crate::ops::bsl_calibration::read_source_grids(&area).unwrap();
        assert_eq!(grids.red.unwrap().work_area_mm(), 110.0);
        assert_eq!(grids.blue.unwrap().work_area_mm(), 100.0);
        assert_eq!(bsl_folders(), vec![profile.id.to_string()]);

        let settings = ctx.settings.lock().unwrap();
        assert_eq!(settings.active_profile_id, Some(profile.id));
        assert_eq!(settings.machine_profiles, vec![profile.clone()]);
        drop(settings);
        let saved = crate::persist::load_settings_with_notices().0;
        assert_eq!(saved.active_profile_id, Some(profile.id));
        assert_eq!(saved.machine_profiles, vec![profile]);
    }

    /// A made-up height table file and the draft entry for it.
    fn height_table(dir: &Path) -> BslHeightTableDraft {
        let path = dir.join("made-up-heights.cfg");
        let text = "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0\n";
        fs::write(&path, text).unwrap();
        BslHeightTableDraft {
            path: path.to_string_lossy().into_owned(),
            sha256: format!("{:x}", Sha256::digest(text.as_bytes())),
        }
    }

    #[test]
    fn a_height_table_in_a_draft_is_saved_with_the_profile() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = draft(source.path());
        let table = height_table(source.path());
        draft.height_table = Some(table.clone());

        let profile = apply_bsl_import(&ctx, draft, "With heights".to_owned(), false).unwrap();

        let saved = fs::read(height_table_path(profile.id).unwrap()).unwrap();
        assert_eq!(saved, fs::read(&table.path).unwrap());
    }

    #[test]
    fn a_height_table_that_changed_after_the_review_saves_nothing() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = draft(source.path());
        let table = height_table(source.path());
        fs::write(&table.path, "[HCALIB]\nPointCount=0\n").unwrap();
        draft.height_table = Some(table);

        let error = apply_bsl_import(&ctx, draft, "Changed".to_owned(), false).unwrap_err();

        assert!(
            error.to_string().contains("height table changed"),
            "{error}"
        );
        assert!(bsl_folders().is_empty());
        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
    }

    /// A made-up camera calibration file and the draft entry for it.
    fn camera_calibration(dir: &Path) -> BslCameraCalibrationDraft {
        let path = dir.join("made-up-camera.calib");
        let bytes = crate::ops::camera::bsl_lens::made_up_calibration(true);
        fs::write(&path, &bytes).unwrap();
        BslCameraCalibrationDraft {
            path: path.to_string_lossy().into_owned(),
            sha256: format!("{:x}", Sha256::digest(&bytes)),
        }
    }

    #[test]
    fn a_camera_calibration_in_a_draft_is_saved_with_the_profile() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = draft(source.path());
        let calibration = camera_calibration(source.path());
        draft.camera_calibration = Some(calibration.clone());

        let profile = apply_bsl_import(&ctx, draft, "With camera".to_owned(), false).unwrap();

        let saved = fs::read(camera_calibration_path(profile.id).unwrap()).unwrap();
        assert_eq!(saved, fs::read(&calibration.path).unwrap());
    }

    #[test]
    fn a_camera_calibration_that_changed_after_the_review_saves_nothing() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = draft(source.path());
        let calibration = camera_calibration(source.path());
        fs::write(&calibration.path, b"{}").unwrap();
        draft.camera_calibration = Some(calibration);

        let error = apply_bsl_import(&ctx, draft, "Changed".to_owned(), false).unwrap_err();

        assert!(
            error.to_string().contains("camera calibration changed"),
            "{error}"
        );
        assert!(bsl_folders().is_empty());
        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
    }

    #[test]
    fn the_camera_calibration_is_taken_only_when_exactly_one_says_where_the_camera_is() {
        let data = tempfile::tempdir().unwrap();
        assert!(camera_calibration_in(data.path()).is_none());
        let folder = |name: &str| {
            let dir = data.path().join(CAMERA_FOLDERS).join(name);
            fs::create_dir_all(&dir).unwrap();
            dir.join(CAMERA_CALIBRATION_FILE)
        };
        let made_up = crate::ops::camera::bsl_lens::made_up_calibration;
        // A calibration of the lens alone cannot place the picture.
        fs::write(folder("one"), made_up(false)).unwrap();
        assert!(camera_calibration_in(data.path()).is_none());
        fs::write(folder("one"), made_up(true)).unwrap();
        let (name, found) = camera_calibration_in(data.path()).unwrap();
        assert_eq!(name, "one");
        assert_eq!(found.sha256, format!("{:x}", Sha256::digest(made_up(true))));
        // With two cameras there is no telling which one is selected.
        fs::write(folder("two"), made_up(true)).unwrap();
        assert!(camera_calibration_in(data.path()).is_none());
    }

    #[test]
    fn an_older_profile_takes_the_camera_calibration_of_its_own_machine_only() {
        let data = tempfile::tempdir().unwrap();
        let camera = data.path().join(CAMERA_FOLDERS).join("one");
        fs::create_dir_all(&camera).unwrap();
        let made_up = crate::ops::camera::bsl_lens::made_up_calibration(true);
        fs::write(camera.join(CAMERA_CALIBRATION_FILE), &made_up).unwrap();
        fs::write(camera.join(HEIGHT_TABLE_FILE), "made-up table").unwrap();
        let saved = data.path().join("saved.cfg");

        // A profile added with standard values has no height table.
        assert_eq!(calibration_of_the_same_machine(data.path(), &saved), None);
        // Another machine's table differs.
        fs::write(&saved, "another made-up table").unwrap();
        assert_eq!(calibration_of_the_same_machine(data.path(), &saved), None);
        fs::write(&saved, "made-up table").unwrap();
        assert_eq!(
            calibration_of_the_same_machine(data.path(), &saved),
            Some(made_up)
        );
    }

    #[test]
    fn a_table_that_changed_after_the_review_saves_nothing() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let draft = draft(source.path());
        fs::write(source.path().join("two.cor"), grid(185.0, 171.0)).unwrap();

        let error =
            apply_bsl_import(&ctx, draft.clone(), "Galvo laser".to_owned(), false).unwrap_err();

        assert!(error.to_string().contains("changed since it was read"));
        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
        assert!(bsl_folders().is_empty());

        // A table that is gone is the same refusal.
        fs::remove_file(source.path().join("one.cor")).unwrap();
        assert!(apply_bsl_import(&ctx, draft, "Galvo laser".to_owned(), false).is_err());
        assert!(bsl_folders().is_empty());
    }

    /// A made-up laser with a fiber source only: no diode, nothing to switch
    /// and no door input.
    fn one_source_draft(dir: &Path) -> BslSetupDraft {
        let mut draft = draft(dir);
        draft.galvo.sources.truncate(1);
        draft.galvo.cover_input_bit = None;
        draft.galvo.cover_alarm_high = None;
        draft.galvo.cover_check_disabled = true;
        draft.unresolved.clear();
        let area = draft.area.as_mut().unwrap();
        area.blue = None;
        let red = area.red.as_mut().unwrap();
        red.profile.grid_file = PathBuf::from(&red.grid_path);
        red.lens_map = Some(lens_map(red));
        draft
    }

    #[test]
    fn a_laser_with_two_sources_but_no_door_input_or_switch_is_another_laser() {
        // Every Gweike G3 has a door input and a switch between its two sources.
        for (door, switch) in [(false, true), (true, false)] {
            let _guard = PersistTestGuard::new();
            let source = tempfile::tempdir().unwrap();
            let ctx = ServiceContext::with_settings(AppSettings::default());
            let mut draft = draft(source.path());
            if !door {
                draft.galvo.cover_input_bit = None;
                draft.galvo.cover_alarm_high = None;
                draft.galvo.cover_check_disabled = true;
            }
            if !switch {
                draft.galvo.g3_source_selector = None;
            }

            let profile = apply_bsl_import(&ctx, draft, "Two sources".to_owned(), false).unwrap();

            assert!(profile.galvo.unwrap().other_bsl_machine);
        }
    }

    #[test]
    fn a_laser_with_an_unknown_laser_type_is_another_laser() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = draft(source.path());
        // Two sources, a door input and a switch: only the type says it.
        draft.galvo.g3_source_selector = Some(beambench_core::galvo::BslSourceSelector {
            output_bit: 4,
            active_high: false,
        });
        draft.galvo.sources[1].g3_laser_mode = Some(0);
        let fiber = &mut draft.galvo.sources[0];
        fiber.g3_laser_mode = Some(5);
        fiber.g3_mo_timing = None;
        fiber.pulse_widths_ns.clear();

        let profile = apply_bsl_import(&ctx, draft, "Fiber".to_owned(), false).unwrap();

        assert!(profile.galvo.unwrap().other_bsl_machine);
    }

    #[test]
    fn a_uv_or_co2_laser_in_use_is_saved_with_the_source_it_has() {
        const SAVED: [f64; 11] = [5., 8., 12., 16., 20., 24., 28., 32., 36., 40., 44.];
        for (preset, kind, id, curve) in [
            ("sculpfun_v5", GalvoSourceKind::Uv, "uv", None),
            ("sculpfun_v5_70mm", GalvoSourceKind::Uv, "uv", None),
            ("commarker_cox", GalvoSourceKind::Co2, "co2", Some(SAVED)),
        ] {
            let _guard = PersistTestGuard::new();
            let source = tempfile::tempdir().unwrap();
            let in_use = super::super::profiles::profile_from_preset_for_test(preset);
            let expected = in_use.galvo.as_ref().unwrap().sources[0].clone();
            let ctx = ServiceContext::with_settings(AppSettings {
                active_profile_id: Some(in_use.id),
                machine_profiles: vec![in_use],
                ..Default::default()
            });
            // Its settings call the source a fiber.
            let mut saved = one_source_draft(source.path());
            saved.galvo.sources[0].pwm_duty_map_percent = curve;
            saved.unresolved = vec!["sources.fiber.pulse_widths_ns (hardware range)".into()];

            let read = record_read_with(&ctx, Ok(saved), None, &[]).unwrap();
            assert_eq!(read.galvo.sources[0].kind, kind);
            assert!(read.notices.is_empty() && read.unresolved.is_empty());

            let profile = apply_bsl_import(&ctx, read, "Mine".to_owned(), true).unwrap();
            assert!(crate::bsl_runtime::marking_profile_supported(&profile));
            let galvo = profile.galvo.as_ref().unwrap();
            assert!(galvo.other_bsl_machine && !galvo.uses_standard_bsl_values());
            let saved = &galvo.sources[0];
            assert_eq!((saved.id.as_str(), saved.g3_laser_mode), (id, Some(0)));
            assert_eq!(
                saved.pwm_duty_map_percent,
                curve.or(expected.pwm_duty_map_percent)
            );
            assert_eq!(saved.frequency_khz_max, expected.frequency_khz_max);
            // A job finds the lens settings by the kind of its source.
            let area = galvo.g3_area_profile.as_deref().unwrap();
            let grids = crate::ops::bsl_calibration::read_source_grids(Path::new(area)).unwrap();
            assert!(grids.of_kind(kind).unwrap().lens_map().is_some());
        }
    }

    #[test]
    fn a_fiber_laser_in_use_leaves_the_source_as_it_was_read() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let in_use = super::super::profiles::profile_from_preset_for_test("gweike_g2_pro");
        let ctx = ServiceContext::with_settings(AppSettings {
            active_profile_id: Some(in_use.id),
            machine_profiles: vec![in_use],
            ..Default::default()
        });
        let saved = one_source_draft(source.path());
        let before = saved.galvo.sources.clone();
        let read = record_read_with(&ctx, Ok(saved), None, &[]).unwrap();
        assert_eq!(read.galvo.sources, before);
    }

    #[test]
    fn a_laser_with_one_source_is_saved_with_its_one_set_of_lens_files() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let draft = one_source_draft(source.path());

        // The owner did not say it is another laser. One source says so.
        let profile = apply_bsl_import(&ctx, draft, "Fiber only".to_owned(), false).unwrap();

        assert_eq!(
            (profile.bed_width_mm, profile.bed_height_mm),
            (110.0, 110.0)
        );
        let galvo = profile.galvo.unwrap();
        assert!(galvo.other_bsl_machine);
        assert!(galvo.cover_check_disabled);
        assert_eq!(galvo.sources.len(), 1);
        assert_eq!(galvo.g3_source_selector, None);
        let area = PathBuf::from(galvo.g3_area_profile.unwrap());
        let folder = area.parent().unwrap();
        assert!(folder.join(RED_GRID).is_file() && folder.join(RED_LENS_MAP).is_file());
        assert!(!folder.join(BLUE_GRID).exists() && !folder.join(BLUE_LENS_MAP).exists());
        // One lens map is all this laser's jobs need.
        assert!(crate::ops::bsl_calibration::has_lens_maps(&area));
        let grids = crate::ops::bsl_calibration::read_source_grids(&area).unwrap();
        assert!(grids.blue.is_none());
        assert_eq!(grids.red.unwrap().work_area_mm(), 110.0);
    }

    /// A reader that gives one made-up answer.
    struct Answers(ServiceResult<BslSetupDraft>);

    impl BslFactorySource for Answers {
        fn discover(&self) -> ServiceResult<Vec<BslParameterRoot>> {
            Ok(Vec::new())
        }
        fn inspect(&self, _selection: &BslSetupSelection) -> ServiceResult<BslSetupDraft> {
            self.0.clone()
        }
    }

    pub(in crate::ops::bsl_setup) fn setup_notes(
        ctx: &ServiceContext,
    ) -> Vec<(String, serde_json::Value)> {
        ctx.frame_diagnostics
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.target == SETUP_LOG)
            .map(|entry| {
                (
                    entry.level.clone(),
                    serde_json::from_str(&entry.message).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn what_setup_found_is_kept_for_a_bug_report_whether_or_not_it_could_be_read() {
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let selection = BslSetupSelection {
            parameter_root: "/made-up".to_owned(),
        };
        let found = vec!["lcsparam.cfg: 1 source record(s), laser type 1".to_owned()];

        // A folder that could not be read: the owner sees the message alone.
        let failed = Answers(Err(ServiceError::invalid_input(findings::attach(
            "Reading the saved galvo setup: Unsupported laser mode 1.",
            &findings::Notes {
                findings: found.clone(),
                shape: None,
            },
        ))));
        let error = inspect_with(&ctx, Some(&failed), &selection).unwrap_err();
        assert_eq!(
            error.message,
            "Reading the saved galvo setup: Unsupported laser mode 1."
        );

        // A folder that was read: the notes come with the draft.
        let mut read = one_source_draft(source.path());
        read.findings.clone_from(&found);
        let draft = inspect_with(&ctx, Some(&Answers(Ok(read))), &selection).unwrap();
        assert!(draft.findings.starts_with(&found));

        let notes = setup_notes(&ctx);
        let [(failed_level, failed), (read_level, read)] = notes.as_slice() else {
            panic!("expected two notes: {notes:?}");
        };
        assert_eq!(
            (failed_level.as_str(), read_level.as_str()),
            ("WARN", "INFO")
        );
        assert_eq!(failed["stage"], "failed");
        assert_eq!(failed["context"]["found"][0], found[0]);
        assert_eq!(
            failed["context"]["error"],
            "Reading the saved galvo setup: Unsupported laser mode 1."
        );
        assert_eq!(read["stage"], "read");
        assert_eq!(read["context"]["found"][0], found[0]);
        assert_eq!(read["context"]["sources"], json!(["fiber"]));
        assert_eq!(read["context"]["source_switch"], false);
        assert_eq!(read["context"]["door_input"], false);
        assert_eq!(read["context"]["lens_maps"], true);
    }

    #[test]
    fn a_draft_whose_lens_settings_name_no_source_is_refused() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = one_source_draft(source.path());
        draft.area.as_mut().unwrap().red = None;

        let error = apply_bsl_import(&ctx, draft, "Nothing".to_owned(), true).unwrap_err();

        assert!(error.message.contains("name no source"), "{error}");
        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
        assert!(bsl_folders().is_empty());
    }

    #[test]
    fn a_table_that_does_not_cover_its_field_saves_nothing() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = draft(source.path());
        let red = draft.area.as_mut().unwrap().red.as_mut().unwrap();
        red.profile.work_area_mm = 175.0;

        assert!(apply_bsl_import(&ctx, draft, "Galvo laser".to_owned(), false).is_err());
        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
        assert!(bsl_folders().is_empty());
    }

    #[test]
    fn unusable_values_and_unknown_versions_are_refused() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let good = draft(source.path());

        let mut lift_axis = good.clone();
        lift_axis.galvo.g3_z_axis_index = Some(2);
        let mut door = good.clone();
        door.galvo.cover_input_bit = Some(32);
        let mut field = good.clone();
        field.galvo.field_width_mm = 0.0;
        let mut version = good;
        version.schema_version = 2;
        for bad in [lift_axis, door, field, version] {
            assert!(apply_bsl_import(&ctx, bad, "Galvo laser".to_owned(), false).is_err());
        }
        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
        assert!(bsl_folders().is_empty());
    }

    #[test]
    fn updating_factory_wiring_preserves_the_pedal_and_explicit_completion_choices() {
        use beambench_core::galvo::GalvoIoConfig;
        let pedal = GalvoIoConfig {
            start_input_bit: Some(6),
            ..Default::default()
        };
        let factory = GalvoIoConfig::mecpow_x1();
        // A manually wired output can have the same duration as the preset.
        assert_eq!(corrected_io(factory, Default::default(), false), factory);
        let updated = corrected_io(pedal, factory, false);
        assert_eq!(updated.start_input_bit, Some(6));
        assert_eq!(updated.done_output_bit, Some(0));
        assert_eq!(updated.done_pulse_ms, 50);
        assert_eq!(corrected_io(updated, Default::default(), true), pedal);
        assert_eq!(corrected_io(pedal, factory, true), pedal);
        let custom = GalvoIoConfig {
            done_output_bit: Some(3),
            ..pedal
        };
        assert_eq!(corrected_io(custom, factory, false), custom);
    }

    #[test]
    fn a_taken_name_gets_a_number_and_no_profile_is_replaced() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());

        let first = add_basic_bsl(&ctx, DEFAULT_NAME.to_owned(), false).unwrap();
        let second = add_basic_bsl(&ctx, DEFAULT_NAME.to_owned(), false).unwrap();
        let third = add_basic_bsl(&ctx, DEFAULT_NAME.to_owned(), false).unwrap();

        assert_eq!(first.name, "Gweike G3");
        assert_eq!(second.name, "Gweike G3 2");
        assert_eq!(third.name, "Gweike G3 3");
        let settings = ctx.settings.lock().unwrap();
        assert_eq!(settings.machine_profiles.len(), 3);
        assert_eq!(settings.active_profile_id, Some(third.id));
    }

    #[test]
    fn a_basic_bsl_has_two_sources_and_none_of_the_machines_own_values() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());

        let profile = add_basic_bsl(&ctx, "Bench".to_owned(), false).unwrap();

        assert_eq!(profile.firmware_type, "bsl");
        assert_eq!(
            (profile.bed_width_mm, profile.bed_height_mm),
            (110.0, 110.0)
        );
        let galvo = profile.galvo.unwrap();
        let ids: Vec<&str> = galvo.sources.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["fiber", "diode"]);
        assert_eq!(galvo.g3_area_profile, None);
        assert_eq!(galvo.g3_import, None);
        assert_eq!(galvo.g3_z_axis_index, None);
        assert_eq!(galvo.cover_input_bit, None);
        assert!(!galvo.other_bsl_machine);
        assert!(bsl_folders().is_empty());
    }

    #[test]
    fn another_laser_with_the_same_board_is_saved_as_one() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());

        let profile = add_basic_bsl(&ctx, "Made-up laser".to_owned(), true).unwrap();

        assert_eq!(profile.firmware_type, "bsl");
        assert!(profile.galvo.as_ref().unwrap().other_bsl_machine);
        // A galvo laser keeps a profile with no such entry, as saved before this choice existed.
        let saved = serde_json::to_value(profile.galvo.unwrap()).unwrap();
        assert_eq!(saved["other_bsl_machine"], true);
        let bsl = add_basic_bsl(&ctx, "Galvo laser".to_owned(), false).unwrap();
        let saved = serde_json::to_value(bsl.galvo.unwrap()).unwrap();
        assert!(saved.get("other_bsl_machine").is_none());
    }

    #[test]
    fn a_new_bsl_runs_at_the_speeds_its_galvo_is_rated_for() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());

        let profile = add_basic_bsl(&ctx, "Galvo laser".to_owned(), false).unwrap();

        // 15000 mm/s, the Gweike G3 Ultra's rated top speed.
        assert_eq!(profile.max_speed_mm_min, 900_000.0);
    }

    #[test]
    fn deleting_a_profile_removes_only_its_own_lens_files() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let kept = apply_bsl_import(&ctx, draft(source.path()), "Kept".to_owned(), false).unwrap();
        let removed =
            apply_bsl_import(&ctx, draft(source.path()), "Removed".to_owned(), false).unwrap();
        assert_eq!(bsl_folders().len(), 2);

        crate::ops::profiles::delete_profile(&ctx, removed.id).unwrap();

        assert_eq!(bsl_folders(), vec![kept.id.to_string()]);
    }

    #[test]
    fn the_fixture_reader_resolves_table_paths_beside_the_draft() {
        let folder = tempfile::tempdir().unwrap();
        let mut made_up = draft(folder.path());
        let area = made_up.area.as_mut().unwrap();
        area.red.as_mut().unwrap().grid_path = "one.cor".to_owned();
        area.blue.as_mut().unwrap().grid_path = "two.cor".to_owned();
        let path = folder.path().join("draft.json");
        fs::write(&path, serde_json::to_string(&made_up).unwrap()).unwrap();
        let reader = FixtureSource { path };

        let roots = reader.discover().unwrap();
        assert_eq!(roots[0].sources, ["fiber", "diode"]);
        let read = reader
            .inspect(&BslSetupSelection {
                parameter_root: roots[0].dir.clone(),
            })
            .unwrap();

        assert_eq!(read, draft(folder.path()));
        check_draft(&read).unwrap();
    }

    fn acmer_shape() -> beambench_common::onboarding::BslSetupShape {
        beambench_common::onboarding::BslSetupShape {
            board_name: None,
            files: vec![beambench_common::onboarding::BslShapeFile {
                name: "lcsparam.cfg".into(),
                laser_type: Some(3),
                groups: vec!["mopaPar".into()],
                serializer_info: None,
            }],
        }
    }

    /// A two-source draft as setup reads it: a MOPA fiber (type 3) and a PWM
    /// diode (type 0), each with its settings file and a lens map.
    fn typed_draft(dir: &Path) -> BslSetupDraft {
        use beambench_common::onboarding::BslShapeFile;
        let mut draft = draft(dir);
        draft.galvo.sources[0].g3_laser_mode = Some(3);
        draft.galvo.sources[1].g3_laser_mode = Some(0);
        draft.unresolved = vec![
            "sources.diode.frequency_khz_min".to_owned(),
            "sources.diode.frequency_khz_max".to_owned(),
        ];
        let file = |name: &str, laser_type, groups: &[&str]| BslShapeFile {
            name: name.to_owned(),
            laser_type: Some(laser_type),
            groups: groups.iter().map(|g| (*g).to_owned()).collect(),
            serializer_info: Some("22.0".to_owned()),
        };
        draft.shape = Some(BslSetupShape {
            board_name: None,
            files: vec![
                file("lcsparam.cfg", 0, &["co2Par", "mopaPar"]),
                file("lcsparam_red.cfg", 3, &["co2Par", "mopaPar"]),
            ],
        });
        let area = draft.area.as_mut().unwrap();
        for source in [&mut area.red, &mut area.blue].into_iter().flatten() {
            source.profile.grid_file = PathBuf::from(&source.grid_path);
            source.lens_map = Some(lens_map(source));
        }
        draft
    }

    fn fact(laser_type: u32, effect: GalvoFactEffect) -> GalvoFact {
        GalvoFact {
            id: "made-up".to_owned(),
            matches: GalvoShapeMatch {
                laser_type,
                groups_include: vec!["mopaPar".to_owned()],
                serializer_info: None,
            },
            effect,
        }
    }

    #[test]
    fn saving_setup_marks_the_facts_it_read_with_as_seen() {
        use crate::ops::onboarding_progress::news_from;
        use beambench_common::laser_catalog::LaserCatalog;
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let range = fact(
            3,
            GalvoFactEffect::FrequencyRange {
                min_khz: 20.0,
                max_khz: 80.0,
            },
        );
        let read = record_read_with(
            &ctx,
            Ok(typed_draft(source.path())),
            None,
            std::slice::from_ref(&range),
        )
        .unwrap();
        assert_eq!(read.catalog_facts, ["made-up"]);
        let serial = crate::ops::laser_catalog::current_catalog().serial;
        let with_facts = |serial, facts: Vec<GalvoFact>| LaserCatalog {
            serial,
            galvo_facts: facts,
            ..crate::ops::laser_catalog::current_catalog()
        };
        let app = beambench_buildinfo::APP_VERSION;
        let lasers = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(
            news_from(&lasers, &with_facts(serial, vec![range.clone()]), app).len(),
            1
        );

        apply_bsl_import(&ctx, read, "My galvo".to_owned(), true).unwrap();

        let lasers = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers[0].galvo_facts_seen, ["made-up"]);
        // Saving setup is not Later: other news for this laser still shows.
        assert_eq!(lasers[0].dismissed_notice_version, None);
        // A later catalog with the same fact has nothing new for this laser.
        let later = with_facts(serial + 1, vec![range.clone()]);
        assert!(
            news_from(&lasers, &later, app)
                .iter()
                .all(|news| news.galvo_facts.is_empty()),
            "{:?}",
            news_from(&lasers, &later, app)
        );
        // A fact it has not run setup with is news.
        let newer = GalvoFact {
            id: "newer".into(),
            ..range.clone()
        };
        let news = news_from(&lasers, &with_facts(serial + 2, vec![range, newer]), app);
        assert_eq!(news[0].galvo_facts, ["newer"]);
    }

    #[test]
    fn a_refuse_fact_saves_the_laser_without_jobs() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut draft = typed_draft(source.path());
        let note = std::collections::BTreeMap::from([(
            "en".to_owned(),
            "this laser marks at the wrong power.".to_owned(),
        )]);
        let refuse = fact(3, GalvoFactEffect::Refuse { note: note.clone() });
        let first = apply_bsl_import(&ctx, draft.clone(), "My laser".into(), true).unwrap();
        let count = ctx.settings.lock().unwrap().machine_profiles.len();
        let dir = bsl_dir(first.id).unwrap();
        let stale = dir.with_extension("previous");
        fs::create_dir(&stale).unwrap();
        fs::write(stale.join("old"), "old").unwrap();
        for name in [HEIGHT_TABLE, CAMERA_CALIBRATION] {
            fs::write(dir.join(name), "saved calibration").unwrap();
        }
        {
            let mut settings = ctx.settings.lock().unwrap();
            let old = settings
                .machine_profiles
                .iter_mut()
                .find(|p| p.id == first.id)
                .unwrap()
                .galvo
                .as_mut()
                .unwrap();
            old.pointer_offset_x_mm = 1.2;
            old.pointer_offset_y_mm = 3.4;
            old.timing.jump_delay_short_us = 432;
            old.mirror_distance_mm = Some(255.0);
            old.cover_check_disabled = true;
        }

        let applied = apply_galvo_facts(&mut draft, &[refuse]);

        assert_eq!(applied, ["catalog fact made-up applied"]);
        let area = draft.area.as_ref().unwrap();
        assert!(area.red.as_ref().unwrap().lens_map.is_none());
        assert!(area.blue.as_ref().unwrap().lens_map.is_none());
        assert_eq!(draft.notices, [BslSetupNotice::CatalogRefused { note }]);
        let updated = apply_bsl_import(&ctx, draft, "Refused".to_owned(), true).unwrap();
        assert_eq!(updated.id, first.id);
        assert_eq!(updated.name, first.name);
        let galvo = updated.galvo.unwrap();
        assert_eq!(galvo.pointer_offset_x_mm, 1.2);
        assert_eq!(galvo.pointer_offset_y_mm, 3.4);
        assert_eq!(galvo.timing.jump_delay_short_us, 432);
        assert_eq!(galvo.mirror_distance_mm, Some(255.0));
        assert!(galvo.cover_check_disabled);
        for name in [HEIGHT_TABLE, CAMERA_CALIBRATION] {
            assert_eq!(
                fs::read_to_string(dir.join(name)).unwrap(),
                "saved calibration"
            );
        }
        assert!(stale.join("old").exists());
        assert_eq!(ctx.settings.lock().unwrap().machine_profiles.len(), count);
        assert!(!bsl_dir(first.id).unwrap().join(BLUE_LENS_MAP).exists());
    }

    #[test]
    fn a_frequency_fact_fills_the_range() {
        let source = tempfile::tempdir().unwrap();
        let mut draft = typed_draft(source.path());
        let range = fact(
            0,
            GalvoFactEffect::FrequencyRange {
                min_khz: 40.0,
                max_khz: 120.0,
            },
        );

        let applied = apply_galvo_facts(&mut draft, &[range]);

        assert_eq!(applied, ["catalog fact made-up applied"]);
        let diode = &draft.galvo.sources[1];
        assert_eq!(
            (diode.frequency_khz_min, diode.frequency_khz_max),
            (40.0, 120.0)
        );
        assert!((40.0..=120.0).contains(&diode.default_frequency_khz));
        assert!(draft.unresolved.is_empty(), "{:?}", draft.unresolved);
        let fiber = &draft.galvo.sources[0];
        assert_eq!(
            fiber.frequency_khz_min,
            GalvoSource::default().frequency_khz_min
        );
        assert!(draft.notices.is_empty());
    }

    #[test]
    fn a_fact_for_another_laser_type_changes_nothing() {
        let source = tempfile::tempdir().unwrap();
        let mut draft = typed_draft(source.path());
        let before = draft.clone();
        let refuse = fact(
            5,
            GalvoFactEffect::Refuse {
                note: [("en".to_owned(), "no".to_owned())].into(),
            },
        );
        assert!(apply_galvo_facts(&mut draft, &[refuse]).is_empty());
        assert_eq!(draft, before);
    }

    #[test]
    fn a_fact_needs_every_listed_group() {
        let source = tempfile::tempdir().unwrap();
        let mut draft = typed_draft(source.path());
        let before = draft.clone();
        let mut refuse = fact(
            3,
            GalvoFactEffect::Refuse {
                note: [("en".to_owned(), "no".to_owned())].into(),
            },
        );
        refuse
            .matches
            .groups_include
            .push("laserExtPara".to_owned());
        assert!(apply_galvo_facts(&mut draft, &[refuse]).is_empty());
        assert_eq!(draft, before);
    }

    #[test]
    fn a_fact_for_another_software_version_changes_nothing() {
        let source = tempfile::tempdir().unwrap();
        let mut draft = typed_draft(source.path());
        let before = draft.clone();
        let mut refuse = fact(
            3,
            GalvoFactEffect::Refuse {
                note: [("en".to_owned(), "no".to_owned())].into(),
            },
        );
        refuse.matches.serializer_info = Some("23.1".to_owned());
        assert!(apply_galvo_facts(&mut draft, &[refuse.clone()]).is_empty());
        assert_eq!(draft, before);
        // The same version matches.
        refuse.matches.serializer_info = Some("22.0".to_owned());
        assert_eq!(apply_galvo_facts(&mut draft, &[refuse]).len(), 1);
    }

    fn read_with_curves(fiber: Option<[f64; 11]>, diode: Option<[f64; 11]>) -> BslSetupDraft {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut read = draft(source.path());
        read.galvo.sources[0].fiber_power_map_percent = fiber;
        read.galvo.sources[1].pwm_duty_map_percent = diode;
        record_read_with(&ctx, Ok(read), None, &[]).unwrap()
    }

    const PLAIN: [f64; 11] = [0., 10., 20., 30., 40., 50., 60., 70., 80., 90., 100.];
    const BENT: [f64; 11] = [0., 5., 12., 20., 30., 41., 53., 66., 79., 90., 100.];

    #[test]
    fn the_verified_half_slope_curve_is_accepted_only_for_mopa() {
        let mut galvo = basic_galvo();
        let fiber = &mut galvo.sources[0];
        fiber.g3_laser_mode = Some(3);
        fiber.fiber_power_map_percent =
            Some([10., 15., 20., 30., 40., 50., 60., 70., 80., 90., 100.]);
        assert!(power_curve_notices(&galvo).is_empty());

        galvo.sources[0].g3_laser_mode = Some(5);
        assert_eq!(
            power_curve_notices(&galvo),
            [BslSetupNotice::PowerCurveNotPlain {
                source: "Fiber".to_owned()
            }]
        );
    }

    #[test]
    fn a_fiber_curve_that_is_not_plain_is_noted_at_setup() {
        let read = read_with_curves(Some(BENT), Some(PLAIN));
        assert_eq!(
            read.notices,
            [BslSetupNotice::PowerCurveNotPlain {
                source: "Fiber".to_owned()
            }]
        );
        let read = read_with_curves(None, Some(PLAIN));
        assert_eq!(
            read.notices,
            [BslSetupNotice::PowerCurveMissing {
                source: "Fiber".to_owned()
            }]
        );
    }

    #[test]
    fn a_diode_curve_is_never_noted() {
        assert!(read_with_curves(Some(PLAIN), Some(BENT)).notices.is_empty());
        assert!(read_with_curves(Some(PLAIN), None).notices.is_empty());
    }

    #[test]
    fn a_plain_curve_gives_no_notice() {
        let read = read_with_curves(Some(PLAIN), Some(PLAIN));
        assert!(read.notices.is_empty());
        // The notices travel with the draft to the setup screen.
        let sent = serde_json::to_value(read_with_curves(Some(BENT), None)).unwrap();
        assert_eq!(
            sent["notices"],
            json!([{ "kind": "power_curve_not_plain", "source": "Fiber" }])
        );
    }

    #[test]
    fn saving_setup_names_the_remembered_laser() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut read = draft(source.path());
        read.shape = Some(acmer_shape());
        let read = record_read_with(&ctx, Ok(read), Some("ACMER".into()), &[]).unwrap();
        assert_eq!(
            read.shape.as_ref().unwrap().board_name.as_deref(),
            Some("ACMER")
        );
        let remembered = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(remembered.len(), 1);
        assert_eq!(remembered[0].brand_and_model, "");

        let profile = apply_bsl_import(&ctx, read, "My ACMER".to_owned(), true).unwrap();

        let remembered = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(remembered.len(), 1);
        assert_eq!(remembered[0].brand_and_model, profile.name);
        assert_eq!(profile.name, "My ACMER");
    }

    #[test]
    fn a_failed_read_still_carries_its_shape() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let notes = findings::Notes {
            findings: vec!["lcsparam.cfg: laser type 5".into()],
            shape: Some(acmer_shape()),
        };
        let sent = findings::attach("Unsupported laser mode 5.", &notes);
        assert_eq!(
            findings::detach(&sent),
            ("Unsupported laser mode 5.".to_owned(), notes.clone())
        );

        let error = record_read_with(
            &ctx,
            Err(ServiceError::invalid_input(sent)),
            Some("ACMER".into()),
            &[],
        )
        .unwrap_err();

        assert_eq!(error.message, "Unsupported laser mode 5.");
        let remembered = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(remembered.len(), 1);
        let mut shape = acmer_shape();
        shape.board_name = Some("ACMER".into());
        assert_eq!(remembered[0].galvo_shape, Some(shape.clone()));
        assert_eq!(
            remembered[0].fingerprint.reply_signature,
            Some(shape.signature())
        );
    }

    #[test]
    fn clearing_the_wizard_session_keeps_the_last_galvo_setup() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut read = draft(source.path());
        read.shape = Some(acmer_shape());
        read.findings = vec!["lcsparam.cfg: laser type 3".into()];
        let read = record_read_with(&ctx, Ok(read), Some("ACMER".into()), &[]).unwrap();
        assert_eq!(read.findings[0], "board name: ACMER");

        crate::ops::onboarding::clear_onboarding_session(&ctx);

        let record = ctx.last_galvo_setup.lock().unwrap().clone().unwrap();
        assert_eq!(record.outcome, "read");
        assert_eq!(record.findings, read.findings);
        assert_eq!(record.shape, read.shape);
        let fingerprint = record.fingerprint.unwrap();
        assert_eq!(fingerprint.key, "usb:04b4:1004");
        assert_eq!(
            fingerprint.reply_signature,
            Some(read.shape.unwrap().signature())
        );

        // A failed read replaces it, with what went wrong.
        let notes = findings::Notes {
            findings: vec!["lcsparam.cfg: laser type 5".into()],
            shape: None,
        };
        record_read_with(
            &ctx,
            Err(ServiceError::invalid_input(findings::attach(
                "Unsupported laser mode 5.",
                &notes,
            ))),
            None,
            &[],
        )
        .unwrap_err();
        let record = ctx.last_galvo_setup.lock().unwrap().clone().unwrap();
        assert_eq!(record.outcome, "failed: Unsupported laser mode 5.");
        assert_eq!(record.findings, notes.findings);
        assert_eq!(record.fingerprint, None);
    }

    #[test]
    fn a_basic_galvo_laser_names_the_remembered_laser() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let notes = findings::Notes {
            findings: Vec::new(),
            shape: Some(acmer_shape()),
        };
        record_read_with(
            &ctx,
            Err(ServiceError::invalid_input(findings::attach(
                "Unsupported laser mode 5.",
                &notes,
            ))),
            Some("ACMER".into()),
            &[],
        )
        .unwrap_err();

        let profile = add_basic_bsl(&ctx, "My ACMER".into(), true).unwrap();

        let remembered = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(remembered.len(), 1);
        assert_eq!(remembered[0].brand_and_model, profile.name);
    }

    #[test]
    fn saving_a_second_laser_with_identical_signature_keeps_first_lasers_name_and_report_id() {
        let _guard = PersistTestGuard::new();
        let source = tempfile::tempdir().unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let shape = acmer_shape();

        // 1. Read, save, and submit a report for ACMER PM 30W.
        let mut first_read = draft(source.path());
        first_read.shape = Some(shape.clone());
        let first_read = record_read_with(&ctx, Ok(first_read), Some("ACMER".into()), &[]).unwrap();
        let first_profile =
            apply_bsl_import(&ctx, first_read, "ACMER PM 30W".to_owned(), true).unwrap();
        assert_eq!(first_profile.name, "ACMER PM 30W");

        let remembered_first = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(remembered_first.len(), 1);
        crate::ops::onboarding::remember_laser_with_report(
            &ctx,
            remembered_first[0].fingerprint.clone(),
            &beambench_common::onboarding::OnboardingDossierInput {
                brand_and_model: "ACMER PM 30W".into(),
                laser_sources: "30W fiber".into(),
                motion_kind: beambench_common::onboarding::MotionKind::Galvo,
                workspace_mm: Some([110.0, 110.0]),
                peripherals: Default::default(),
                manual_url: None,
                willing_to_test: true,
                notes: String::new(),
            },
            true,
            Some("r-pm30"),
        )
        .unwrap();

        // 2. Read and save a second laser (ACMER PM 50W) with the exact same board signature.
        let mut second_read = draft(source.path());
        second_read.shape = Some(shape);
        let second_read =
            record_read_with(&ctx, Ok(second_read), Some("ACMER".into()), &[]).unwrap();
        let second_profile =
            apply_bsl_import(&ctx, second_read, "ACMER PM 50W".to_owned(), true).unwrap();
        assert_eq!(second_profile.name, "ACMER PM 50W");

        let remembered = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(remembered.len(), 2);
        let pm30 = remembered
            .iter()
            .find(|l| l.brand_and_model == "ACMER PM 30W")
            .expect("ACMER PM 30W must remain intact");
        let pm50 = remembered
            .iter()
            .find(|l| l.brand_and_model == "ACMER PM 50W")
            .expect("ACMER PM 50W must be stored as a separate remembered laser");
        assert_ne!(pm30.id, pm50.id);
        assert_eq!(pm30.last_report_id.as_deref(), Some("r-pm30"));
        assert!(pm30.last_report_sent.is_some());
        assert_eq!(pm50.last_report_id, None);
        assert_eq!(pm50.last_report_sent, None);
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a private, unpacked G3 Ultra board capture"]
fn g3_ultra_offline_setup() {
    let root = std::path::PathBuf::from(std::env::var_os("BB_G3_CAPTURE").unwrap());
    let draft = evidence_draft(&root).unwrap();
    println!(
        "unresolved {:?}, notices {:?}, warnings {:?}",
        draft.unresolved, draft.notices, draft.warnings
    );
    println!(
        "z {:?} half mm {:?} camera {} table {} area {}",
        draft.galvo.g3_z_axis_index,
        draft.galvo.g3_lift_half_mm_pulses,
        draft.camera_calibration.is_some(),
        draft.height_table.is_some(),
        draft.area.is_some()
    );
    assert_g3_setup(&draft);
}

#[cfg(test)]
fn assert_g3_setup(draft: &BslSetupDraft) {
    assert_eq!(draft.galvo.sources.len(), 2);
    assert!(draft.area.is_some());
    assert!(draft.height_table.is_some());
    assert!(draft.camera_calibration.is_some());
    assert_eq!(draft.galvo.g3_z_axis_index, Some(1));
    assert_eq!(draft.galvo.g3_lift_half_mm_pulses, Some(-3200));
    assert!(draft.galvo.g3_source_selector.is_some());
}
