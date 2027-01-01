//! Transient quality-test job pipeline (Material Test, Focus Test, Interval Test).
//!
//! Builds a synthetic in-memory `Project` from the active project context plus a per-tool request,
//! runs it through the planner with `QualityTestOrdering::RowMajor` so segments emit in append
//! order, and produces preview/G-code outputs without ever writing to `ServiceContext.plan_cache`,
//! mutating the active project, or pushing to the undo stack.
//!
//! ## Layer count tradeoff
//!
//! The plan describes "exactly two transient layers" (`Test Samples` + `Test Labels`). In practice
//! the planner emits one cut entry's settings per layer, so per-sample variation in speed, power,
//! Z, or interval requires **one layer per sample** — the synthetic project ends up with `N + 1`
//! layers (N samples + 1 labels). Conceptually they remain two groups; physically they are split
//! to give each sample its own settings without per-object overrides for speed/power/etc.

use beambench_common::StartFromMode;
use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::JobProgress;
use beambench_common::{AnchorPoint, ColorTag};
use beambench_core::ProjectOptimization;
use beambench_core::galvo::{GalvoEntrySettings, GalvoProfileSettings, GalvoSource};
use beambench_core::{
    CutEntry, CutEntryId, FocusTestSettings, FocusTestZMode, IntervalTestSettings, Layer, LayerRef,
    MachineProfile, MaterialTestAxis, MaterialTestAxisParam, MaterialTestSettings, ObjectData,
    ObjectId, OperationType, Project, ProjectObject, QualityTestError, QualityTestRequest,
    QualityTestWarning, RasterSettings, TextAlignment, TextAlignmentV, TextLayoutMode,
    VectorSettings, Workspace,
};
use beambench_grbl::{GcodeConfig, generate_gcode};
use beambench_planner::{
    ExecutionPlan, OptimizationRuntime, PlanSegment, PlannerInput,
    anchor_segments_to_target_for_origin, build_frame_plan, build_plan_with_input,
    calculate_work_bounds,
};
use beambench_preview::{PreviewData, distill_preview};
use beambench_streamer::JobController;
use beambench_xtool::{M1CompileConfig, compile_m1_job};

use crate::aliencell_runtime::{
    AliencellRuntimeJob, compile_aliencell_frame, compile_aliencell_job,
};
use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::ops::{machine, output, planning};
use crate::runtime::{
    ActiveJobHandle, MachineSessionHandle, MarlinRuntimeJob, SmoothiewareRuntimeJob,
};
use crate::xtool_runtime::XToolM1RuntimeJob;
use crate::xtool_v2_runtime::{
    XToolV2RuntimeJob, prepare_v2_frame_for_profile, prepare_v2_upload,
    resolve_v2_material_thickness_mm,
};

const SAMPLES_LAYER_PREFIX: &str = "QT/Samples";
const LABELS_LAYER_NAME: &str = "QT/Labels";
const SAMPLE_COLOR: &str = "#000000";
const LABEL_COLOR: &str = "#666666";
const LABEL_FONT_SIZE_MM: f64 = 3.0;
const LABEL_FONT_FAMILY: &str = "Liberation Sans";
const LABEL_GAP_MM: f64 = 1.5;

#[derive(Debug, Clone)]
pub struct TransientPreviewResponse {
    pub layers: Vec<Layer>,
    /// Drawing order, independent of the order in which samples are marked.
    pub cell_layer_ids: Vec<LayerRef>,
    pub cell_columns: u32,
    pub preview: PreviewData,
    pub warnings: Vec<QualityTestWarning>,
}

#[derive(Debug, Clone)]
pub struct TransientExportResponse {
    pub path: std::path::PathBuf,
    pub warnings: Vec<QualityTestWarning>,
}

#[derive(Debug, Clone)]
pub struct CanvasMaterialTestResponse {
    pub project: Project,
    pub warnings: Vec<QualityTestWarning>,
    pub created_object_ids: Vec<ObjectId>,
    pub created_layer_ids: Vec<LayerRef>,
}

/// Snapshot of the active project context needed to build a synthetic project.
///
/// Mirrors every project field the transient planner/streamer reads downstream — workspace,
/// origin/start-from transform stack, optimization (for `finish_position` and friends), material
/// height, and the seed cut entry. Anything missing here causes the synthetic job to diverge from
/// where the real job would land or how it would terminate.
pub struct ProjectContext {
    workspace: Workspace,
    job_origin: AnchorPoint,
    user_origin: Option<(f64, f64)>,
    start_from: StartFromMode,
    optimization: ProjectOptimization,
    material_height_mm: Option<f64>,
    seed_entry: CutEntry,
}

fn material_test_internal_seed() -> CutEntry {
    CutEntry::new(OperationType::Fill)
}

fn focus_test_internal_seed(settings: &FocusTestSettings) -> CutEntry {
    let mut entry = CutEntry::new(OperationType::Line);
    entry.speed_mm_min = settings.speed_mm_min.max(1.0);
    entry.power_percent = settings.power_percent.clamp(0.0, 100.0);
    entry.vector_settings = Some(VectorSettings::default());
    entry
}

fn interval_test_internal_seed(settings: &IntervalTestSettings) -> CutEntry {
    let mut entry = CutEntry::new(OperationType::Fill);
    entry.speed_mm_min = settings.speed_mm_min.max(1.0);
    entry.power_percent = settings.power_percent.clamp(0.0, 100.0);
    entry.raster_settings = Some(RasterSettings::default());
    entry
}

use beambench_core::quality_test::G3FocusTest;

fn validate_g3_test(s: &G3FocusTest, profile: &MachineProfile) -> ServiceResult<()> {
    let pitch = profile
        .focus_step_pulses_per_mm()
        .filter(|_| s.profile_id == profile.id)
        .ok_or_else(|| {
            ServiceError::invalid_input(
                "Select the G3 profile with its calibrated lift and turn off rotary mode.",
            )
        })?;
    let source = test_source(profile.galvo.as_ref(), Some(&s.galvo))
        .filter(|src| {
            s.galvo.source_id.as_ref() == Some(&src.id)
                && matches!(
                    src.kind,
                    beambench_core::galvo::GalvoSourceKind::Fiber
                        | beambench_core::galvo::GalvoSourceKind::Diode
                )
        })
        .ok_or_else(|| ServiceError::invalid_input("Choose a G3 marking source."))?;
    if source.kind == beambench_core::galvo::GalvoSourceKind::Fiber {
        let rounded = |power| {
            planning::fiber_percent(power, profile.max_power_percent, source.max_power_percent)
        };
        let square = rounded(s.power_percent / 2.);
        if square < 1. || square >= rounded(s.power_percent) {
            return Err(ServiceError::invalid_input(
                "Choose distinct, nonzero fiber powers for the stripes and square.",
            ));
        }
    }
    if ![0.1, 0.2, 0.5].contains(&s.step_mm)
        || (pitch.abs() * s.step_mm).floor()
            < f64::from(beambench_galvo::bsl::native::SMALLEST_LIFT_MOVE)
        || !(s.speed_mm_min.is_finite()
            && s.speed_mm_min > 0.
            && s.power_percent > 0.
            && s.power_percent
                <= profile
                    .max_power_percent
                    .min(source.max_power_percent)
                    .min(100.))
    {
        return Err(ServiceError::invalid_input(
            "Check the focus step, speed and power for this G3.",
        ));
    }
    Ok(())
}

fn internal_seed_for_request(request: &QualityTestRequest) -> CutEntry {
    match request {
        QualityTestRequest::G3Focus(s) => {
            let mut entry = CutEntry::new(OperationType::Line);
            entry.speed_mm_min = s.speed_mm_min;
            entry.power_percent = s.power_percent;
            entry.power_min_percent = s.power_percent;
            entry.vector_settings = Some(VectorSettings::default());
            entry.galvo = Some(GalvoEntrySettings {
                source_id: s.galvo.source_id.clone(),
                frequency_khz: s.galvo.frequency_khz,
                pulse_width_ns: s.galvo.pulse_width_ns,
                ..Default::default()
            });
            entry
        }
        QualityTestRequest::Material(_) => material_test_internal_seed(),
        QualityTestRequest::Focus(settings) => focus_test_internal_seed(settings),
        QualityTestRequest::Interval(settings) => interval_test_internal_seed(settings),
    }
}

fn profile_workspace(profile: &MachineProfile) -> Workspace {
    Workspace {
        bed_width_mm: profile.bed_width_mm,
        bed_height_mm: profile.bed_height_mm,
        origin: profile.origin,
    }
}

fn snapshot_context(
    ctx: &ServiceContext,
    request: &QualityTestRequest,
    profile: &MachineProfile,
) -> ServiceResult<ProjectContext> {
    if let QualityTestRequest::G3Focus(s) = request {
        validate_g3_test(s, profile)?;
    }
    if let QualityTestRequest::Material(settings) = request {
        validate_material_axes(settings, profile.galvo.as_ref())?;
    }
    let project_guard = ctx
        .project
        .lock()
        .map_err(|e| ServiceError::internal(format!("Failed to lock project: {e}")))?;
    if let Some(project) = project_guard.as_ref() {
        return Ok(ProjectContext {
            workspace: project.workspace.clone(),
            job_origin: project.job_origin,
            user_origin: project.user_origin,
            start_from: project.start_from,
            optimization: project.optimization.clone(),
            material_height_mm: project.material_height_mm,
            seed_entry: internal_seed_for_request(request),
        });
    }

    Ok(ProjectContext {
        workspace: profile_workspace(profile),
        job_origin: AnchorPoint::TopLeft,
        user_origin: None,
        start_from: StartFromMode::AbsoluteCoords,
        optimization: ProjectOptimization::default(),
        material_height_mm: None,
        seed_entry: internal_seed_for_request(request),
    })
}

fn active_machine_profile(ctx: &ServiceContext) -> ServiceResult<MachineProfile> {
    let settings = ctx
        .settings
        .lock()
        .map_err(|e| ServiceError::internal(format!("Failed to lock settings: {e}")))?;
    settings
        .active_profile_id
        .and_then(|id| settings.machine_profiles.iter().find(|p| p.id == id))
        .cloned()
        .ok_or_else(|| ServiceError::invalid_state("No active machine profile selected"))
}

/// Build a synthetic `Project` for the given request without touching active state.
pub fn build_synthetic_project(
    request: &QualityTestRequest,
    proj_ctx: &ProjectContext,
    machine_profile: &MachineProfile,
) -> (Project, Vec<QualityTestWarning>) {
    let mut warnings: Vec<QualityTestWarning> = Vec::new();

    let mut synthetic = Project::new("__quality_test_transient__");
    synthetic.workspace = proj_ctx.workspace.clone();
    synthetic.job_origin = proj_ctx.job_origin;
    synthetic.user_origin = proj_ctx.user_origin;
    // Copy the active project's transform stack and output policy so transient Frame/Start/export
    // land where the real job would land and finish where the user expects. The planner still
    // bypasses ordering passes via `QualityTestOrdering::RowMajor`; we only need the non-ordering
    // fields (finish_position, custom finish coords, start point, etc.).
    synthetic.start_from = proj_ctx.start_from;
    synthetic.optimization = proj_ctx.optimization.clone();
    synthetic.material_height_mm = proj_ctx.material_height_mm;
    synthetic.machine_profile_id = Some(machine_profile.id);
    synthetic.machine_profile_snapshot = Some(machine_profile.snapshot());

    let galvo = machine_profile.galvo.as_ref();
    let (sample_layers, sample_objects, label_objects) = match request {
        QualityTestRequest::G3Focus(s) => {
            // Only this in-memory project can opt in. A drawing or an IPC
            // project with different Z offsets cannot enable lift motion.
            synthetic.g3_focus_test_step_mm = Some(s.step_mm);
            synthetic.material_height_mm = None;
            generate_g3_focus_test(request, s)
        }
        QualityTestRequest::Material(s) => generate_material_test(s, galvo),
        QualityTestRequest::Focus(s) => generate_focus_test(s, &proj_ctx.seed_entry),
        QualityTestRequest::Interval(s) => generate_interval_test(s, &proj_ctx.seed_entry, galvo),
    };

    // `perforated_labels` is a Focus Test annotation knob — when on, the dedicated label layer
    // uses perforation so labels stay readable without changing the configured label power.
    let mut layers = sample_layers;
    let mut objects: Vec<ProjectObject> = sample_objects;
    if !label_objects.is_empty() {
        let perforated_labels = matches!(
            request,
            QualityTestRequest::Focus(s) if s.perforated_labels
        );
        let mut label_entry = match request {
            QualityTestRequest::Material(s) => material_text_entry(&s.text_entry),
            QualityTestRequest::Focus(s) => {
                let focus_seed = focus_test_internal_seed(s);
                focus_label_entry(&focus_seed, perforated_labels)
            }
            _ => interval_label_entry(&proj_ctx.seed_entry),
        };
        label_entry.galvo = sample_galvo_settings(request, galvo);
        let labels_layer_id = LayerRef::new();
        let labels_layer = Layer {
            id: labels_layer_id,
            name: LABELS_LAYER_NAME.to_string(),
            enabled: true,
            order_index: (layers.len() as u32) + 1,
            color_tag: ColorTag(LABEL_COLOR.to_string()),
            visible: true,
            is_tool_layer: false,
            fill_opacity: 1.0,
            entries: vec![label_entry],
            global_passes: 1,
            focus_step_mm: 0.0,
            camera_pattern: None,
        };
        layers.push(labels_layer);
        objects.extend(label_objects.into_iter().map(|mut obj| {
            obj.layer_id = labels_layer_id;
            obj
        }));
    }

    // Pre-flight bounds check using the union bbox of all sample geometry.
    if let Some(bbox) = union_bounds(&objects) {
        let bbox_w = bbox.max.x - bbox.min.x;
        let bbox_h = bbox.max.y - bbox.min.y;
        if bbox_w > machine_profile.bed_width_mm || bbox_h > machine_profile.bed_height_mm {
            warnings.push(QualityTestWarning::BoundsExceeded {
                bbox_w_mm: bbox_w,
                bbox_h_mm: bbox_h,
                bed_w_mm: machine_profile.bed_width_mm,
                bed_h_mm: machine_profile.bed_height_mm,
            });
        }
    }

    if machine_profile.galvo.is_some() {
        // A galvo head has no position to start from: the test sits where it
        // is placed in the field. The middle of the field marks best.
        synthetic.workspace = profile_workspace(machine_profile);
        synthetic.job_origin = AnchorPoint::TopLeft;
        synthetic.user_origin = None;
        synthetic.start_from = StartFromMode::AbsoluteCoords;
        if let Some(bounds) = union_bounds(&objects) {
            let (x, y) = galvo_test_center(request, machine_profile);
            translate_project_objects(
                &mut objects,
                x - (bounds.min.x + bounds.width() * 0.5),
                y - (bounds.min.y + bounds.height() * 0.5),
            );
        }
    }

    synthetic.layers = layers;
    synthetic.objects = objects;
    (synthetic, warnings)
}

/// Where a test is centered on a galvo profile, in the drawing's own
/// coordinates: the center the user set, or the middle of the field.
fn galvo_test_center(request: &QualityTestRequest, profile: &MachineProfile) -> (f64, f64) {
    match request {
        QualityTestRequest::Material(settings) if settings.absolute_center_enabled => {
            let y = if profile.origin == beambench_core::workspace::WorkspaceOrigin::TopLeft {
                settings.y_center_mm
            } else {
                profile.bed_height_mm - settings.y_center_mm
            };
            (settings.x_center_mm, y)
        }
        _ => (profile.bed_width_mm * 0.5, profile.bed_height_mm * 0.5),
    }
}

/// The source the test marks with: the one its settings name, or the
/// profile's first source.
fn test_source<'a>(
    galvo: Option<&'a GalvoProfileSettings>,
    entry: Option<&GalvoEntrySettings>,
) -> Option<&'a GalvoSource> {
    let galvo = galvo?;
    match entry.and_then(|entry| entry.source_id.as_deref()) {
        Some(id) => galvo.sources.iter().find(|source| source.id == id),
        None => galvo.sources.first(),
    }
}

/// Source, frequency and pulse width shared by everything a test marks, so
/// labels and border run on the same source as the samples. None on a
/// machine that is not a galvo.
fn sample_galvo_settings(
    request: &QualityTestRequest,
    galvo: Option<&GalvoProfileSettings>,
) -> Option<GalvoEntrySettings> {
    galvo?;
    match request {
        QualityTestRequest::Material(settings) => settings.sample_entry.galvo.clone(),
        QualityTestRequest::Interval(settings) => settings.galvo.clone(),
        QualityTestRequest::G3Focus(s) => Some(s.galvo.clone()),
        QualityTestRequest::Focus(_) => None,
    }
}

fn focus_label_entry(seed: &CutEntry, perforated: bool) -> CutEntry {
    let mut e = CutEntry::new(OperationType::Line);
    e.speed_mm_min = seed.speed_mm_min;
    e.air_assist = false;
    e.z_offset_mm = 0.0;
    e.power_percent = seed.power_percent.clamp(0.0, 100.0);
    let mut vs = VectorSettings::default();
    if perforated {
        // Focus labels use the original 10 ms pulses at the test speed.
        vs.perforation_lengths_mm = None;
        vs.perforation_on_ms = 10.0;
        vs.perforation_off_ms = 10.0;
        vs.perforation_enabled = true;
    }
    e.vector_settings = Some(vs);
    e
}

fn interval_label_entry(seed: &CutEntry) -> CutEntry {
    let mut e = CutEntry::new(OperationType::Line);
    e.speed_mm_min = seed.speed_mm_min;
    e.air_assist = false;
    e.z_offset_mm = 0.0;
    e.power_percent = (seed.power_percent * 0.5).clamp(5.0, 100.0);
    e.vector_settings = Some(VectorSettings::default());
    e
}

/// Compute bounding box union over all `ProjectObject` bounds.
fn union_bounds(objects: &[ProjectObject]) -> Option<Bounds> {
    let mut iter = objects.iter();
    let first = iter.next()?;
    let mut min = first.bounds.min;
    let mut max = first.bounds.max;
    for obj in iter {
        if obj.bounds.min.x < min.x {
            min.x = obj.bounds.min.x;
        }
        if obj.bounds.min.y < min.y {
            min.y = obj.bounds.min.y;
        }
        if obj.bounds.max.x > max.x {
            max.x = obj.bounds.max.x;
        }
        if obj.bounds.max.y > max.y {
            max.y = obj.bounds.max.y;
        }
    }
    Some(Bounds::new(min, max))
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

// ---------- Material Test (speed × power grid) ----------

#[derive(Debug, Clone)]
struct MaterialCell {
    row: u32,
    col: u32,
    grid_index: u32,
    x_value: f64,
    y_value: f64,
    entry: CutEntry,
}

fn grid_layer_ids(project: &Project, request: &QualityTestRequest) -> Vec<LayerRef> {
    let count = match request {
        QualityTestRequest::Material(s) => {
            s.x_axis.count.clamp(1, 10) * s.y_axis.count.clamp(1, 10)
        }
        QualityTestRequest::Interval(s) => s.steps.max(2),
        QualityTestRequest::Focus(_) | QualityTestRequest::G3Focus(_) => return Vec::new(),
    };
    // Samples come first, with a single rectangle per layer. Border and
    // label objects also have z indices, so exclude those before sorting.
    let mut samples = project
        .objects
        .iter()
        .zip(&project.layers)
        .take(count as usize)
        .take_while(|(_, layer)| layer.name.starts_with(SAMPLES_LAYER_PREFIX))
        .map(|(object, _)| (object.z_index, object.layer_id))
        .collect::<Vec<_>>();
    samples.sort_by_key(|(index, _)| *index);
    samples.into_iter().map(|(_, id)| id).collect()
}

fn generate_material_test(
    settings: &MaterialTestSettings,
    galvo: Option<&GalvoProfileSettings>,
) -> (Vec<Layer>, Vec<ProjectObject>, Vec<ProjectObject>) {
    let source = test_source(galvo, settings.sample_entry.galvo.as_ref());
    let numeric_width = galvo
        .zip(source)
        .is_some_and(|(g, s)| g.numeric_mopa_width(s));
    let shared_galvo = galvo.and(settings.sample_entry.galvo.clone());
    let min_interval = test_interval_minimum(galvo, settings.sample_entry.operation);
    let mut sample_layers = Vec::new();
    let mut sample_objects = Vec::new();
    let mut label_objects = Vec::new();

    let cw = settings.cell_w_mm.max(1.0);
    let ch = settings.cell_h_mm.max(1.0);
    let gap = settings.cell_spacing_mm.max(0.0);
    let x_axis = normalize_material_axis(
        &settings.x_axis,
        &settings.sample_entry,
        source,
        numeric_width,
    );
    let y_axis = normalize_material_axis(
        &settings.y_axis,
        &settings.sample_entry,
        source,
        numeric_width,
    );
    let label = |param, value| format_material_axis_label(param, value, settings.label_units);
    let axis_name = |param| match (param, settings.label_units) {
        (MaterialTestAxisParam::Speed, Some((distance, time))) => {
            let length = if distance == beambench_core::DisplayUnit::Inches {
                "in"
            } else {
                "mm"
            };
            let unit = if time == beambench_core::SpeedTimeUnit::Seconds {
                "s"
            } else {
                "min"
            };
            format!("S {length}/{unit}")
        }
        (MaterialTestAxisParam::Frequency, Some(_)) => "F kHz".into(),
        (MaterialTestAxisParam::PulseWidth, Some(_)) => "W ns".into(),
        (MaterialTestAxisParam::Power, Some(_)) => "P %".into(),
        (MaterialTestAxisParam::Interval, Some(_)) => "I mm".into(),
        _ => material_axis_name(param).to_owned(),
    };
    let cols = x_axis.count.clamp(1, 10);
    let rows = y_axis.count.clamp(1, 10);
    let grid_w = cols as f64 * cw + (cols.saturating_sub(1)) as f64 * gap;
    let grid_h = rows as f64 * ch + (rows.saturating_sub(1)) as f64 * gap;
    let grid_x = if settings.enable_text { 24.0 } else { 0.0 };
    let grid_y = if settings.enable_text {
        LABEL_FONT_SIZE_MM * 2.0 + LABEL_GAP_MM * 4.0
    } else {
        0.0
    };
    let mut cells = Vec::new();

    for row in 0..rows {
        let y_value = material_axis_value(&y_axis, row, source, numeric_width);
        let row_y = grid_y + (row as f64) * (ch + gap);
        if settings.enable_text {
            label_objects.push(make_text_label(
                grid_x - LABEL_GAP_MM,
                row_y + ch * 0.5,
                &label(y_axis.param, y_value),
                TextAlignment::Right,
                TextAlignmentV::Middle,
            ));
        }

        for col in 0..cols {
            let x_value = material_axis_value(&x_axis, col, source, numeric_width);
            let col_x = grid_x + (col as f64) * (cw + gap);

            if settings.enable_text && row == 0 {
                label_objects.push(make_text_label(
                    col_x + cw * 0.5,
                    grid_y - LABEL_GAP_MM,
                    &label(x_axis.param, x_value),
                    TextAlignment::Center,
                    TextAlignmentV::Bottom,
                ));
            }

            let mut entry = normalize_material_sample_entry(settings.sample_entry.clone());
            entry.galvo = shared_galvo.clone();
            apply_material_axis_value(&mut entry, y_axis.param, y_value, min_interval);
            apply_material_axis_value(&mut entry, x_axis.param, x_value, min_interval);
            let grid_index = row * cols + col;
            cells.push(MaterialCell {
                row,
                col,
                grid_index,
                x_value,
                y_value,
                entry,
            });
        }
    }

    if settings.enable_text {
        label_objects.push(make_text_label(
            grid_x + grid_w * 0.5,
            LABEL_GAP_MM + LABEL_FONT_SIZE_MM,
            &format!(
                "X {} / Y {}",
                axis_name(x_axis.param),
                axis_name(y_axis.param)
            ),
            TextAlignment::Center,
            TextAlignmentV::Bottom,
        ));
    }

    cells.sort_by(material_cell_order);
    for (order, cell) in cells.into_iter().enumerate() {
        let col_x = grid_x + (cell.col as f64) * (cw + gap);
        let row_y = grid_y + (cell.row as f64) * (ch + gap);
        let layer_id = LayerRef::new();
        let object = if material_operation_uses_filled_rect(cell.entry.operation) {
            make_filled_rect(layer_id, col_x, row_y, cw, ch, cell.grid_index as i32)
        } else {
            make_outline_rect(layer_id, col_x, row_y, cw, ch, cell.grid_index as i32)
        };
        sample_layers.push(Layer {
            id: layer_id,
            name: format!(
                "{}/r{}c{}-{}-{}",
                SAMPLES_LAYER_PREFIX,
                cell.row,
                cell.col,
                label(x_axis.param, cell.x_value),
                label(y_axis.param, cell.y_value)
            ),
            enabled: true,
            order_index: order as u32,
            color_tag: ColorTag(SAMPLE_COLOR.to_string()),
            visible: true,
            is_tool_layer: false,
            fill_opacity: 1.0,
            entries: vec![cell.entry],
            global_passes: 1,
            focus_step_mm: 0.0,
            camera_pattern: None,
        });
        sample_objects.push(object);
    }

    if settings.enable_border {
        let layer_id = LayerRef::new();
        sample_layers.push(Layer {
            id: layer_id,
            name: "QT/Border".to_string(),
            enabled: true,
            order_index: sample_layers.len() as u32,
            color_tag: ColorTag(LABEL_COLOR.to_string()),
            visible: true,
            is_tool_layer: false,
            fill_opacity: 1.0,
            entries: vec![{
                let mut entry = material_border_entry(&settings.border_entry);
                entry.galvo = shared_galvo.clone();
                entry
            }],
            global_passes: 1,
            focus_step_mm: 0.0,
            camera_pattern: None,
        });
        sample_objects.push(make_outline_rect(
            layer_id,
            grid_x,
            grid_y,
            grid_w,
            grid_h,
            i32::MAX - 1,
        ));
    }

    (sample_layers, sample_objects, label_objects)
}

/// All entry points, including imported recipes and direct requests, must
/// agree on the parameters and units before any geometry is produced.
fn validate_material_axes(
    settings: &MaterialTestSettings,
    galvo: Option<&GalvoProfileSettings>,
) -> ServiceResult<()> {
    let source = test_source(galvo, settings.sample_entry.galvo.as_ref());
    let numeric_width = galvo
        .zip(source)
        .is_some_and(|(g, s)| g.numeric_mopa_width(s));
    if settings.x_axis.param == settings.y_axis.param {
        return Err(ServiceError::invalid_input(
            "Choose two different Material Test axes.",
        ));
    }
    for axis in [&settings.x_axis, &settings.y_axis] {
        if normalize_material_axis(axis, &settings.sample_entry, source, numeric_width).param
            != axis.param
        {
            return Err(ServiceError::invalid_input(
                "Choose a Material Test axis supported by this operation and source.",
            ));
        }
        let valid = |v: f64| {
            v.is_finite()
                && match (axis.param, source) {
                    (MaterialTestAxisParam::Frequency, Some(src)) => {
                        (src.frequency_khz_min..=src.max_job_frequency_khz()).contains(&v)
                    }
                    (MaterialTestAxisParam::PulseWidth, _) if numeric_width => {
                        v.fract() == 0. && (1.0..=f64::from(u16::MAX)).contains(&v)
                    }
                    (MaterialTestAxisParam::PulseWidth, Some(src)) => {
                        src.pulse_widths_ns.iter().any(|&w| f64::from(w) == v)
                    }
                    _ => true,
                }
        };
        if !valid(axis.min) || !valid(axis.max) {
            return Err(ServiceError::invalid_input(
                "Choose a range supported by the selected laser source.",
            ));
        }
    }
    if let Some(src) = source
        && src.kind == beambench_core::galvo::GalvoSourceKind::Fiber
        && src.g3_laser_mode == Some(3)
    {
        let axes = [&settings.x_axis, &settings.y_axis];
        let freq_axis = axes
            .iter()
            .copied()
            .find(|axis| axis.param == MaterialTestAxisParam::Frequency);
        let width_axis = axes
            .iter()
            .copied()
            .find(|axis| axis.param == MaterialTestAxisParam::PulseWidth);
        let base_freq = settings
            .sample_entry
            .galvo
            .as_ref()
            .and_then(|g| g.frequency_khz)
            .unwrap_or(src.default_frequency_khz);
        let sweep_freq = freq_axis.map(|axis| {
            if axis.count.clamp(1, 10) == 1 {
                lerp(axis.min, axis.max, 0.5)
            } else {
                axis.min.max(axis.max)
            }
        });
        let base_width = settings
            .sample_entry
            .galvo
            .as_ref()
            .and_then(|g| g.pulse_width_ns)
            .or_else(|| src.pulse_widths_ns.first().copied())
            .or_else(|| src.g3_pen_pulses.map(|p| u32::from(p.mopa_width_ns)));
        let sweep_width = width_axis.and_then(|axis| {
            let normalized =
                normalize_material_axis(axis, &settings.sample_entry, Some(src), numeric_width);
            (0..normalized.count)
                .map(|i| {
                    material_axis_value(&normalized, i, Some(src), numeric_width)
                        .round()
                        .max(0.0) as u32
                })
                .max()
        });
        let sample_max_freq = sweep_freq.unwrap_or(base_freq);
        let sample_max_width = sweep_width.or(base_width);
        if let Some(width_ns) = sample_max_width
            && !beambench_core::galvo::bsl_mopa_width_fits(width_ns, sample_max_freq)
        {
            return Err(ServiceError::invalid_input(
                "Choose a pulse width that fits within the repetition period at the highest tested frequency.",
            ));
        }
        if (settings.enable_text || settings.enable_border)
            && let Some(width_ns) = base_width
            && !beambench_core::galvo::bsl_mopa_width_fits(width_ns, base_freq)
        {
            return Err(ServiceError::invalid_input(
                "Choose a pulse width that fits within the repetition period at the base frequency.",
            ));
        }
    }
    Ok(())
}

/// Even internal callers constructing a preview must never reuse a spacing,
/// frequency or pulse width as a speed.
fn normalize_material_axis(
    axis: &MaterialTestAxis,
    sample_entry: &CutEntry,
    source: Option<&GalvoSource>,
    numeric_width: bool,
) -> MaterialTestAxis {
    let mut axis = axis.clone();
    axis.count = axis.count.clamp(1, 10);
    let unavailable = match axis.param {
        MaterialTestAxisParam::Interval => !sample_entry.operation.uses_raster_settings(),
        MaterialTestAxisParam::Frequency => {
            source.is_none_or(|s| s.frequency_khz_min >= s.max_job_frequency_khz())
        }
        MaterialTestAxisParam::PulseWidth => {
            source.is_none_or(|s| s.pulse_widths_ns.iter().min() == s.pulse_widths_ns.iter().max())
        }
        _ => false,
    };
    if unavailable {
        axis.param = MaterialTestAxisParam::Speed;
        axis.min = sample_entry.speed_mm_min;
        axis.max = sample_entry.speed_mm_min;
    } else if numeric_width && axis.param == MaterialTestAxisParam::PulseWidth {
        let span = (axis.max - axis.min).abs().min(9.0) as u32;
        axis.count = axis.count.min(span + 1);
    } else if let (MaterialTestAxisParam::PulseWidth, Some(source)) = (axis.param, source) {
        axis.count = axis
            .count
            .min(pulse_steps(&axis, source).len().max(1) as u32);
    }
    axis
}

fn pulse_steps(axis: &MaterialTestAxis, source: &GalvoSource) -> Vec<f64> {
    let mut widths: Vec<_> = source
        .pulse_widths_ns
        .iter()
        .copied()
        .map(f64::from)
        .filter(|w| (axis.min.min(axis.max)..=axis.max.max(axis.min)).contains(w))
        .collect();
    widths.sort_by(f64::total_cmp);
    widths.dedup();
    if axis.min > axis.max {
        widths.reverse();
    }
    widths
}

/// The value a step of a side uses, as the machine will run it: a frequency
/// stays inside the source's range and a pulse width is one the source has.
fn material_axis_value(
    axis: &MaterialTestAxis,
    index: u32,
    source: Option<&GalvoSource>,
    numeric_width: bool,
) -> f64 {
    let value = if axis.count > 1 {
        let t = index as f64 / (axis.count - 1) as f64;
        lerp(axis.min, axis.max, t)
    } else {
        lerp(axis.min, axis.max, 0.5)
    };
    match (axis.param, source) {
        (MaterialTestAxisParam::Frequency, Some(source))
            if source.frequency_khz_min <= source.max_job_frequency_khz() =>
        {
            value.clamp(source.frequency_khz_min, source.max_job_frequency_khz())
        }
        (MaterialTestAxisParam::PulseWidth, _) if numeric_width => value.round(),
        (MaterialTestAxisParam::PulseWidth, Some(source)) => {
            let widths = pulse_steps(axis, source);
            let fraction = if axis.count > 1 {
                f64::from(index) / f64::from(axis.count - 1)
            } else {
                0.5
            };
            let step = (fraction * widths.len().saturating_sub(1) as f64).round() as usize;
            widths.get(step).copied().unwrap_or(value)
        }
        _ => value,
    }
}

fn normalize_material_sample_entry(mut entry: CutEntry) -> CutEntry {
    if entry.operation == OperationType::Image {
        entry.operation = OperationType::Fill;
    }
    if entry.operation.is_tool() {
        entry.operation = OperationType::Fill;
    }
    if entry.operation.uses_raster_settings() && entry.raster_settings.is_none() {
        entry.raster_settings = Some(RasterSettings::default());
    }
    if !entry.operation.uses_raster_settings() {
        entry.raster_settings = None;
    }
    if entry.operation.uses_vector_settings() && entry.vector_settings.is_none() {
        entry.vector_settings = Some(VectorSettings::default());
    }
    if !entry.operation.uses_vector_settings() {
        entry.vector_settings = None;
    }
    entry.air_assist = false;
    entry.output_enabled = true;
    entry
}

fn test_interval_minimum(galvo: Option<&GalvoProfileSettings>, operation: OperationType) -> f64 {
    if galvo.is_some() && matches!(operation, OperationType::Fill | OperationType::Image) {
        0.001
    } else {
        0.01
    }
}

fn apply_material_axis_value(
    entry: &mut CutEntry,
    param: MaterialTestAxisParam,
    value: f64,
    min_interval: f64,
) {
    match param {
        MaterialTestAxisParam::Speed => {
            entry.speed_mm_min = value.max(1.0);
        }
        MaterialTestAxisParam::Power => {
            entry.power_percent = value.clamp(0.0, 100.0);
        }
        MaterialTestAxisParam::Interval => {
            let interval = value.max(min_interval);
            let rs = entry
                .raster_settings
                .get_or_insert_with(RasterSettings::default);
            rs.line_interval_mm = interval;
            rs.dpi = (25.4 / interval).round().max(1.0) as u32;
        }
        MaterialTestAxisParam::Frequency => {
            entry
                .galvo
                .get_or_insert_with(Default::default)
                .frequency_khz = Some(value);
        }
        MaterialTestAxisParam::PulseWidth => {
            entry
                .galvo
                .get_or_insert_with(Default::default)
                .pulse_width_ns = Some(value.round().max(0.0) as u32);
        }
        MaterialTestAxisParam::Passes => {
            let passes = value.round().max(1.0) as u32;
            if entry.operation.uses_raster_settings() {
                let rs = entry
                    .raster_settings
                    .get_or_insert_with(RasterSettings::default);
                rs.passes = passes;
            }
            if entry.operation.uses_vector_settings() {
                let vs = entry
                    .vector_settings
                    .get_or_insert_with(VectorSettings::default);
                vs.passes = passes;
            }
        }
    }
}

fn material_operation_uses_filled_rect(operation: OperationType) -> bool {
    matches!(
        operation,
        OperationType::Fill | OperationType::Image | OperationType::OffsetFill
    )
}

fn material_entry_interval(entry: &CutEntry) -> f64 {
    entry
        .raster_settings
        .as_ref()
        .map(|rs| rs.effective_line_interval_mm())
        .unwrap_or(f64::INFINITY)
}

fn material_entry_pulse_width_ns(entry: &CutEntry) -> Option<u32> {
    entry.galvo.as_ref().and_then(|g| g.pulse_width_ns)
}

fn material_entry_frequency_khz(entry: &CutEntry) -> f64 {
    entry
        .galvo
        .as_ref()
        .and_then(|g| g.frequency_khz)
        .unwrap_or(0.0)
}

/// Safest samples run first: fastest speed, lowest power, widest interval, fewest passes,
/// shortest MOPA pulse width, highest frequency, then stable grid order.
fn material_cell_order(a: &MaterialCell, b: &MaterialCell) -> std::cmp::Ordering {
    b.entry
        .speed_mm_min
        .total_cmp(&a.entry.speed_mm_min)
        .then_with(|| a.entry.power_percent.total_cmp(&b.entry.power_percent))
        .then_with(|| {
            material_entry_interval(&a.entry).total_cmp(&material_entry_interval(&b.entry))
        })
        .then_with(|| {
            a.entry
                .passes_for_operation()
                .cmp(&b.entry.passes_for_operation())
        })
        .then_with(|| {
            material_entry_pulse_width_ns(&a.entry).cmp(&material_entry_pulse_width_ns(&b.entry))
        })
        .then_with(|| {
            material_entry_frequency_khz(&b.entry)
                .total_cmp(&material_entry_frequency_khz(&a.entry))
        })
        .then_with(|| a.grid_index.cmp(&b.grid_index))
}

fn material_axis_name(param: MaterialTestAxisParam) -> &'static str {
    match param {
        MaterialTestAxisParam::Speed => "Speed",
        MaterialTestAxisParam::Power => "Power",
        MaterialTestAxisParam::Interval => "Interval",
        MaterialTestAxisParam::Passes => "Passes",
        MaterialTestAxisParam::Frequency => "Frequency",
        MaterialTestAxisParam::PulseWidth => "Pulse width",
    }
}

fn format_material_axis_label(
    param: MaterialTestAxisParam,
    value: f64,
    units: Option<(beambench_core::DisplayUnit, beambench_core::SpeedTimeUnit)>,
) -> String {
    if let (MaterialTestAxisParam::Speed, Some((length, time))) = (param, units) {
        let speed = value
            / if length == beambench_core::DisplayUnit::Inches {
                25.4
            } else {
                1.
            };
        let speed = speed
            / if time == beambench_core::SpeedTimeUnit::Seconds {
                60.
            } else {
                1.
            };
        return format!("S{speed:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned();
    }
    match param {
        MaterialTestAxisParam::Speed => format!("S{value:.0}"),
        MaterialTestAxisParam::Power => format!("P{value:.0}"),
        MaterialTestAxisParam::Interval if value < 0.01 => format!("I{value:.4}"),
        MaterialTestAxisParam::Interval => format!("I{value:.3}"),
        MaterialTestAxisParam::Passes => format!("Pass{:.0}", value.round().max(1.0)),
        MaterialTestAxisParam::Frequency if (value - value.round()).abs() < 0.05 => {
            format!("F{value:.0}")
        }
        MaterialTestAxisParam::Frequency => format!("F{value:.1}"),
        MaterialTestAxisParam::PulseWidth => format!("W{value:.0}"),
    }
}

fn material_text_entry(seed: &CutEntry) -> CutEntry {
    let mut entry = seed.clone();
    entry.operation = OperationType::Line;
    entry.raster_settings = None;
    if entry.vector_settings.is_none() {
        entry.vector_settings = Some(VectorSettings::default());
    }
    entry.air_assist = false;
    entry.output_enabled = true;
    entry
}

fn material_border_entry(seed: &CutEntry) -> CutEntry {
    material_text_entry(seed)
}

// ---------- Focus Test (Z sweep) ----------

fn generate_focus_test(
    settings: &FocusTestSettings,
    seed: &CutEntry,
) -> (Vec<Layer>, Vec<ProjectObject>, Vec<ProjectObject>) {
    let mut sample_layers = Vec::new();
    let mut sample_objects = Vec::new();
    let mut label_objects = Vec::new();

    let intervals = settings.intervals.max(1);
    let line_count = intervals + 1;
    let line_len = settings.line_length_mm.max(1.0);
    let row_h = settings.step_spacing_mm.max(1.0);
    let top_margin = LABEL_FONT_SIZE_MM + LABEL_GAP_MM;

    for i in 0..line_count {
        let t = i as f64 / intervals as f64;
        let z_step = lerp(settings.z_min_mm, settings.z_max_mm, t);
        let y = top_margin + (i as f64) * row_h;

        // One layer per Z step. Sample lines burn at the Focus Test's configured speed/power;
        // `perforated_labels` affects only the dedicated label-layer entry built later.
        let mut entry = seed.clone();
        entry.id = CutEntryId::new();
        // Store the tested offset only; absolute material-height base is applied in G-code output.
        entry.z_offset_mm = z_step;
        entry.operation = OperationType::Line;
        entry.speed_mm_min = settings.speed_mm_min;
        entry.power_percent = settings.power_percent.clamp(0.0, 100.0);
        entry.power_min_percent = entry.power_percent;
        entry.vector_settings = Some(VectorSettings::default());
        entry.raster_settings = None;

        let layer_id = LayerRef::new();
        sample_layers.push(Layer {
            id: layer_id,
            name: format!("{}/z{:.3}", SAMPLES_LAYER_PREFIX, z_step),
            enabled: true,
            order_index: i,
            color_tag: ColorTag(SAMPLE_COLOR.to_string()),
            visible: true,
            is_tool_layer: false,
            fill_opacity: 1.0,
            entries: vec![entry],
            global_passes: 1,
            focus_step_mm: 0.0,
            camera_pattern: None,
        });
        sample_objects.push(make_horizontal_line(layer_id, 0.0, y, line_len, i as i32));
        label_objects.push(make_text_label(
            line_len + LABEL_GAP_MM,
            y,
            &format!("Z{:+.2}", z_step),
            TextAlignment::Left,
            TextAlignmentV::Middle,
        ));
    }

    (sample_layers, sample_objects, label_objects)
}

// ---------- Interval Test (line interval sweep) ----------

fn generate_interval_test(
    settings: &IntervalTestSettings,
    seed: &CutEntry,
    galvo: Option<&GalvoProfileSettings>,
) -> (Vec<Layer>, Vec<ProjectObject>, Vec<ProjectObject>) {
    let shared_galvo = galvo.and(settings.galvo.clone());
    let mut sample_layers = Vec::new();
    let mut sample_objects = Vec::new();
    let mut label_objects = Vec::new();

    let steps = settings.steps.max(2);
    let cw = settings.cell_w_mm.max(1.0);
    let ch = settings.cell_h_mm.max(1.0);
    let gap = settings.cell_spacing_mm.max(0.0);
    let grid_y = LABEL_FONT_SIZE_MM + LABEL_GAP_MM;

    for i in 0..steps {
        let t = i as f64 / (steps - 1) as f64;
        let interval = lerp(settings.interval_min_mm, settings.interval_max_mm, t)
            .max(test_interval_minimum(galvo, OperationType::Fill));
        let x = (i as f64) * (cw + gap);
        let y = grid_y;

        let mut entry = seed.clone();
        entry.id = CutEntryId::new();
        entry.operation = OperationType::Fill;
        entry.speed_mm_min = settings.speed_mm_min;
        entry.power_percent = settings.power_percent.clamp(0.0, 100.0);
        entry.power_min_percent = entry.power_percent;
        let mut rs = entry.raster_settings.unwrap_or_default();
        rs.line_interval_mm = interval;
        rs.dpi = (25.4 / interval).round().max(1.0) as u32;
        entry.raster_settings = Some(rs);
        entry.vector_settings = None;
        entry.galvo = shared_galvo.clone();

        let layer_id = LayerRef::new();
        sample_layers.push(Layer {
            id: layer_id,
            name: format!(
                "{}/i{interval:.precision$}",
                SAMPLES_LAYER_PREFIX,
                precision = if interval < 0.01 { 4 } else { 3 }
            ),
            enabled: true,
            order_index: i,
            color_tag: ColorTag(SAMPLE_COLOR.to_string()),
            visible: true,
            is_tool_layer: false,
            fill_opacity: 1.0,
            entries: vec![entry],
            global_passes: 1,
            focus_step_mm: 0.0,
            camera_pattern: None,
        });
        sample_objects.push(make_filled_rect(layer_id, x, y, cw, ch, i as i32));
        label_objects.push(make_text_label(
            x + cw * 0.5,
            y - LABEL_GAP_MM,
            &format!(
                "{interval:.precision$}",
                precision = if interval < 0.01 { 4 } else { 2 }
            ),
            TextAlignment::Center,
            TextAlignmentV::Bottom,
        ));
    }

    (sample_layers, sample_objects, label_objects)
}

// ---------- Object construction helpers ----------

fn make_filled_rect(
    layer_id: LayerRef,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    z_index: i32,
) -> ProjectObject {
    let path_data = format!(
        "M{x} {y} L{x_end} {y} L{x_end} {y_end} L{x} {y_end} Z",
        x = x,
        y = y,
        x_end = x + w,
        y_end = y + h,
    );
    let mut obj = ProjectObject::new(
        format!("qt_sample_{}", z_index),
        layer_id,
        Bounds::new(Point2D::new(x, y), Point2D::new(x + w, y + h)),
        ObjectData::VectorPath {
            path_data,
            closed: true,
            ruler_guide_axis: None,
        },
    );
    obj.z_index = z_index;
    obj
}

fn make_outline_rect(
    layer_id: LayerRef,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    z_index: i32,
) -> ProjectObject {
    make_filled_rect(layer_id, x, y, w, h, z_index)
}

/// Each height has two consecutive pens. The lift stays still for the
/// entire row, including the change to the half-power contrast square.
fn generate_g3_focus_test(
    request: &QualityTestRequest,
    settings: &G3FocusTest,
) -> (Vec<Layer>, Vec<ProjectObject>, Vec<ProjectObject>) {
    let mut layers = Vec::with_capacity(2 * G3FocusTest::ROWS);
    let mut objects = Vec::with_capacity(G3FocusTest::ROWS * G3FocusTest::strokes_per_row());
    // Canvas Y always increases downwards. The planner converts to the
    // machine origin once, just as it does for normal artwork.
    let side = G3FocusTest::SIZE_UM as f64 / 1000.;
    for row in 0..G3FocusTest::ROWS {
        // Extra space after the highest row identifies it on a rotated card.
        let y = row as f64 * 3.5 + if row == 0 { 0. } else { 1.6 };
        for (name, power, pitches, left) in [
            (
                "Stripes",
                settings.power_percent,
                G3FocusTest::PITCHES_UM.as_slice(),
                0.,
            ),
            (
                "Square",
                settings.power_percent / 2.,
                &[G3FocusTest::SQUARE_PITCH_UM][..],
                16.8,
            ),
        ] {
            let mut entry = internal_seed_for_request(request);
            entry.z_offset_mm = G3FocusTest::offset(row, settings.step_mm);
            entry.power_percent = power;
            entry.power_min_percent = power;
            let id = LayerRef::new();
            layers.push(Layer {
                id,
                name: format!("{SAMPLES_LAYER_PREFIX}/{:+.1} mm/{name}", entry.z_offset_mm),
                enabled: true,
                order_index: layers.len() as u32,
                color_tag: ColorTag(SAMPLE_COLOR.into()),
                visible: true,
                is_tool_layer: false,
                fill_opacity: 1.,
                entries: vec![entry],
                global_passes: 1,
                focus_step_mm: 0.,
                camera_pattern: None,
            });
            for (column, &pitch) in pitches.iter().enumerate() {
                let x = left + column as f64 * 3.2;
                for line in 0..=G3FocusTest::SIZE_UM / pitch {
                    let line_y = y + (line * pitch) as f64 / 1000.;
                    objects.push(make_horizontal_line(
                        id,
                        x,
                        line_y,
                        side,
                        objects.len() as i32,
                    ));
                }
            }
        }
    }
    (layers, objects, Vec::new())
}

fn make_horizontal_line(
    layer_id: LayerRef,
    x: f64,
    y: f64,
    len: f64,
    z_index: i32,
) -> ProjectObject {
    let path_data = format!("M{x} {y} L{x_end} {y}", x = x, y = y, x_end = x + len);
    let mut obj = ProjectObject::new(
        format!("qt_sample_{}", z_index),
        layer_id,
        Bounds::new(Point2D::new(x, y), Point2D::new(x + len, y)),
        ObjectData::VectorPath {
            path_data,
            closed: false,
            ruler_guide_axis: None,
        },
    );
    obj.z_index = z_index;
    obj
}

fn make_text_label(
    x: f64,
    y: f64,
    content: &str,
    h_align: TextAlignment,
    v_align: TextAlignmentV,
) -> ProjectObject {
    // Resolve glyphs before anchoring: estimated centered bounds let right-
    // aligned row labels intrude into the first sample column.
    let w = (content.len() as f64) * LABEL_FONT_SIZE_MM * 0.6;
    let h = LABEL_FONT_SIZE_MM;
    let (anchor_x, anchor_y) = (x, y);
    let bounds_min = Point2D::new(anchor_x - w * 0.5, anchor_y - h * 0.5);
    let bounds_max = Point2D::new(anchor_x + w * 0.5, anchor_y + h * 0.5);
    let mut obj = ProjectObject::new(
        format!("qt_label_{}_{}", anchor_x as i32, anchor_y as i32),
        LayerRef::new(),
        Bounds::new(bounds_min, bounds_max),
        ObjectData::Text {
            content: content.to_string(),
            font_family: LABEL_FONT_FAMILY.to_string(),
            font_size_mm: LABEL_FONT_SIZE_MM,
            alignment: h_align,
            alignment_v: v_align,
            bold: false,
            italic: false,
            upper_case: false,
            welded: false,
            h_spacing: 0.0,
            v_spacing: 0.0,
            on_path: false,
            path_offset: 0.0,
            distort: false,
            layout_mode: TextLayoutMode::default(),
            rtl: false,
            bend_radius: 0.0,
            transform_style: beambench_core::TextTransformStyle::None,
            transform_curve: 0.0,
            circle_placement: beambench_core::TextCirclePlacement::TopOutside,
            max_width: None,
            squeeze: false,
            ignore_empty_vars: false,
            resolved_font_source: None,
            resolved_font_key: None,
            resolved_path_data: None,
            missing_font: false,
            missing_glyphs: Vec::new(),
            guide_path_id: None,
            variable_text: None,
        },
    );
    beambench_core::vector::text_to_path::refresh_text_object_cache(&mut obj.data, &obj.bounds);
    if let Some(glyph_bounds) =
        beambench_core::vector::text_to_path::text_object_local_path(&obj.data)
            .and_then(|path| path.visual_bounds())
    {
        let w = glyph_bounds.width();
        let h = glyph_bounds.height();
        let min_x = match h_align {
            TextAlignment::Left => x,
            TextAlignment::Center => x - w * 0.5,
            TextAlignment::Right => x - w,
        };
        let min_y = match v_align {
            TextAlignmentV::Top => y,
            TextAlignmentV::Middle => y - h * 0.5,
            TextAlignmentV::Bottom => y - h,
        };
        obj.bounds = Bounds::new(
            Point2D::new(min_x - glyph_bounds.min.x, min_y - glyph_bounds.min.y),
            Point2D::new(
                min_x - glyph_bounds.min.x + w,
                min_y - glyph_bounds.min.y + h,
            ),
        );
    }
    obj.z_index = i32::MAX; // Labels sort last.
    obj
}

// ---------- Plan / preview / G-code building ----------

fn build_transient_plan(
    synthetic: &Project,
    profile: &MachineProfile,
) -> ServiceResult<ExecutionPlan> {
    let calibration = output::build_planner_calibration(profile);
    let input = PlannerInput::new(
        synthetic.optimization.clone(),
        OptimizationRuntime::default(),
        calibration,
    )
    .with_row_major_ordering();
    build_plan_with_input(synthetic, &input)
        .map_err(|e| ServiceError::invalid_state(format!("Quality-test plan build failed: {e}")))
}

fn focus_test_lift_seconds(profile: &MachineProfile, step: f64) -> ServiceResult<f64> {
    let pitch = profile
        .focus_step_pulses_per_mm()
        .ok_or_else(|| ServiceError::invalid_input("Missing lift calibration."))?;
    let positions =
        (0..G3FocusTest::ROWS).map(|i| (-G3FocusTest::offset(i, step) * pitch).round() as i32);
    Ok(planning::lift_secs(positions.chain([0])))
}

/// Produce a transient preview without touching plan cache or project state.
pub fn quality_test_preview(
    ctx: &ServiceContext,
    request: &QualityTestRequest,
) -> ServiceResult<TransientPreviewResponse> {
    let profile = active_machine_profile(ctx)?;
    let proj_ctx = snapshot_context(ctx, request, &profile)?;
    gate_focus_material_height_for_context(request, &proj_ctx)?;
    let (synthetic, warnings) = build_synthetic_project(request, &proj_ctx, &profile);
    if let Some(error) = galvo_field_overflow(&synthetic, &profile) {
        return Err(ServiceError::invalid_state(error.to_string()));
    }
    let plan = build_placed_transient_plan(&synthetic, &profile, request, false)?;
    let mut preview = distill_preview(&plan);
    if let Some(step) = synthetic.g3_focus_test_step_mm {
        // Fit the swatches, excluding the initial jump from the field origin.
        preview.bounds = calculate_work_bounds(&plan.segments);
        preview.stats.estimated_duration_secs += focus_test_lift_seconds(&profile, step)?;
    }
    // This figure already has a focus test's lift moves in it.
    if let Ok(Some(seconds)) = planning::galvo_job_seconds(&plan, &synthetic, &profile) {
        preview.stats.estimated_duration_secs = seconds;
    }
    let cell_layer_ids = grid_layer_ids(&synthetic, request);
    let source = test_source(
        profile.galvo.as_ref(),
        sample_galvo_settings(request, profile.galvo.as_ref()).as_ref(),
    );
    let cell_columns = match request {
        QualityTestRequest::Material(s) => {
            let numeric_width = profile
                .galvo
                .as_ref()
                .zip(source)
                .is_some_and(|(g, s)| g.numeric_mopa_width(s));
            normalize_material_axis(&s.x_axis, &s.sample_entry, source, numeric_width).count
        }
        QualityTestRequest::Interval(s) => s.steps.max(2),
        QualityTestRequest::Focus(_) | QualityTestRequest::G3Focus(_) => 0,
    };
    let mut layers = synthetic.layers;
    // Only project representable power into the returned test recipes. Keep the
    // actual job inputs intact so preflight can reject over-limit requests.
    if profile.firmware_type.eq_ignore_ascii_case("bsl")
        && let Some(source) =
            source.filter(|s| s.kind == beambench_core::galvo::GalvoSourceKind::Fiber)
    {
        for entry in layers.iter_mut().flat_map(|layer| &mut layer.entries) {
            if entry.power_percent <= profile.max_power_percent.min(source.max_power_percent) {
                entry.power_percent = planning::fiber_percent(
                    entry.power_percent,
                    profile.max_power_percent,
                    source.max_power_percent,
                );
                entry.power_min_percent = entry.power_min_percent.min(entry.power_percent);
            }
        }
    }
    Ok(TransientPreviewResponse {
        preview,
        warnings,
        layers,
        cell_layer_ids,
        cell_columns,
    })
}

/// Generate G-code for a transient quality-test job and write it to disk.
pub fn quality_test_export_gcode(
    ctx: &ServiceContext,
    request: &QualityTestRequest,
    path: &std::path::Path,
) -> ServiceResult<TransientExportResponse> {
    if matches!(request, QualityTestRequest::G3Focus(_)) {
        return Err(ServiceError::invalid_input(
            "A G3 focus test cannot be exported as G-code.",
        ));
    }
    let profile = active_machine_profile(ctx)?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Quality-test G-code export is not available while rotary mode is active",
        ));
    }
    let proj_ctx = snapshot_context(ctx, request, &profile)?;
    gate_focus_material_height_for_context(request, &proj_ctx)?;
    let (synthetic, warnings) = build_synthetic_project(request, &proj_ctx, &profile);
    let plan = build_placed_transient_plan(&synthetic, &profile, request, false)?;
    let config = quality_test_gcode_config(&synthetic, &profile, request);
    let lines = generate_gcode(&plan, &config)
        .map_err(|e| ServiceError::invalid_state(format!("G-code generation failed: {e}")))?;
    std::fs::write(path, lines.join("\n"))
        .map_err(|e| ServiceError::internal(format!("Failed to write G-code: {e}")))?;
    Ok(TransientExportResponse {
        path: path.to_path_buf(),
        warnings,
    })
}

fn quality_test_gcode_config(
    synthetic: &Project,
    profile: &MachineProfile,
    request: &QualityTestRequest,
) -> GcodeConfig {
    let mut config = output::build_gcode_config(&synthetic.optimization, profile);
    output::apply_project_gcode_metadata(&mut config, synthetic);
    if let QualityTestRequest::Focus(settings) = request {
        config.z_mode = settings.mode;
        config.optimize_z_moves = true;
    }
    config
}

fn quality_test_frame_gcode_config(
    synthetic: &Project,
    profile: &MachineProfile,
    request: &QualityTestRequest,
) -> GcodeConfig {
    let mut config = quality_test_gcode_config(synthetic, profile, request);
    config.z_moves_enabled = false;
    config.z_offset_cut_entry_ids.clear();
    config.z_step_per_pass_cut_entry_ids.clear();
    config
}

fn gate_focus_material_height_for_context(
    request: &QualityTestRequest,
    proj_ctx: &ProjectContext,
) -> ServiceResult<()> {
    if matches!(
        request,
        QualityTestRequest::Focus(FocusTestSettings {
            mode: FocusTestZMode::AbsoluteWorkCoord,
            ..
        })
    ) && proj_ctx.material_height_mm.is_none()
    {
        return Err(ServiceError::invalid_state(
            "absolute Z mode requires Project.material_height_mm to be set",
        ));
    }
    Ok(())
}

/// Materialize a generated Material Test as real project layers and objects.
///
/// Preview/Frame/Start remain transient so tests do not modify the project.
/// This canvas action is a Beam Bench enhancement for users who want to inspect, move, edit,
/// save, or run the generated grid like ordinary artwork.
pub fn quality_test_create_material_on_canvas(
    ctx: &ServiceContext,
    settings: &MaterialTestSettings,
) -> Result<CanvasMaterialTestResponse, QualityTestError> {
    let request = QualityTestRequest::Material(settings.clone());
    let profile =
        active_machine_profile(ctx).map_err(|_| QualityTestError::NoActiveMachineProfile)?;
    let proj_ctx =
        snapshot_context(ctx, &request, &profile).map_err(|e| QualityTestError::Internal {
            message: e.to_string(),
        })?;
    let (mut synthetic, warnings) = build_synthetic_project(&request, &proj_ctx, &profile);
    place_synthetic_project_on_canvas(&mut synthetic, &request, &profile);
    if union_bounds(&synthetic.objects).is_none() {
        return Err(no_geometry_error());
    }
    append_synthetic_project_to_canvas(ctx, synthetic, warnings)
}

/// Apply the synthetic project's job-origin and start-from transforms to a freshly-built plan.
/// Mirrors `machine::frame_job`'s transform sequence so quality-test motion lands where the real
/// engraving will burn on the bed. The plan arrives in machine space (the builder applies the
/// workspace transform internally but skips anchoring because the transient runtime carries no
/// live position), so the anchor translation happens here with the real position.
fn apply_project_transforms(
    plan: &mut ExecutionPlan,
    synthetic: &Project,
    ctx: &ServiceContext,
    profile: &MachineProfile,
) -> ServiceResult<()> {
    let target = match synthetic.start_from {
        StartFromMode::AbsoluteCoords => None,
        StartFromMode::UserOrigin => Some(synthetic.user_origin.ok_or_else(|| {
            ServiceError::invalid_state(
                "[user_origin_not_set] User Origin is selected, but no user origin has been set. Move the laser to the intended origin and choose Set Here before framing.",
            )
            .with_details(serde_json::json!({ "kind": "user_origin_not_set" }))
        })?),
        StartFromMode::CurrentPosition => Some(
            ctx.optimization_runtime
                .lock()
                .map_err(|e| {
                    ServiceError::internal(format!("Failed to lock optimization_runtime: {e}"))
                })?
                .current_position
                .ok_or_else(|| {
                    ServiceError::invalid_state(
                        "[current_position_unavailable] Current Position requires a connected machine with a reported work position.",
                    )
                    .with_details(serde_json::json!({ "kind": "current_position_unavailable" }))
                })?,
        ),
    };
    if let Some(target) = target {
        let content_bounds = calculate_work_bounds(&plan.segments);
        anchor_segments_to_target_for_origin(
            &mut plan.segments,
            synthetic.job_origin,
            &content_bounds,
            synthetic.workspace.origin,
            target,
        );
        // Translating an existing return move would shift its destination
        // along with the artwork. Resolve it only after live placement.
        if let Some(travel) = beambench_planner::builder::finish_travel(
            &plan.segments,
            &synthetic.optimization,
            Some(target),
        ) {
            plan.total_distance_mm +=
                beambench_planner::stats::calculate_distance(std::slice::from_ref(&travel));
            plan.estimated_duration_secs +=
                beambench_planner::stats::segment_duration_with_calibration(
                    &travel,
                    &output::build_planner_calibration(profile),
                );
            plan.segments.push(travel);
        }
    }
    plan.bounds = calculate_work_bounds(&plan.segments);
    Ok(())
}

/// The center the finished plan is moved to. A galvo test is placed when its
/// drawing is built, so its plan stays where it is.
fn material_center(request: &QualityTestRequest, profile: &MachineProfile) -> Option<(f64, f64)> {
    match request {
        _ if profile.galvo.is_some() => None,
        QualityTestRequest::Material(settings) if settings.absolute_center_enabled => {
            Some((settings.x_center_mm, settings.y_center_mm))
        }
        _ => None,
    }
}

fn bounds_exceeded_error(bounds: &Bounds, profile: &MachineProfile) -> Option<QualityTestError> {
    let bbox_w = bounds.width();
    let bbox_h = bounds.height();
    let eps = 1e-6;
    if bbox_w > profile.bed_width_mm + eps
        || bbox_h > profile.bed_height_mm + eps
        || bounds.min.x < -eps
        || bounds.min.y < -eps
        || bounds.max.x > profile.bed_width_mm + eps
        || bounds.max.y > profile.bed_height_mm + eps
    {
        Some(QualityTestError::BoundsExceeded {
            bbox_w_mm: bbox_w,
            bbox_h_mm: bbox_h,
            bed_w_mm: profile.bed_width_mm,
            bed_h_mm: profile.bed_height_mm,
        })
    } else {
        None
    }
}

fn no_geometry_error() -> QualityTestError {
    QualityTestError::Internal {
        message: "No geometry generated".to_string(),
    }
}

fn live_placement_error(error: ServiceError) -> QualityTestError {
    match error
        .details
        .as_ref()
        .and_then(|details| details.get("kind"))
        .and_then(serde_json::Value::as_str)
    {
        Some("current_position_unavailable") => QualityTestError::CurrentPositionUnavailable,
        Some("user_origin_not_set") => QualityTestError::UserOriginNotSet,
        _ => QualityTestError::Internal {
            message: error.to_string(),
        },
    }
}

fn translate_bounds(bounds: Bounds, dx: f64, dy: f64) -> Bounds {
    Bounds::new(
        Point2D::new(bounds.min.x + dx, bounds.min.y + dy),
        Point2D::new(bounds.max.x + dx, bounds.max.y + dy),
    )
}

fn translate_object(object: &mut ProjectObject, dx: f64, dy: f64) {
    object.bounds = translate_bounds(object.bounds, dx, dy);
}

fn translate_project_objects(objects: &mut [ProjectObject], dx: f64, dy: f64) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    for object in objects {
        translate_object(object, dx, dy);
    }
}

fn place_synthetic_project_on_canvas(
    synthetic: &mut Project,
    request: &QualityTestRequest,
    profile: &MachineProfile,
) {
    if let Some((x, y)) = material_center(request, profile)
        && let Some(bounds) = union_bounds(&synthetic.objects)
    {
        let center_x = bounds.min.x + bounds.width() * 0.5;
        let center_y = bounds.min.y + bounds.height() * 0.5;
        translate_project_objects(&mut synthetic.objects, x - center_x, y - center_y);
    }
}

fn append_synthetic_project_to_canvas(
    ctx: &ServiceContext,
    synthetic: Project,
    warnings: Vec<QualityTestWarning>,
) -> Result<CanvasMaterialTestResponse, QualityTestError> {
    let created_object_ids = synthetic
        .objects
        .iter()
        .map(|object| object.id)
        .collect::<Vec<_>>();
    let created_layer_ids = synthetic
        .layers
        .iter()
        .map(|layer| layer.id)
        .collect::<Vec<_>>();
    let (project, created) = crate::ops::project::append_generated_to_canvas(
        ctx,
        synthetic,
        "Material Test",
        |_, _| {},
    )?;
    if !created {
        ctx.emit_event(
            "project.quality_test.created",
            serde_json::json!({
                "project_id": project.metadata.project_id,
                "object_ids": created_object_ids,
                "layer_ids": created_layer_ids,
            }),
        );
    }
    Ok(CanvasMaterialTestResponse {
        project,
        warnings,
        created_object_ids,
        created_layer_ids,
    })
}

fn neutral_placement_project(synthetic: &Project) -> Project {
    let mut project = synthetic.clone();
    project.job_origin = AnchorPoint::TopLeft;
    project.user_origin = None;
    project.start_from = StartFromMode::AbsoluteCoords;
    // Neutral previews and exports have no relative placement target.
    if synthetic.start_from != StartFromMode::AbsoluteCoords
        && project.optimization.finish_position == beambench_core::FinishPosition::Origin
    {
        project.optimization.finish_position = beambench_core::FinishPosition::DontMove;
    }
    project
}

fn build_placed_transient_plan(
    synthetic: &Project,
    profile: &MachineProfile,
    request: &QualityTestRequest,
    apply_project_during_planning: bool,
) -> ServiceResult<ExecutionPlan> {
    let neutralize_project_placement =
        material_center(request, profile).is_some() || !apply_project_during_planning;
    let neutral_project;
    let plan_project = if neutralize_project_placement {
        neutral_project = neutral_placement_project(synthetic);
        &neutral_project
    } else {
        synthetic
    };
    let mut plan = build_transient_plan(plan_project, profile)?;
    if let Some((x, y)) = material_center(request, profile) {
        translate_plan_to_center(&mut plan, x, y);
    }
    Ok(plan)
}

fn build_live_quality_test_plan(
    synthetic: &Project,
    profile: &MachineProfile,
    ctx: &ServiceContext,
    request: &QualityTestRequest,
) -> ServiceResult<ExecutionPlan> {
    // Build once in physical machine space, then apply the live placement anchor.
    // Frame and Start must use this same positioned plan or bottom-left workspaces
    // and Current Position jobs can target different parts of the bed.
    if material_center(request, profile).is_some() {
        return build_placed_transient_plan(synthetic, profile, request, false);
    }
    let mut neutral = neutral_placement_project(synthetic);
    if synthetic.start_from != StartFromMode::AbsoluteCoords {
        neutral.optimization.finish_position = beambench_core::FinishPosition::DontMove;
    }
    let mut plan = build_transient_plan(&neutral, profile)?;
    apply_project_transforms(&mut plan, synthetic, ctx, profile)?;
    Ok(plan)
}

fn build_live_quality_test_frame_plan(
    synthetic: &Project,
    profile: &MachineProfile,
    ctx: &ServiceContext,
    request: &QualityTestRequest,
) -> ServiceResult<ExecutionPlan> {
    let placed_plan = build_live_quality_test_plan(synthetic, profile, ctx, request)?;
    // The laser is on only when the profile frames with it on, as for a job.
    let power = if profile.laser_on_when_framing {
        1.0
    } else {
        0.0
    };
    Ok(build_frame_plan(&placed_plan.bounds, power, 3000.0))
}

fn translate_plan_to_center(plan: &mut ExecutionPlan, x: f64, y: f64) {
    let bounds = calculate_work_bounds(&plan.segments);
    let center_x = bounds.min.x + bounds.width() * 0.5;
    let center_y = bounds.min.y + bounds.height() * 0.5;
    translate_plan(plan, x - center_x, y - center_y);
}

fn translate_plan(plan: &mut ExecutionPlan, dx: f64, dy: f64) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    for segment in plan.segments.iter_mut() {
        translate_segment(segment, dx, dy);
    }
    plan.bounds = calculate_work_bounds(&plan.segments);
}

fn translate_point(point: &mut Point2D, dx: f64, dy: f64) {
    point.x += dx;
    point.y += dy;
}

fn translate_segment(segment: &mut PlanSegment, dx: f64, dy: f64) {
    match segment {
        PlanSegment::Travel { start, end } => {
            translate_point(start, dx, dy);
            translate_point(end, dx, dy);
        }
        PlanSegment::GalvoPath { path, .. } => path.translate(dx, dy),
        PlanSegment::Vector { polyline, .. } => {
            for point in polyline.iter_mut() {
                translate_point(point, dx, dy);
            }
        }
        PlanSegment::Dot { points, .. } => {
            for point in points.iter_mut() {
                translate_point(point, dx, dy);
            }
        }
        PlanSegment::Raster {
            scanlines,
            scan_origin,
            outlines,
            scan_axis,
            ..
        } => {
            translate_point(scan_origin, dx, dy);
            for outline in outlines.iter_mut() {
                for point in outline.points.iter_mut() {
                    translate_point(point, dx, dy);
                }
            }
            match scan_axis {
                beambench_planner::ScanAxis::Horizontal => {
                    for scanline in scanlines.iter_mut() {
                        scanline.y_mm += dy;
                        for run in scanline.runs.iter_mut() {
                            run.start_x_mm += dx;
                            run.end_x_mm += dx;
                        }
                    }
                }
                beambench_planner::ScanAxis::Vertical => {
                    for scanline in scanlines.iter_mut() {
                        scanline.y_mm += dx;
                        for run in scanline.runs.iter_mut() {
                            run.start_x_mm += dy;
                            run.end_x_mm += dy;
                        }
                    }
                }
            }
        }
        PlanSegment::Frame { path, .. } => {
            for point in path.iter_mut() {
                translate_point(point, dx, dy);
            }
        }
        PlanSegment::OffsetFill { .. } => {
            unreachable!("OffsetFill placeholder segments must be expanded before placement")
        }
    }
}

/// A galvo test is placed when it is drawn, so one that does not fit the
/// field is known before planning, which would refuse it less clearly.
fn galvo_field_overflow(synthetic: &Project, profile: &MachineProfile) -> Option<QualityTestError> {
    profile.galvo.as_ref()?;
    bounds_exceeded_error(&union_bounds(&synthetic.objects)?, profile)
}

/// Capture at the UI command boundary, before queuing work or building geometry.
/// A stop, reconnect or change of profile invalidates the whole request.
pub struct QualityTestLaunch {
    pub(super) generation: u64,
    pub(super) epoch: u64,
    pub(super) profile: Option<MachineProfile>,
}

impl QualityTestLaunch {
    fn machine(ctx: &ServiceContext) -> Option<MachineProfile> {
        let mut profile = active_machine_profile(ctx).ok()?;
        // The dialog persists its last inputs on a timer. These do not change
        // the machine or the immutable request already being planned.
        profile.quality_test_settings = Default::default();
        Some(profile)
    }

    pub fn capture(ctx: &ServiceContext) -> Self {
        use std::sync::atomic::Ordering;
        Self {
            generation: ctx.emergency_stop_generation.load(Ordering::Acquire),
            epoch: ctx.session_epoch.load(Ordering::Acquire),
            profile: Self::machine(ctx),
        }
    }

    pub(crate) fn check(&self, ctx: &ServiceContext) -> ServiceResult<()> {
        use std::sync::atomic::Ordering;
        // Check Stop last, after any wait for the profile lock.
        if Self::machine(ctx) != self.profile
            || ctx.shutting_down.load(Ordering::Acquire)
            || ctx.session_epoch.load(Ordering::Acquire) != self.epoch
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != self.generation
        {
            return Err(ServiceError::invalid_state(
                "Test cancelled. Stop was pressed or the machine or profile changed.",
            ));
        }
        Ok(())
    }
}

/// The galvo boards whose tests run through the normal job path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GalvoBoard {
    Bsl,
    Jcz,
}

/// A galvo profile's test is laid out for the galvo field. Another kind of
/// machine must not run it.
fn refuse_galvo_profile_on_other_machine(ctx: &ServiceContext) -> Result<(), QualityTestError> {
    let galvo_profile = active_machine_profile(ctx).is_ok_and(|profile| profile.galvo.is_some());
    let emulated_galvo = matches!(
        ctx.session.lock().ok().as_deref(),
        Some(Some(MachineSessionHandle::Galvo(_)))
    );
    if galvo_profile && !emulated_galvo {
        return Err(QualityTestError::Refused {
            message: "Connect the galvo laser this machine profile is for, or choose the profile of the connected machine.".to_string(),
        });
    }
    Ok(())
}

fn connected_galvo_board(ctx: &ServiceContext) -> Option<GalvoBoard> {
    match ctx.session.lock().ok()?.as_ref()? {
        MachineSessionHandle::Bsl(_) => Some(GalvoBoard::Bsl),
        MachineSessionHandle::Jcz(_) => Some(GalvoBoard::Jcz),
        _ => None,
    }
}

fn refused(error: ServiceError) -> QualityTestError {
    QualityTestError::Refused {
        message: error.message,
    }
}

/// The generated test for a galvo laser: its plan, placed in the field, with
/// the project and profile it was built from.
fn build_galvo_test(
    ctx: &ServiceContext,
    request: &QualityTestRequest,
    board: GalvoBoard,
    launch: &QualityTestLaunch,
) -> Result<machine::JobSnapshot, QualityTestError> {
    if matches!(request, QualityTestRequest::Focus(_)) {
        return Err(QualityTestError::UnsupportedZBackend);
    }
    let profile = launch
        .profile
        .clone()
        .ok_or(QualityTestError::NoActiveMachineProfile)?;
    if profile.rotary_enabled {
        return Err(QualityTestError::Refused {
            message: "Turn off rotary mode before running or framing a galvo test.".into(),
        });
    }
    let matches = match (board, profile.galvo.as_ref()) {
        (GalvoBoard::Bsl, Some(_)) => profile.firmware_type.eq_ignore_ascii_case("bsl"),
        (GalvoBoard::Jcz, Some(settings)) => {
            // A first JCZ connection attaches settings to the existing profile.
            !profile.firmware_type.eq_ignore_ascii_case("bsl")
                && ctx.session.lock().is_ok_and(|guard| matches!(guard.as_ref(),
                    Some(MachineSessionHandle::Jcz(session)) if session.job_inputs().settings == *settings))
        }
        _ => false,
    };
    if !matches {
        return Err(QualityTestError::Refused {
            message: "Choose the machine profile of the connected galvo laser.".to_string(),
        });
    }
    let proj_ctx =
        snapshot_context(ctx, request, &profile).map_err(|e| QualityTestError::Internal {
            message: e.to_string(),
        })?;
    let (synthetic, _warnings) = build_synthetic_project(request, &proj_ctx, &profile);
    if union_bounds(&synthetic.objects).is_none() {
        return Err(no_geometry_error());
    }
    if let Some(error) = galvo_field_overflow(&synthetic, &profile) {
        return Err(error);
    }
    let plan = build_placed_transient_plan(&synthetic, &profile, request, false).map_err(|e| {
        QualityTestError::Internal {
            message: e.to_string(),
        }
    })?;
    if let Some(error) = bounds_exceeded_error(&calculate_work_bounds(&plan.segments), &profile) {
        return Err(error);
    }
    Ok((plan, synthetic, profile))
}

/// A generated test for a profile with no project open and nothing
/// connected, for tests of the controller output it leads to.
#[cfg(test)]
pub(crate) fn offline_galvo_test(
    request: &QualityTestRequest,
    profile: &MachineProfile,
) -> (ExecutionPlan, Project) {
    let proj_ctx = ProjectContext {
        workspace: profile_workspace(profile),
        job_origin: AnchorPoint::TopLeft,
        user_origin: None,
        start_from: StartFromMode::AbsoluteCoords,
        optimization: ProjectOptimization::default(),
        material_height_mm: None,
        seed_entry: internal_seed_for_request(request),
    };
    let (synthetic, _) = build_synthetic_project(request, &proj_ctx, profile);
    let plan = build_placed_transient_plan(&synthetic, profile, request, false).unwrap();
    (plan, synthetic)
}

/// Frame a generated test on the laser with its positioning light. Returns when
/// framing is stopped.
pub fn quality_test_bsl_frame(
    ctx: &ServiceContext,
    request: &QualityTestRequest,
    launch: QualityTestLaunch,
) -> Result<(), QualityTestError> {
    launch.check(ctx).map_err(refused)?;
    let (_, synthetic, _) = build_galvo_test(ctx, request, GalvoBoard::Bsl, &launch)?;
    planning::preview_bsl_frame_of(
        ctx,
        synthetic,
        planning::FrameShape::Box,
        launch.generation,
        Some(&launch),
        None,
        &[],
    )
    .map_err(refused)
}

/// Frame the union bounding box of a generated quality-test job through the active session.
/// Builds a transient frame plan, applies the synthetic project's transforms, and streams it.
pub fn quality_test_frame(
    ctx: &ServiceContext,
    request: &QualityTestRequest,
    launch: QualityTestLaunch,
) -> Result<JobProgress, QualityTestError> {
    launch.check(ctx).map_err(refused)?;
    match connected_galvo_board(ctx) {
        Some(GalvoBoard::Jcz) => {
            let (plan, _, _) = build_galvo_test(ctx, request, GalvoBoard::Jcz, &launch)?;
            return machine::start_jcz_frame_of_bounds(
                ctx,
                &calculate_work_bounds(&plan.segments),
                &launch,
            )
            .map_err(refused);
        }
        Some(GalvoBoard::Bsl) => {
            return Err(QualityTestError::Refused {
                message: "The laser frames a test with its positioning light.".to_string(),
            });
        }
        None => refuse_galvo_profile_on_other_machine(ctx)?,
    }
    machine::force_laser_fire_stop(ctx, "frame_start").map_err(refused)?;
    let mut job_lock = ctx
        .job
        .lock()
        .map_err(|_| QualityTestError::JobInProgress)?;
    if job_lock.is_some() {
        return Err(QualityTestError::JobInProgress);
    }
    machine::require_test_fire_released(ctx, "Release test fire before moving the laser")
        .map_err(refused)?;
    gate_focus_test(ctx, request, true)?;
    let profile = launch
        .profile
        .clone()
        .ok_or(QualityTestError::NoActiveMachineProfile)?;
    machine::enforce_custom_gcode_dialect_live_policy(&profile).map_err(refused)?;
    let proj_ctx =
        snapshot_context(ctx, request, &profile).map_err(|e| QualityTestError::Internal {
            message: e.to_string(),
        })?;
    if proj_ctx.start_from == StartFromMode::CurrentPosition {
        planning::sync_current_position(ctx).map_err(live_placement_error)?;
    }
    let (synthetic, _warnings) = build_synthetic_project(request, &proj_ctx, &profile);
    if union_bounds(&synthetic.objects).is_none() {
        return Err(no_geometry_error());
    }
    let frame_plan = build_live_quality_test_frame_plan(&synthetic, &profile, ctx, request)
        .map_err(live_placement_error)?;
    if let Some(error) = bounds_exceeded_error(&frame_plan.bounds, &profile) {
        return Err(error);
    }
    let mut gcode_config = quality_test_frame_gcode_config(&synthetic, &profile, request);
    if super::profiles::is_aliencell_usb(&profile) {
        if profile.laser_on_when_framing {
            return Err(refused(ServiceError::invalid_state(
                "Aliencell USB framing requires laser power off.",
            )));
        }
        gcode_config.gcode_prefix.clear();
        gcode_config.gcode_suffix.clear();
        gcode_config.gcode_sources.clear();
        gcode_config.frame_gcode_source_id = None;
    }
    machine::check_frame_output(profile.laser_on_when_framing, &mut gcode_config)
        .map_err(refused)?;
    stream_job(
        ctx,
        &mut job_lock,
        frame_plan,
        gcode_config,
        &synthetic,
        &launch,
        "job.frame.started",
    )
    .map_err(|e| QualityTestError::Internal {
        message: e.to_string(),
    })
}

/// Start a transient quality-test job through the active session. Builds the synthetic project,
/// runs it through the planner with row-major ordering, and streams the resulting plan.
pub fn quality_test_start(
    ctx: &ServiceContext,
    request: &QualityTestRequest,
    launch: QualityTestLaunch,
) -> Result<JobProgress, QualityTestError> {
    launch.check(ctx).map_err(refused)?;
    if let Some(board) = connected_galvo_board(ctx) {
        // A galvo test starts like any galvo job, with every check a job gets.
        let snapshot = build_galvo_test(ctx, request, board, &launch)?;
        return machine::start_prepared_job(ctx, snapshot, &launch).map_err(refused);
    }
    refuse_galvo_profile_on_other_machine(ctx)?;
    machine::force_laser_fire_stop(ctx, "job_start").map_err(refused)?;
    let mut job_lock = ctx
        .job
        .lock()
        .map_err(|_| QualityTestError::JobInProgress)?;
    if job_lock.is_some() {
        return Err(QualityTestError::JobInProgress);
    }
    machine::require_test_fire_released(ctx, "Release Test Fire before starting a job.")
        .map_err(refused)?;
    gate_focus_test(ctx, request, true)?;
    let profile = launch
        .profile
        .clone()
        .ok_or(QualityTestError::NoActiveMachineProfile)?;
    machine::enforce_custom_gcode_dialect_live_policy(&profile).map_err(refused)?;
    let proj_ctx =
        snapshot_context(ctx, request, &profile).map_err(|e| QualityTestError::Internal {
            message: e.to_string(),
        })?;
    if proj_ctx.start_from == StartFromMode::CurrentPosition {
        planning::sync_current_position(ctx).map_err(live_placement_error)?;
    }
    let (synthetic, _warnings) = build_synthetic_project(request, &proj_ctx, &profile);
    if union_bounds(&synthetic.objects).is_none() {
        return Err(no_geometry_error());
    }
    let plan = build_live_quality_test_plan(&synthetic, &profile, ctx, request)
        .map_err(live_placement_error)?;
    if let Some(error) = bounds_exceeded_error(&plan.bounds, &profile) {
        return Err(error);
    }
    let gcode_config = quality_test_gcode_config(&synthetic, &profile, request);
    stream_job(
        ctx,
        &mut job_lock,
        plan,
        gcode_config,
        &synthetic,
        &launch,
        "job.started",
    )
    .map_err(|e| QualityTestError::Internal {
        message: e.to_string(),
    })
}

/// Shared helper that hands a plan to the active session and registers it as the current job.
/// Mirrors the controller dispatch in `machine::start_job`.
fn stream_job(
    ctx: &ServiceContext,
    job_slot: &mut Option<ActiveJobHandle>,
    mut plan: ExecutionPlan,
    mut gcode_config: GcodeConfig,
    project: &Project,
    launch: &QualityTestLaunch,
    event_name: &str,
) -> ServiceResult<JobProgress> {
    if job_slot.is_some() {
        return Err(ServiceError::conflict(
            "A job is already active. Cancel or wait for it to finish.",
        ));
    }
    let profile = launch
        .profile
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("No active machine profile selected"))?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Material, focus, and interval test jobs are not available while rotary mode is active",
        ));
    }
    let mut session_lock = ctx
        .session
        .lock()
        .map_err(|e| ServiceError::internal(format!("Failed to lock session: {e}")))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let action = if event_name == "job.frame.started" {
        "Quality-test frame"
    } else {
        "Quality-test start"
    };
    launch.check(ctx)?;
    machine::require_idle_ready_for_motion(session, action)?;
    machine::bind_live_gcode(&mut gcode_config, profile, session)?;
    let job = match session {
        MachineSessionHandle::Bsl(_) | MachineSessionHandle::Jcz(_) => {
            // Galvo tests start through `machine::start_prepared_job`.
            return Err(ServiceError::invalid_state(
                "This test starts as a galvo job.",
            ));
        }
        MachineSessionHandle::Grbl(session) => {
            let mut job = JobController::prepare(&plan, &gcode_config)
                .map_err(|e| ServiceError::machine(format!("Job prepare failed: {e}")))?;
            let separate_status_queries = session.separate_status_queries(profile);
            launch.check(ctx)?;
            job.start_with_status_query_separation(session, separate_status_queries)
                .map_err(|e| ServiceError::machine(format!("Job start failed: {e}")))?;
            ActiveJobHandle::Grbl(job)
        }
        MachineSessionHandle::Marlin(session) => {
            let driver = session.driver();
            let commands = machine::acknowledged_gcode_commands_for_profile(
                driver,
                &plan,
                gcode_config,
                profile,
            )
            .map_err(ServiceError::machine)?;
            launch.check(ctx)?;
            ActiveJobHandle::Marlin(
                MarlinRuntimeJob::start_with_duration(
                    commands,
                    session,
                    Some(plan.estimated_duration_secs),
                )
                .map_err(|error| {
                    ServiceError::machine(format!("{driver:?} job start failed: {error}"))
                })?,
            )
        }
        MachineSessionHandle::Smoothieware(session) => {
            let commands = machine::smoothieware_gcode_commands(session, &plan, gcode_config)
                .map_err(ServiceError::machine)?;
            launch.check(ctx)?;
            ActiveJobHandle::Smoothieware(
                SmoothiewareRuntimeJob::start_with_duration(
                    commands,
                    session,
                    Some(plan.estimated_duration_secs),
                )
                .map_err(|error| {
                    ServiceError::machine(format!("Smoothieware job start failed: {error}"))
                })?,
            )
        }
        MachineSessionHandle::Ruida(session) => {
            if event_name == "job.frame.started" {
                for segment in &mut plan.segments {
                    match segment {
                        PlanSegment::GalvoPath { power_percent, .. }
                        | PlanSegment::Vector { power_percent, .. }
                        | PlanSegment::Dot { power_percent, .. }
                        | PlanSegment::Frame { power_percent, .. } => *power_percent = 0.0,
                        PlanSegment::Raster {
                            power_max_percent,
                            power_min_percent,
                            ..
                        } => {
                            *power_max_percent = 0.0;
                            *power_min_percent = 0.0;
                        }
                        PlanSegment::Travel { .. } | PlanSegment::OffsetFill { .. } => {}
                    }
                }
            }
            let compiled = machine::compile_ruida_execution_plan(&plan, project, profile)
                .map_err(ServiceError::machine)?;
            launch.check(ctx)?;
            ActiveJobHandle::Ruida(
                session
                    .start_job(&compiled, event_name == "job.frame.started")
                    .map_err(|error| {
                        ServiceError::machine(format!("Ruida quality-test start failed: {error}"))
                    })?,
            )
        }
        MachineSessionHandle::Lihuiyu(session) => {
            if event_name == "job.frame.started" {
                for segment in &mut plan.segments {
                    match segment {
                        PlanSegment::GalvoPath { power_percent, .. }
                        | PlanSegment::Vector { power_percent, .. }
                        | PlanSegment::Dot { power_percent, .. }
                        | PlanSegment::Frame { power_percent, .. } => *power_percent = 0.0,
                        PlanSegment::Raster {
                            power_max_percent,
                            power_min_percent,
                            ..
                        } => {
                            *power_max_percent = 0.0;
                            *power_min_percent = 0.0;
                        }
                        PlanSegment::Travel { .. } | PlanSegment::OffsetFill { .. } => {}
                    }
                }
            }
            let compiled = machine::compile_lihuiyu_execution_plan(&plan, project, profile)
                .map_err(ServiceError::machine)?;
            launch.check(ctx)?;
            ActiveJobHandle::Lihuiyu(
                session
                    .start_job(&compiled, event_name == "job.frame.started")
                    .map_err(|error| {
                        ServiceError::machine(format!("Lihuiyu quality-test start failed: {error}"))
                    })?,
            )
        }
        MachineSessionHandle::XToolD1(_) => {
            return Err(ServiceError::invalid_state(
                "Run xTool D1 test patterns as a normal Current Position job after a laser-off Frame",
            ));
        }
        MachineSessionHandle::XToolM1(session) => {
            if event_name == "job.frame.started" {
                return Err(ServiceError::invalid_state(
                    "Quality-test framing is not yet available for the xTool M1 Experimental adapter",
                ));
            }
            let material_thickness_mm = project.material_height_mm.ok_or_else(|| {
                ServiceError::invalid_state(
                    "Set Material Thickness before sending a quality-test job to the xTool M1",
                )
            })?;
            let compiled = compile_m1_job(
                &plan,
                &gcode_config,
                M1CompileConfig {
                    material_thickness_mm,
                    ..M1CompileConfig::default()
                },
            )
            .map_err(|error| {
                ServiceError::machine(format!("xTool M1 quality-test prepare failed: {error}"))
            })?;
            launch.check(ctx)?;
            ActiveJobHandle::XToolM1(
                XToolM1RuntimeJob::start(&compiled, session, Some(plan.estimated_duration_secs))
                    .map_err(|error| {
                        ServiceError::machine(format!(
                            "xTool M1 quality-test upload failed: {error}"
                        ))
                    })?,
            )
        }
        MachineSessionHandle::XToolV2(session) => {
            let material_thickness_mm =
                resolve_v2_material_thickness_mm(session.model(), project.material_height_mm)
                    .map_err(ServiceError::invalid_state)?;
            if event_name == "job.frame.started" {
                let frame = prepare_v2_frame_for_profile(
                    &plan,
                    profile,
                    session.model(),
                    material_thickness_mm,
                )
                .map_err(ServiceError::machine)?;
                launch.check(ctx)?;
                ActiveJobHandle::XToolV2(XToolV2RuntimeJob::start_frame(&frame, session).map_err(
                    |error| {
                        ServiceError::machine(format!(
                            "xTool V2 quality-test frame upload failed: {error}"
                        ))
                    },
                )?)
            } else {
                let (mut compiled, is_engraving) = prepare_v2_upload(
                    &plan,
                    profile,
                    session.model(),
                    material_thickness_mm,
                    Some(&project.layers),
                    || launch.check(ctx).is_err(),
                )
                .map_err(ServiceError::machine)?;
                launch.check(ctx)?;
                ActiveJobHandle::XToolV2(
                    XToolV2RuntimeJob::start_prepared(
                        &mut compiled,
                        is_engraving,
                        session,
                        Some(plan.estimated_duration_secs),
                    )
                    .map_err(|error| {
                        ServiceError::machine(format!(
                            "xTool V2 quality-test upload failed: {error}"
                        ))
                    })?,
                )
            }
        }
        MachineSessionHandle::AliencellWifi(session) => {
            let module = session
                .refresh_idle_module()
                .map_err(ServiceError::machine)?;
            if event_name == "job.frame.started" {
                let frame = compile_aliencell_frame(
                    &plan,
                    profile,
                    9000.0_f64.min(profile.max_speed_mm_min.max(1.0)),
                    &module,
                )
                .map_err(ServiceError::machine)?;
                launch.check(ctx)?;
                ActiveJobHandle::AliencellWifi(
                    AliencellRuntimeJob::start_frame(&frame, session).map_err(|error| {
                        ServiceError::machine(format!(
                            "Aliencell Wi-Fi quality-test frame upload failed: {error}"
                        ))
                    })?,
                )
            } else {
                output::require_planar_output(&plan, &project.layers, "Aliencell")
                    .map_err(ServiceError::invalid_state)?;
                let gcode_config =
                    super::output::build_gcode_config(&project.optimization, profile);
                let compiled = compile_aliencell_job(&plan, &gcode_config, profile, &module)
                    .map_err(ServiceError::machine)?;
                launch.check(ctx)?;
                ActiveJobHandle::AliencellWifi(
                    AliencellRuntimeJob::start_job(
                        &compiled,
                        session,
                        Some(plan.estimated_duration_secs),
                    )
                    .map_err(|error| {
                        ServiceError::machine(format!(
                            "Aliencell Wi-Fi quality-test upload failed: {error}"
                        ))
                    })?,
                )
            }
        }
        MachineSessionHandle::Dsp(session) => ActiveJobHandle::Dsp(session.start_job(&plan)),
        MachineSessionHandle::Galvo(session) => ActiveJobHandle::Galvo(session.start_job(&plan)),
    };
    let progress = job.progress();
    *job_slot = Some(job);
    ctx.emit_event(
        event_name,
        serde_json::to_value(&progress).unwrap_or_default(),
    );
    Ok(progress)
}

fn gate_focus_test(
    ctx: &ServiceContext,
    request: &QualityTestRequest,
    require_grbl_session: bool,
) -> Result<(), QualityTestError> {
    if matches!(request, QualityTestRequest::G3Focus(_)) {
        return Err(QualityTestError::Refused {
            message: "Connect the G3 before running a focus test.".into(),
        });
    }
    if let QualityTestRequest::Focus(focus) = request {
        let profile =
            active_machine_profile(ctx).map_err(|_| QualityTestError::NoActiveMachineProfile)?;
        if !profile.supports_z_moves {
            return Err(QualityTestError::ZSupportRequired);
        }
        if require_grbl_session {
            let session_lock = ctx.session.lock().map_err(|_| QualityTestError::Internal {
                message: "Failed to lock session".to_string(),
            })?;
            if matches!(
                session_lock.as_ref(),
                Some(
                    MachineSessionHandle::Ruida(_)
                        | MachineSessionHandle::Dsp(_)
                        | MachineSessionHandle::Galvo(_)
                )
            ) {
                return Err(QualityTestError::UnsupportedZBackend);
            }
        }
        if focus.mode == FocusTestZMode::AbsoluteWorkCoord {
            let proj_ctx = snapshot_context(ctx, request, &profile)
                .map_err(|_| QualityTestError::MaterialHeightRequired)?;
            if proj_ctx.material_height_mm.is_none() {
                return Err(QualityTestError::MaterialHeightRequired);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ServiceErrorCode;
    use beambench_common::machine::{MachineRunState, SessionState};
    use beambench_core::AppSettings;
    use beambench_grbl::GrblSession;
    use beambench_serial::MockSerialTransport;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_seed() -> CutEntry {
        let mut e = CutEntry::new(OperationType::Line);
        e.speed_mm_min = 1500.0;
        e.power_percent = 60.0;
        e
    }

    fn settings_with_active_profile(profile: MachineProfile) -> AppSettings {
        let mut settings = AppSettings::default();
        settings.active_profile_id = Some(profile.id);
        settings.machine_profiles.push(profile);
        settings
    }

    fn temp_gcode_path(name: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!("{name}-{nonce}.gcode"))
    }

    fn assert_bounds_center(bounds: Bounds, x: f64, y: f64) {
        let center_x = bounds.min.x + bounds.width() * 0.5;
        let center_y = bounds.min.y + bounds.height() * 0.5;
        assert!(
            (center_x - x).abs() < 0.001,
            "center x {center_x} should equal {x}"
        );
        assert!(
            (center_y - y).abs() < 0.001,
            "center y {center_y} should equal {y}"
        );
    }

    #[test]
    fn g3_focus_test_requires_the_selected_lift_and_a_resolvable_step() {
        let mut p = galvo_profile();
        let mut s = G3FocusTest {
            profile_id: p.id,
            step_mm: 0.1,
            speed_mm_min: 30000.,
            power_percent: 25.,
            galvo: GalvoEntrySettings {
                source_id: Some("fiber".into()),
                ..Default::default()
            },
        };
        assert!(validate_g3_test(&s, &p).is_err());
        p.firmware_type = "bsl".into();
        let g = p.galvo.as_mut().unwrap();
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = Some(-3200);
        // 2.4 mm of motion at 0.5 mm/s and eight starts, including the return.
        assert!((focus_test_lift_seconds(&p, 0.2).unwrap() - 12.8).abs() < 1e-6);
        assert!(validate_g3_test(&s, &p).is_ok());
        s.power_percent = 1.;
        assert!(validate_g3_test(&s, &p).is_err());
        s.power_percent = 25.;
        p.rotary_enabled = true;
        assert!(validate_g3_test(&s, &p).is_err());
        p.rotary_enabled = false;
        p.galvo.as_mut().unwrap().g3_lift_half_mm_pulses = Some(-1000);
        assert!(validate_g3_test(&s, &p).is_err());
        s.step_mm = 0.5;
        assert!(validate_g3_test(&s, &p).is_ok());
        s.profile_id = MachineProfile::default().id;
        assert!(validate_g3_test(&s, &p).is_err());
        s.profile_id = p.id;
        s.step_mm = 5.;
        assert!(validate_g3_test(&s, &p).is_err());
    }

    fn galvo_profile() -> MachineProfile {
        let fiber = GalvoSource {
            id: "fiber".to_owned(),
            frequency_khz_min: 20.0,
            frequency_khz_max: 100.0,
            pulse_widths_ns: vec![100, 200, 350],
            ..GalvoSource::default()
        };
        let diode = GalvoSource {
            id: "diode".to_owned(),
            kind: beambench_core::galvo::GalvoSourceKind::Diode,
            ..GalvoSource::default()
        };
        MachineProfile {
            bed_width_mm: 110.0,
            bed_height_mm: 110.0,
            galvo: Some(GalvoProfileSettings {
                field_width_mm: 110.0,
                field_height_mm: 110.0,
                sources: vec![fiber, diode],
                ..GalvoProfileSettings::default()
            }),
            ..MachineProfile::default()
        }
    }

    fn galvo_material_settings(
        x: MaterialTestAxisParam,
        min: f64,
        max: f64,
        count: u32,
    ) -> MaterialTestSettings {
        let mut settings = MaterialTestSettings::default();
        settings.x_axis = MaterialTestAxis {
            param: x,
            count,
            min,
            max,
        };
        settings.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Power,
            count: 1,
            min: 30.0,
            max: 30.0,
        };
        settings
    }

    fn sample_galvo_values(layers: &[Layer]) -> Vec<(Option<f64>, Option<u32>)> {
        let mut cells: Vec<_> = layers
            .iter()
            .filter(|layer| layer.name.starts_with(SAMPLES_LAYER_PREFIX))
            .collect();
        cells.sort_by(|a, b| a.name.cmp(&b.name));
        cells
            .iter()
            .map(|layer| {
                let galvo = layer.entries[0].galvo.clone().unwrap_or_default();
                (galvo.frequency_khz, galvo.pulse_width_ns)
            })
            .collect()
    }

    #[test]
    fn fine_material_intervals_survive_galvo_planning_only() {
        let profile = galvo_profile();
        let mut settings =
            galvo_material_settings(MaterialTestAxisParam::Interval, 0.003, 0.0039, 2);
        settings.enable_border = false;
        settings.sample_entry.operation = OperationType::Fill;
        let intervals = |galvo: Option<&GalvoProfileSettings>| {
            let (layers, _, _) = generate_material_test(&settings, galvo);
            layers
                .iter()
                .map(|l| {
                    let rs = l.entries[0].raster_settings.as_ref().unwrap();
                    (rs.line_interval_mm, rs.dpi)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            intervals(profile.galvo.as_ref()),
            vec![(0.003, 8467), (0.0039, 6513)]
        );
        assert_eq!(intervals(None), vec![(0.01, 2540); 2]);
    }

    #[test]
    fn unsupported_ranges_and_fixed_width_axes_are_refused() {
        let mut profile = galvo_profile();
        let g = profile.galvo.as_mut().unwrap();
        let frequency = galvo_material_settings(MaterialTestAxisParam::Frequency, 10., 200., 3);
        assert!(validate_material_axes(&frequency, Some(g)).is_err());
        let width = galvo_material_settings(MaterialTestAxisParam::PulseWidth, 100., 350., 3);
        assert!(validate_material_axes(&width, Some(g)).is_ok());
        g.sources[0].pulse_widths_ns = vec![100];
        assert!(validate_material_axes(&width, Some(g)).is_err());
    }

    #[test]
    fn frequency_side_keeps_each_square_inside_the_source_range() {
        let profile = galvo_profile();
        let settings = galvo_material_settings(MaterialTestAxisParam::Frequency, 10.0, 200.0, 3);
        let (layers, _, labels) = generate_material_test(&settings, profile.galvo.as_ref());
        let frequencies: Vec<_> = sample_galvo_values(&layers).iter().map(|v| v.0).collect();
        assert_eq!(frequencies, vec![Some(20.0), Some(100.0), Some(100.0)]);
        let text: Vec<String> = labels
            .iter()
            .filter_map(|label| match &label.data {
                ObjectData::Text { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect();
        assert!(text.contains(&"F20".to_owned()), "{text:?}");
        assert!(
            text.iter().any(|label| label.contains("Frequency")),
            "{text:?}"
        );
    }

    #[test]
    fn mopa_width_axis_uses_typed_endpoints_and_distinct_whole_ns() {
        use beambench_core::galvo::{BslImportRecord, BslPenPulseDefaults};
        let mut profile = galvo_profile();
        let g = profile.galvo.as_mut().unwrap();
        g.g3_import = Some(BslImportRecord {
            schema_version: 1,
            imported_at: String::new(),
            provenance: vec![],
            unresolved: vec![],
        });
        g.sources[0].g3_laser_mode = Some(3);
        g.sources[0].g3_pen_pulses = Some(BslPenPulseDefaults {
            pulse_width_us: 1.0,
            mopa_width_ns: 100,
        });
        let mut settings = galvo_material_settings(MaterialTestAxisParam::PulseWidth, 17., 19., 9);
        validate_material_axes(&settings, Some(g)).unwrap();
        let (layers, _, _) = generate_material_test(&settings, Some(g));
        let widths: Vec<_> = sample_galvo_values(&layers).iter().map(|v| v.1).collect();
        assert_eq!(widths, vec![Some(17), Some(18), Some(19)]);
        for bad in [0., 1.5, 65536.] {
            settings.x_axis.min = bad;
            assert!(validate_material_axes(&settings, Some(g)).is_err());
        }
    }

    #[test]
    fn mopa_color_frequency_x_pulse_width_grid_populates_galvo_labels_and_safe_order() {
        use beambench_core::galvo::{BslImportRecord, BslPenPulseDefaults};
        use beambench_core::{DisplayUnit, SpeedTimeUnit};

        // 1. Continuous numeric MOPA (G3 mode 3): Frequency x Q-Pulse grid
        let mut profile = galvo_profile();
        profile.firmware_type = "bsl".into();
        let g = profile.galvo.as_mut().unwrap();
        g.g3_import = Some(BslImportRecord {
            schema_version: 1,
            imported_at: String::new(),
            provenance: vec![],
            unresolved: vec![],
        });
        g.sources[0].frequency_khz_min = 20.0;
        g.sources[0].frequency_khz_max = 4000.0;
        g.sources[0].default_frequency_khz = 100.0;
        g.sources[0].pulse_widths_ns = vec![10, 50, 100, 200];
        g.sources[0].g3_laser_mode = Some(3);
        g.sources[0].g3_pen_pulses = Some(BslPenPulseDefaults {
            pulse_width_us: 1.0,
            mopa_width_ns: 10,
        });

        let mut settings = MaterialTestSettings::default();
        settings.label_units = Some((DisplayUnit::Mm, SpeedTimeUnit::Seconds));
        settings.x_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Frequency,
            count: 3,
            min: 200.0,
            max: 1000.0,
        };
        settings.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::PulseWidth,
            count: 3,
            min: 4.0,
            max: 200.0,
        };
        settings.cell_w_mm = 5.0;
        settings.cell_h_mm = 5.0;
        settings.cell_spacing_mm = 2.0;
        settings.sample_entry.speed_mm_min = 60_000.0;
        settings.sample_entry.power_percent = 50.0;
        settings.sample_entry.galvo = Some(GalvoEntrySettings {
            source_id: Some("fiber".into()),
            frequency_khz: Some(100.0),
            pulse_width_ns: Some(10),
            ..Default::default()
        });

        validate_material_axes(&settings, profile.galvo.as_ref()).expect("valid MOPA color grid");
        let (layers, _, labels) = generate_material_test(&settings, profile.galvo.as_ref());
        let sample_layers: Vec<_> = layers
            .iter()
            .filter(|l| l.name.starts_with(SAMPLES_LAYER_PREFIX))
            .collect();
        assert_eq!(sample_layers.len(), 9);

        // Safe-first order: shortest pulse width (4 -> 102 -> 200 ns) and highest frequency
        // (1000 -> 600 -> 200 kHz) within each pulse width.
        let execution_order: Vec<(f64, u32)> = sample_layers
            .iter()
            .map(|l| {
                let galvo = l.entries[0].galvo.as_ref().expect("galvo entry");
                assert_eq!(galvo.source_id.as_deref(), Some("fiber"));
                (galvo.frequency_khz.unwrap(), galvo.pulse_width_ns.unwrap())
            })
            .collect();
        assert_eq!(
            execution_order,
            vec![
                (1000.0, 4),
                (600.0, 4),
                (200.0, 4),
                (1000.0, 102),
                (600.0, 102),
                (200.0, 102),
                (1000.0, 200),
                (600.0, 200),
                (200.0, 200),
            ]
        );

        let label_texts: Vec<String> = labels
            .iter()
            .filter_map(|label| match &label.data {
                ObjectData::Text { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect();
        assert!(
            label_texts.contains(&"X F kHz / Y W ns".to_owned()),
            "{label_texts:?}"
        );
        for expected in ["F200", "F600", "F1000", "W4", "W102", "W200"] {
            assert!(
                label_texts.contains(&expected.to_owned()),
                "missing tick label {expected} in {label_texts:?}"
            );
        }

        // End-to-end preview + galvo lowering succeeds cleanly.
        let req = QualityTestRequest::Material(settings.clone());
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile.clone()));
        let preview = quality_test_preview(&ctx, &req).expect("MOPA color preview");
        assert_eq!(preview.cell_layer_ids.len(), 9);
        assert_eq!(preview.cell_columns, 3);

        // Visual cell grid order remains row-major (r0c0..r2c2) despite safe-first execution order.
        let visual_order: Vec<(f64, u32)> = preview
            .cell_layer_ids
            .iter()
            .map(|id| {
                let layer = preview.layers.iter().find(|l| l.id == *id).unwrap();
                let galvo = layer.entries[0].galvo.as_ref().unwrap();
                (galvo.frequency_khz.unwrap(), galvo.pulse_width_ns.unwrap())
            })
            .collect();
        assert_eq!(visual_order[0], (200.0, 4));
        assert_eq!(visual_order[2], (1000.0, 4));
        assert_eq!(visual_order[8], (1000.0, 200));

        let (plan, synthetic) = offline_galvo_test(&req, &profile);
        beambench_planner::lower_plan_to_galvo(
            &plan,
            &synthetic.layers,
            profile.galvo.as_ref().unwrap(),
        )
        .expect("MOPA color grid must lower to galvo program");

        // 2. Discrete JCZ MOPA: Frequency x Q-Pulse grid
        let mut jcz = galvo_profile();
        jcz.firmware_type = "jcz".into();
        jcz.galvo.as_mut().unwrap().sources[0].frequency_khz_max = 1000.0;
        jcz.galvo.as_mut().unwrap().sources[0].pulse_widths_ns =
            beambench_galvo::jcz::MOPA_PULSE_WIDTHS_NS.to_vec();
        settings.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::PulseWidth,
            count: 3,
            min: 4.0,
            max: 200.0,
        };
        settings.sample_entry.galvo.as_mut().unwrap().pulse_width_ns = Some(4);
        let jcz_req = QualityTestRequest::Material(settings);
        let (jcz_plan, jcz_synthetic) = offline_galvo_test(&jcz_req, &jcz);
        beambench_planner::lower_plan_to_galvo(
            &jcz_plan,
            &jcz_synthetic.layers,
            jcz.galvo.as_ref().unwrap(),
        )
        .expect("JCZ MOPA color grid must lower to galvo program");
    }

    #[test]
    fn galvo_frequency_x_speed_grid_populates_galvo_labels_and_safe_order() {
        use beambench_core::{DisplayUnit, SpeedTimeUnit};

        let profile = galvo_profile();
        let mut settings = MaterialTestSettings::default();
        settings.label_units = Some((DisplayUnit::Mm, SpeedTimeUnit::Seconds));
        settings.x_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Frequency,
            count: 3,
            min: 20.0,
            max: 100.0,
        };
        settings.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Speed,
            count: 2,
            min: 30_000.0,
            max: 120_000.0,
        };
        settings.sample_entry.power_percent = 50.0;
        settings.sample_entry.galvo = Some(GalvoEntrySettings {
            source_id: Some("fiber".into()),
            ..Default::default()
        });

        validate_material_axes(&settings, profile.galvo.as_ref()).expect("valid freq x speed");
        let (layers, _, labels) = generate_material_test(&settings, profile.galvo.as_ref());
        let order: Vec<(f64, f64)> = layers
            .iter()
            .filter(|l| l.name.starts_with(SAMPLES_LAYER_PREFIX))
            .map(|l| {
                (
                    l.entries[0].speed_mm_min,
                    l.entries[0].galvo.as_ref().unwrap().frequency_khz.unwrap(),
                )
            })
            .collect();
        // Fastest speed first (120_000 mm/min = 2000 mm/s), highest frequency first within row.
        assert_eq!(
            order,
            vec![
                (120_000.0, 100.0),
                (120_000.0, 60.0),
                (120_000.0, 20.0),
                (30_000.0, 100.0),
                (30_000.0, 60.0),
                (30_000.0, 20.0),
            ]
        );
        let label_texts: Vec<String> = labels
            .iter()
            .filter_map(|label| match &label.data {
                ObjectData::Text { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect();
        assert!(
            label_texts.contains(&"X F kHz / Y S mm/s".to_owned()),
            "{label_texts:?}"
        );
        for expected in ["F20", "F60", "F100", "S500", "S2000"] {
            assert!(
                label_texts.contains(&expected.to_owned()),
                "missing tick label {expected} in {label_texts:?}"
            );
        }
    }

    #[test]
    fn validate_material_axes_rejects_galvo_axes_on_non_galvo_and_fixed_pulse_sources() {
        let gantry = MachineProfile::default();
        let gantry_ctx = ServiceContext::with_settings(settings_with_active_profile(gantry));
        for param in [
            MaterialTestAxisParam::Frequency,
            MaterialTestAxisParam::PulseWidth,
        ] {
            let settings = galvo_material_settings(param, 20.0, 100.0, 3);
            assert!(validate_material_axes(&settings, None).is_err());
            assert!(
                quality_test_preview(&gantry_ctx, &QualityTestRequest::Material(settings)).is_err()
            );
        }

        // Galvo profile with a fixed-pulse fiber source (empty list or single width) rejects PulseWidth.
        let mut fixed_galvo = galvo_profile();
        fixed_galvo.galvo.as_mut().unwrap().sources[0]
            .pulse_widths_ns
            .clear();
        let fixed_ctx =
            ServiceContext::with_settings(settings_with_active_profile(fixed_galvo.clone()));
        let width_settings =
            galvo_material_settings(MaterialTestAxisParam::PulseWidth, 100.0, 200.0, 2);
        assert!(validate_material_axes(&width_settings, fixed_galvo.galvo.as_ref()).is_err());
        assert!(
            quality_test_preview(&fixed_ctx, &QualityTestRequest::Material(width_settings))
                .is_err()
        );
    }

    #[test]
    fn validate_material_axes_rejects_mopa_pulse_width_exceeding_max_frequency_period() {
        use beambench_core::galvo::{BslImportRecord, BslPenPulseDefaults};

        let mut profile = galvo_profile();
        let g = profile.galvo.as_mut().unwrap();
        g.g3_import = Some(BslImportRecord {
            schema_version: 1,
            imported_at: String::new(),
            provenance: vec![],
            unresolved: vec![],
        });
        g.sources[0].frequency_khz_min = 20.0;
        g.sources[0].frequency_khz_max = 4000.0;
        g.sources[0].default_frequency_khz = 100.0;
        g.sources[0].pulse_widths_ns = vec![10, 100, 200];
        g.sources[0].g3_laser_mode = Some(3);
        g.sources[0].g3_pen_pulses = Some(BslPenPulseDefaults {
            pulse_width_us: 0.2,
            mopa_width_ns: 10,
        });

        // Frequency 200..4000 kHz with Q-Pulse 10..500 ns violates period (250 ns) at 4000 kHz.
        let mut settings = MaterialTestSettings::default();
        settings.x_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Frequency,
            count: 3,
            min: 200.0,
            max: 4000.0,
        };
        settings.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::PulseWidth,
            count: 3,
            min: 10.0,
            max: 500.0,
        };
        assert!(validate_material_axes(&settings, Some(g)).is_err());

        // Capping Q-Pulse to 249 ns fits cleanly at 4000 kHz.
        settings.y_axis.max = 249.0;
        assert!(validate_material_axes(&settings, Some(g)).is_ok());

        // Frequency sweep with fixed pulse width exceeding the highest swept frequency period fails closed.
        let mut fixed_width = MaterialTestSettings::default();
        fixed_width.x_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Frequency,
            count: 3,
            min: 200.0,
            max: 4000.0,
        };
        fixed_width.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Speed,
            count: 2,
            min: 30_000.0,
            max: 120_000.0,
        };
        fixed_width.sample_entry.galvo = Some(GalvoEntrySettings {
            source_id: Some("fiber".into()),
            pulse_width_ns: Some(500),
            ..Default::default()
        });
        assert!(validate_material_axes(&fixed_width, Some(g)).is_err());
    }

    #[test]
    fn pulse_width_side_uses_only_widths_the_source_has() {
        let profile = galvo_profile();
        let settings = galvo_material_settings(MaterialTestAxisParam::PulseWidth, 100.0, 350.0, 4);
        let (layers, _, _) = generate_material_test(&settings, profile.galvo.as_ref());
        let widths: Vec<_> = sample_galvo_values(&layers).iter().map(|v| v.1).collect();
        assert_eq!(widths, vec![Some(100), Some(200), Some(350)]);
    }

    #[test]
    fn galvo_sides_become_speed_on_a_gantry_machine() {
        let settings = galvo_material_settings(MaterialTestAxisParam::Frequency, 20.0, 60.0, 3);
        let (layers, _, _) = generate_material_test(&settings, None);
        let samples: Vec<_> = layers
            .iter()
            .filter(|layer| layer.name.starts_with(SAMPLES_LAYER_PREFIX))
            .collect();
        assert_eq!(samples.len(), 3);
        assert!(layers.iter().all(|layer| layer.entries[0].galvo.is_none()));
        // The kHz range is not reused as speeds: every square keeps the test's speed.
        let speed = settings.sample_entry.speed_mm_min;
        assert!(samples.iter().all(|l| l.entries[0].speed_mm_min == speed));
    }

    #[test]
    fn pulse_width_side_becomes_speed_when_the_source_has_one_width() {
        let profile = galvo_profile();
        let mut settings =
            galvo_material_settings(MaterialTestAxisParam::PulseWidth, 100.0, 300.0, 2);
        settings.sample_entry.galvo = Some(GalvoEntrySettings {
            source_id: Some("diode".to_owned()),
            ..GalvoEntrySettings::default()
        });
        let (layers, _, _) = generate_material_test(&settings, profile.galvo.as_ref());
        let values = sample_galvo_values(&layers);
        assert_eq!(values, vec![(None, None), (None, None)]);
        assert!(layers.iter().all(|layer| {
            layer.entries[0]
                .galvo
                .as_ref()
                .and_then(|g| g.source_id.as_deref())
                == Some("diode")
        }));
    }

    #[test]
    fn galvo_test_is_centered_in_the_field_in_absolute_coordinates() {
        let profile = galvo_profile();
        let mut settings = galvo_material_settings(MaterialTestAxisParam::Frequency, 20.0, 60.0, 3);
        settings.sample_entry.galvo = Some(GalvoEntrySettings {
            source_id: Some("fiber".to_owned()),
            frequency_khz: Some(45.0),
            pulse_width_ns: Some(200),
            ..GalvoEntrySettings::default()
        });
        let request = QualityTestRequest::Material(settings);
        let proj_ctx = ProjectContext {
            workspace: Workspace {
                bed_width_mm: 400.0,
                bed_height_mm: 400.0,
                origin: profile.origin,
            },
            job_origin: AnchorPoint::Center,
            user_origin: Some((5.0, 5.0)),
            start_from: StartFromMode::CurrentPosition,
            optimization: ProjectOptimization::default(),
            material_height_mm: None,
            seed_entry: internal_seed_for_request(&request),
        };
        let (synthetic, warnings) = build_synthetic_project(&request, &proj_ctx, &profile);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(synthetic.start_from, StartFromMode::AbsoluteCoords);
        assert_eq!(synthetic.workspace.bed_width_mm, 110.0);
        assert_bounds_center(union_bounds(&synthetic.objects).unwrap(), 55.0, 55.0);
        // Labels and border mark with the same source and base values as the squares.
        for layer in &synthetic.layers {
            let galvo = layer.entries[0].galvo.as_ref().expect("galvo settings");
            assert_eq!(galvo.source_id.as_deref(), Some("fiber"), "{}", layer.name);
            assert_eq!(galvo.pulse_width_ns, Some(200), "{}", layer.name);
        }
        let plan = build_placed_transient_plan(&synthetic, &profile, &request, false).unwrap();
        let marks = calculate_work_bounds(&plan.segments);
        assert!(marks.min.x >= 0.0 && marks.max.x <= 110.0, "{marks:?}");
        assert!(marks.min.y >= 0.0 && marks.max.y <= 110.0, "{marks:?}");
        let (x, y) = (
            marks.min.x + marks.width() * 0.5,
            marks.min.y + marks.height() * 0.5,
        );
        assert!(
            (x - 55.0).abs() < 2.0 && (y - 55.0).abs() < 2.0,
            "{marks:?}"
        );
    }

    #[test]
    fn interval_test_marks_with_its_galvo_source() {
        let profile = galvo_profile();
        let settings = IntervalTestSettings {
            galvo: Some(GalvoEntrySettings {
                source_id: Some("diode".to_owned()),
                ..GalvoEntrySettings::default()
            }),
            ..IntervalTestSettings::default()
        };
        let (layers, _, _) =
            generate_interval_test(&settings, &make_seed(), profile.galvo.as_ref());
        assert!(
            layers
                .iter()
                .all(|layer| layer.entries[0].galvo == settings.galvo)
        );
        let (gantry, _, _) = generate_interval_test(&settings, &make_seed(), None);
        assert!(gantry.iter().all(|layer| layer.entries[0].galvo.is_none()));
    }

    #[test]
    fn translate_segment_preserves_vertical_raster_transposed_axes() {
        use beambench_planner::{
            DirectionMode, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
        };

        let mut segment = PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 1.0,
                    end_x_mm: 3.0,
                    power_values: vec![255],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Unidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 1000.0,
            layer_id: "layer".to_owned(),
            cut_entry_id: "entry".to_owned(),
            scan_angle_deg: 90.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Vertical,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        };

        translate_segment(&mut segment, 5.0, 7.0);

        let PlanSegment::Raster {
            scanlines,
            scan_origin,
            ..
        } = segment
        else {
            panic!("expected raster segment");
        };
        assert_eq!(scan_origin, Point2D::new(5.0, 7.0));
        assert_eq!(scanlines[0].y_mm, 15.0);
        assert_eq!(scanlines[0].runs.get(0).unwrap().start_x_mm, 8.0);
        assert_eq!(scanlines[0].runs.get(0).unwrap().end_x_mm, 10.0);
    }

    fn material_settings() -> MaterialTestSettings {
        MaterialTestSettings::default()
    }

    fn reported_material_settings(interval: f64, centered: bool) -> MaterialTestSettings {
        let mut settings = material_settings();
        settings.x_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Power,
            count: 3,
            min: 10.0,
            max: 30.0,
        };
        settings.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Speed,
            count: 2,
            min: 1200.0,
            max: 1800.0,
        };
        settings.cell_w_mm = 8.0;
        settings.cell_h_mm = 8.0;
        settings.cell_spacing_mm = 3.0;
        settings
            .sample_entry
            .raster_settings
            .as_mut()
            .unwrap()
            .line_interval_mm = interval;
        settings.text_entry.speed_mm_min = 1000.0;
        settings.text_entry.power_percent = 5.0;
        settings.border_entry.speed_mm_min = 1000.0;
        settings.border_entry.power_percent = 5.0;
        settings.absolute_center_enabled = centered;
        settings.x_center_mm = 100.0;
        settings.y_center_mm = 100.0;
        settings
    }

    #[test]
    fn material_labels_keep_resolved_glyphs_outside_sample_grid() {
        use beambench_core::vector::convert::object_to_world_vecpath;
        let settings = reported_material_settings(1.0, false);
        let (_, samples, labels) = generate_material_test(&settings, None);
        let grid = union_bounds(&samples).unwrap();
        for label in labels {
            let ObjectData::Text { content, .. } = &label.data else {
                panic!("text label")
            };
            let bounds = object_to_world_vecpath(&label)
                .unwrap()
                .visual_bounds()
                .unwrap();
            if content.starts_with('S') {
                assert!(
                    (grid.min.x - bounds.max.x - LABEL_GAP_MM).abs() < 1e-6,
                    "{content}: {bounds:?}"
                );
                let expected_y = grid.min.y + 4.0 + if content == "S1800" { 11.0 } else { 0.0 };
                assert!(((bounds.min.y + bounds.max.y) * 0.5 - expected_y).abs() < 1e-6);
            } else if content.starts_with('P') {
                assert!(
                    (grid.min.y - bounds.max.y - LABEL_GAP_MM).abs() < 1e-6,
                    "{content}: {bounds:?}"
                );
                let col = match content.as_str() {
                    "P10" => 0.0,
                    "P20" => 1.0,
                    "P30" => 2.0,
                    _ => panic!("column label"),
                };
                assert!(
                    ((bounds.min.x + bounds.max.x) * 0.5 - (grid.min.x + 4.0 + col * 11.0)).abs()
                        < 1e-6
                );
            }
        }
    }

    #[test]
    fn reported_material_grid_preserves_burn_geometry_and_export_settings() {
        for interval in [1.0, 0.1] {
            for centered in [false, true] {
                let profile = MachineProfile::default();
                let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
                let request =
                    QualityTestRequest::Material(reported_material_settings(interval, centered));
                let response = quality_test_preview(&ctx, &request).unwrap();
                let rasters: Vec<_> = response
                    .preview
                    .layers
                    .iter()
                    .flat_map(|layer| &layer.raster_regions)
                    .collect();
                assert_eq!(rasters.len(), 6);
                if centered {
                    assert_bounds_center(response.preview.bounds, 100.0, 100.0);
                }
                let mut xs = Vec::new();
                let mut ys = Vec::new();
                for raster in &rasters {
                    assert!((raster.local_width_mm - 8.0).abs() < 1e-6);
                    assert!((raster.local_height_mm - 8.0).abs() < 1e-6);
                    assert!((raster.bounds.width() - 13.0).abs() < 1e-6);
                    assert_eq!(raster.line_count, (8.0 / interval) as usize);
                    xs.push(raster.local_origin_mm.x);
                    ys.push(raster.local_origin_mm.y);
                }
                for (mut values, expected) in [(xs, 3), (ys, 2)] {
                    values.sort_by(f64::total_cmp);
                    values.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
                    assert_eq!(values.len(), expected);
                    assert!(
                        values
                            .windows(2)
                            .all(|pair| (pair[1] - pair[0] - 11.0).abs() < 1e-6)
                    );
                }
                let path = temp_gcode_path("bb-material-preview-grid");
                quality_test_export_gcode(&ctx, &request, &path).unwrap();
                let gcode = std::fs::read_to_string(&path).unwrap();
                std::fs::remove_file(&path).unwrap();
                let mut x = 0.0;
                let mut y = 0.0;
                let mut feed = 0.0;
                let mut power = 0.0;
                let mut burns = Vec::new();
                for line in gcode.lines() {
                    if line.starts_with('M') {
                        if let Some(s) = line
                            .split_whitespace()
                            .find_map(|word| word.strip_prefix('S'))
                        {
                            power = s.parse().unwrap();
                        }
                    }
                    if !(line.starts_with("G0 ") || line.starts_with("G1 ")) {
                        continue;
                    }
                    let (old_x, old_y) = (x, y);
                    for word in line.split_whitespace().skip(1) {
                        let (axis, value) = word.split_at(1);
                        let value: f64 = value.parse().unwrap();
                        match axis {
                            "X" => x = value,
                            "Y" => y = value,
                            "F" => feed = value,
                            "S" => power = value,
                            _ => {}
                        }
                    }
                    if line.starts_with("G1 ") && power >= 100.0 {
                        assert!((y - old_y).abs() < 0.001);
                        assert!(((x - old_x).abs() - 8.0).abs() < 0.001);
                        burns.push((feed as u32, power as u32));
                    }
                }
                for feed in [1200, 1800] {
                    for power in [100, 200, 300] {
                        assert_eq!(
                            burns.iter().filter(|pair| **pair == (feed, power)).count(),
                            (8.0 / interval) as usize
                        );
                    }
                }
                assert_eq!(burns.len(), 6 * (8.0 / interval) as usize);
            }
        }
    }

    fn focus_settings() -> FocusTestSettings {
        FocusTestSettings::default()
    }

    fn interval_settings() -> IntervalTestSettings {
        IntervalTestSettings::default()
    }

    fn ready_grbl_quality_test_context_with_run_state(
        status_report: &str,
    ) -> (ServiceContext, QualityTestRequest) {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        let mut transport = MockSerialTransport::new("quality-test-ready-non-idle");
        transport.enqueue_response("Grbl 1.1h");
        transport.enqueue_response(status_report);
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().expect("connect mock GRBL session");
        session.poll().expect("read banner and status");
        session.mark_ready().expect("mark mock session ready");
        assert_eq!(session.session_state(), SessionState::Ready);
        assert_eq!(session.last_status().run_state, MachineRunState::Jog);
        session.clear_console_log();
        *ctx.session.lock().expect("session lock") =
            Some(MachineSessionHandle::Grbl(session.into()));
        (
            ctx,
            QualityTestRequest::Material(MaterialTestSettings::default()),
        )
    }

    #[test]
    fn frame_and_start_reject_ready_non_idle_machine_without_sending_commands() {
        type LiveAction = fn(
            &ServiceContext,
            &QualityTestRequest,
            QualityTestLaunch,
        ) -> Result<JobProgress, QualityTestError>;
        let actions: [(&str, LiveAction); 2] =
            [("frame", quality_test_frame), ("start", quality_test_start)];

        for (name, action) in actions {
            let (ctx, request) = ready_grbl_quality_test_context_with_run_state(
                "<Jog|MPos:10.000,20.000,0.000|WPos:10.000,20.000,0.000|FS:0,0>",
            );

            let error = match action(&ctx, &request, QualityTestLaunch::capture(&ctx)) {
                Ok(_) => panic!("{name} should reject a non-idle machine"),
                Err(error) => error,
            };
            let message = match error {
                QualityTestError::Internal { message } => message,
                other => panic!("{name} returned the wrong error: {other}"),
            };
            assert!(
                message.contains("requires an idle machine"),
                "unexpected {name} error: {message}"
            );
            assert!(ctx.job.lock().expect("job lock").is_none());
            let session_guard = ctx.session.lock().expect("session lock");
            let Some(MachineSessionHandle::Grbl(session)) = session_guard.as_ref() else {
                panic!("expected GRBL session");
            };
            assert_eq!(session.session_state(), SessionState::Ready);
            assert!(
                session.get_console_log(100).is_empty(),
                "{name} sent controller commands before rejecting the non-idle state"
            );
        }
    }

    #[test]
    fn material_test_internal_seed_matches_fill_defaults() {
        let seed = material_test_internal_seed();
        let mut expected = CutEntry::new(OperationType::Fill);
        expected.id = seed.id;
        assert_eq!(seed, expected);
        assert_eq!(seed.raster_settings, Some(RasterSettings::default()));
        assert_eq!(seed.vector_settings, None);
        assert!(!seed.air_assist);
        assert_eq!(seed.z_offset_mm, 0.0);
        assert!(seed.gcode_prefix.is_empty());
        assert!(seed.gcode_suffix.is_empty());
        assert!(seed.output_enabled);
    }

    #[test]
    fn no_active_profile_is_a_hard_error_for_all_entry_points() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let req = QualityTestRequest::Material(material_settings());

        let preview_err = quality_test_preview(&ctx, &req).expect_err("preview should fail");
        assert_eq!(preview_err.code, ServiceErrorCode::InvalidState);
        assert_eq!(preview_err.message, "No active machine profile selected");

        let path = temp_gcode_path("bb-quality-test-no-profile");
        let export_err =
            quality_test_export_gcode(&ctx, &req, &path).expect_err("export should fail");
        assert_eq!(export_err.code, ServiceErrorCode::InvalidState);
        assert_eq!(export_err.message, "No active machine profile selected");

        assert!(matches!(
            quality_test_frame(&ctx, &req, QualityTestLaunch::capture(&ctx)),
            Err(QualityTestError::NoActiveMachineProfile)
        ));
        assert!(matches!(
            quality_test_start(&ctx, &req, QualityTestLaunch::capture(&ctx)),
            Err(QualityTestError::NoActiveMachineProfile)
        ));
    }

    #[test]
    fn blank_project_with_no_layers_generates_material_preview_and_gcode() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        *ctx.project.lock().expect("project lock") = Some(Project::new("blank"));
        let req = QualityTestRequest::Material(material_settings());

        let preview = quality_test_preview(&ctx, &req).expect("preview");
        assert!(preview.preview.stats.segment_count > 0);
        assert!(!preview.preview.layers.is_empty());

        let path = temp_gcode_path("bb-quality-test-blank-project");
        let export = quality_test_export_gcode(&ctx, &req, &path).expect("export");
        assert_eq!(export.path, path);
        let gcode = std::fs::read_to_string(&export.path).expect("gcode");
        assert!(!gcode.trim().is_empty());
        let _ = std::fs::remove_file(export.path);
    }

    #[test]
    fn blank_project_with_no_layers_generates_focus_preview_when_material_height_set() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        let mut project = Project::new("blank focus");
        project.material_height_mm = Some(3.0);
        *ctx.project.lock().expect("project lock") = Some(project);
        let req = QualityTestRequest::Focus(focus_settings());

        let preview = quality_test_preview(&ctx, &req).expect("preview");

        assert!(preview.preview.stats.segment_count > 0);
        assert!(!preview.preview.layers.is_empty());
    }

    #[test]
    fn rounded_fiber_interval_cells_keep_minimum_power_within_their_maximum() {
        let mut profile = galvo_profile();
        profile.firmware_type = "bsl".into();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        let mut settings = interval_settings();
        settings.power_percent = 24.25;
        settings.steps = 2;
        let preview = quality_test_preview(&ctx, &QualityTestRequest::Interval(settings)).unwrap();
        assert_eq!(preview.cell_layer_ids.len(), 2);
        for id in preview.cell_layer_ids {
            let layer = preview.layers.iter().find(|layer| layer.id == id).unwrap();
            let entry = &layer.entries[0];
            assert_eq!(entry.power_percent, 24.);
            assert_eq!(entry.power_min_percent, 24.);
        }
    }

    #[test]
    fn blank_project_with_no_layers_generates_interval_preview() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        *ctx.project.lock().expect("project lock") = Some(Project::new("blank interval"));
        let req = QualityTestRequest::Interval(interval_settings());

        let preview = quality_test_preview(&ctx, &req).expect("preview");

        assert!(preview.preview.stats.segment_count > 0);
        assert!(!preview.preview.layers.is_empty());
    }

    #[test]
    fn focus_relative_preview_works_without_open_project() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        let mut settings = focus_settings();
        settings.mode = FocusTestZMode::RelativeTemporary;
        let req = QualityTestRequest::Focus(settings);

        let preview = quality_test_preview(&ctx, &req).expect("preview");

        assert!(preview.preview.stats.segment_count > 0);
        assert!(!preview.preview.layers.is_empty());
    }

    #[test]
    fn focus_absolute_preview_requires_material_height() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        let req = QualityTestRequest::Focus(focus_settings());

        let err = quality_test_preview(&ctx, &req).expect_err("preview should fail");

        assert_eq!(err.code, ServiceErrorCode::InvalidState);
        assert_eq!(
            err.message,
            "absolute Z mode requires Project.material_height_mm to be set"
        );
    }

    #[test]
    fn no_project_uses_active_profile_synthetic_context() {
        let mut profile = MachineProfile::default();
        profile.bed_width_mm = 410.0;
        profile.bed_height_mm = 290.0;
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile.clone()));
        let req = QualityTestRequest::Material(material_settings());

        let proj_ctx = snapshot_context(&ctx, &req, &profile).expect("synthetic context");
        assert_eq!(proj_ctx.workspace.bed_width_mm, 410.0);
        assert_eq!(proj_ctx.workspace.bed_height_mm, 290.0);
        assert_eq!(proj_ctx.start_from, StartFromMode::AbsoluteCoords);
        assert_eq!(proj_ctx.job_origin, AnchorPoint::TopLeft);
        assert_eq!(proj_ctx.user_origin, None);
        assert_eq!(proj_ctx.material_height_mm, None);
        assert_eq!(proj_ctx.seed_entry.operation, OperationType::Fill);

        let preview = quality_test_preview(&ctx, &req).expect("preview");
        assert!(preview.preview.stats.segment_count > 0);
    }

    #[test]
    fn test_grid_uses_display_speed_without_changing_the_recipe() {
        use beambench_core::{DisplayUnit, SpeedTimeUnit};
        let label = |v, unit| {
            format_material_axis_label(
                MaterialTestAxisParam::Speed,
                v,
                Some((unit, SpeedTimeUnit::Seconds)),
            )
        };
        assert_eq!(label(60000., DisplayUnit::Mm), "S1000");
        assert_eq!(label(762., DisplayUnit::Inches), "S0.5");
        assert_eq!(
            format_material_axis_label(MaterialTestAxisParam::Speed, 60000., None),
            "S60000"
        );
        let mut settings = material_settings();
        settings.label_units = Some((DisplayUnit::Mm, SpeedTimeUnit::Seconds));
        settings.x_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Speed,
            min: 30000.,
            max: 60000.,
            count: 2,
        };
        settings.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Power,
            min: 10.,
            max: 20.,
            count: 2,
        };
        let (layers, objects, _) = generate_material_test(&settings, None);
        let mut project = Project::new("grid");
        project.layers = layers;
        project.objects = objects;
        let ids = grid_layer_ids(&project, &QualityTestRequest::Material(settings));
        let samples = ids
            .iter()
            .map(|id| {
                let layer = project.layers.iter().find(|l| l.id == *id).unwrap();
                let e = &layer.entries[0];
                (e.speed_mm_min, e.power_percent)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            samples,
            vec![(30000., 10.), (60000., 10.), (30000., 20.), (60000., 20.)]
        );
    }

    #[test]
    fn material_test_layer_count_matches_grid() {
        let s = material_settings();
        let (layers, samples, _labels) = generate_material_test(&s, None);
        let cells = (s.x_axis.count * s.y_axis.count) as usize;
        assert_eq!(layers.len(), cells + 1);
        assert_eq!(samples.len(), cells + 1);
    }

    #[test]
    fn material_test_per_sample_speed_and_power_are_set() {
        let s = material_settings();
        let (layers, _, _) = generate_material_test(&s, None);
        let sample_entries = layers
            .iter()
            .filter(|l| l.name.starts_with(SAMPLES_LAYER_PREFIX))
            .map(|l| &l.entries[0])
            .collect::<Vec<_>>();
        assert!(
            sample_entries
                .iter()
                .any(|entry| entry.speed_mm_min == s.y_axis.min
                    && entry.power_percent == s.x_axis.min)
        );
        assert!(
            sample_entries
                .iter()
                .any(|entry| entry.speed_mm_min == s.y_axis.max
                    && entry.power_percent == s.x_axis.max)
        );
    }

    #[test]
    fn material_axes_mutate_operation_specific_fields() {
        let mut raster = CutEntry::new(OperationType::Fill);
        apply_material_axis_value(&mut raster, MaterialTestAxisParam::Speed, 2222.0, 0.01);
        apply_material_axis_value(&mut raster, MaterialTestAxisParam::Power, 77.0, 0.01);
        apply_material_axis_value(&mut raster, MaterialTestAxisParam::Interval, 0.125, 0.01);
        apply_material_axis_value(&mut raster, MaterialTestAxisParam::Passes, 3.0, 0.01);
        assert_eq!(raster.speed_mm_min, 2222.0);
        assert_eq!(raster.power_percent, 77.0);
        assert_eq!(
            raster.raster_settings.as_ref().map(|r| r.line_interval_mm),
            Some(0.125)
        );
        assert_eq!(raster.raster_settings.as_ref().map(|r| r.dpi), Some(203));
        assert_eq!(raster.raster_settings.as_ref().map(|r| r.passes), Some(3));
        assert_eq!(raster.vector_settings.as_ref().map(|v| v.passes), None);

        let mut vector = CutEntry::new(OperationType::Line);
        apply_material_axis_value(&mut vector, MaterialTestAxisParam::Passes, 4.0, 0.01);
        assert_eq!(vector.vector_settings.as_ref().map(|v| v.passes), Some(4));
        assert_eq!(vector.raster_settings, None);
    }

    #[test]
    fn interval_axis_is_normalized_for_vector_operations() {
        let mut s = material_settings();
        s.enable_text = false;
        s.enable_border = false;
        s.sample_entry = CutEntry::new(OperationType::Line);
        s.x_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Interval,
            count: 2,
            min: 0.05,
            max: 0.3,
        };
        s.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Power,
            count: 1,
            min: 20.0,
            max: 20.0,
        };

        let (layers, _, _) = generate_material_test(&s, None);
        let entries = layers.iter().map(|l| &l.entries[0]).collect::<Vec<_>>();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.operation == OperationType::Line));
        assert!(entries.iter().all(|e| e.raster_settings.is_none()));
        assert!(
            entries
                .iter()
                .all(|e| e.speed_mm_min == s.sample_entry.speed_mm_min)
        );
        assert!(validate_material_axes(&s, None).is_err());
        s.x_axis.param = MaterialTestAxisParam::Power;
        assert!(validate_material_axes(&s, None).is_err());
    }

    #[test]
    fn material_test_safe_first_ordering_matches_speed_power_tuple() {
        let mut s = material_settings();
        s.enable_text = false;
        s.enable_border = false;
        s.x_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Speed,
            count: 2,
            min: 1000.0,
            max: 2000.0,
        };
        s.y_axis = MaterialTestAxis {
            param: MaterialTestAxisParam::Power,
            count: 2,
            min: 10.0,
            max: 20.0,
        };

        let (layers, _, _) = generate_material_test(&s, None);
        let order = layers
            .iter()
            .map(|l| (l.entries[0].speed_mm_min, l.entries[0].power_percent))
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            vec![
                (2000.0, 10.0),
                (2000.0, 20.0),
                (1000.0, 10.0),
                (1000.0, 20.0)
            ]
        );
    }

    #[test]
    fn center_placement_is_shared_for_preview_export_frame_and_start_paths() {
        let mut settings = material_settings();
        settings.absolute_center_enabled = true;
        settings.x_center_mm = 75.0;
        settings.y_center_mm = 45.0;
        settings.enable_text = false;
        settings.enable_border = false;
        let request = QualityTestRequest::Material(settings);
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile.clone()));
        let proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::BottomRight,
            user_origin: Some((999.0, 999.0)),
            start_from: StartFromMode::UserOrigin,
            optimization: ProjectOptimization::default(),
            material_height_mm: None,
            seed_entry: make_seed(),
        };
        let (synthetic, _warnings) = build_synthetic_project(&request, &proj_ctx, &profile);

        let preview_or_export_plan =
            build_placed_transient_plan(&synthetic, &profile, &request, false).expect("plan");
        assert_bounds_center(preview_or_export_plan.bounds, 75.0, 45.0);

        let start_plan =
            build_placed_transient_plan(&synthetic, &profile, &request, true).expect("plan");
        assert_bounds_center(start_plan.bounds, 75.0, 45.0);

        let frame_plan = build_live_quality_test_frame_plan(&synthetic, &profile, &ctx, &request)
            .expect("frame plan");
        assert_bounds_center(frame_plan.bounds, 75.0, 45.0);
    }

    #[test]
    fn absolute_coords_quality_tests_ignore_saved_job_origin() {
        let settings = material_settings();
        let request = QualityTestRequest::Material(settings);
        let profile = MachineProfile::default();
        let mut proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::TopLeft,
            user_origin: None,
            start_from: StartFromMode::AbsoluteCoords,
            optimization: ProjectOptimization::default(),
            material_height_mm: None,
            seed_entry: make_seed(),
        };
        let (top_left_project, _warnings) = build_synthetic_project(&request, &proj_ctx, &profile);
        proj_ctx.job_origin = AnchorPoint::BottomRight;
        let (bottom_right_project, _warnings) =
            build_synthetic_project(&request, &proj_ctx, &profile);

        let top_left_plan =
            build_placed_transient_plan(&top_left_project, &profile, &request, true)
                .expect("top-left plan");
        let bottom_right_plan =
            build_placed_transient_plan(&bottom_right_project, &profile, &request, true)
                .expect("bottom-right plan");

        assert_eq!(bottom_right_plan.bounds, top_left_plan.bounds);
        assert_eq!(
            bottom_right_plan.segments.len(),
            top_left_plan.segments.len(),
            "Absolute Coords should ignore saved Job Origin anchors without changing geometry"
        );

        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile.clone()));
        let top_frame =
            build_live_quality_test_frame_plan(&top_left_project, &profile, &ctx, &request)
                .expect("top-left frame");
        let bottom_frame =
            build_live_quality_test_frame_plan(&bottom_right_project, &profile, &ctx, &request)
                .expect("bottom-right frame");
        assert_eq!(bottom_frame.bounds, top_frame.bounds);
    }

    #[test]
    fn material_frame_and_start_share_bottom_left_absolute_placement() {
        let request = QualityTestRequest::Material(material_settings());
        let mut profile = MachineProfile::default();
        profile.bed_width_mm = 400.0;
        profile.bed_height_mm = 400.0;
        profile.origin = beambench_core::workspace::WorkspaceOrigin::BottomLeft;
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile.clone()));
        let proj_ctx = ProjectContext {
            workspace: profile_workspace(&profile),
            job_origin: AnchorPoint::TopLeft,
            user_origin: None,
            start_from: StartFromMode::AbsoluteCoords,
            optimization: ProjectOptimization::default(),
            material_height_mm: None,
            seed_entry: make_seed(),
        };
        let (synthetic, _warnings) = build_synthetic_project(&request, &proj_ctx, &profile);
        let raw_bounds = union_bounds(&synthetic.objects).expect("raw bounds");
        let start_plan =
            build_live_quality_test_plan(&synthetic, &profile, &ctx, &request).expect("start plan");
        let frame_plan = build_live_quality_test_frame_plan(&synthetic, &profile, &ctx, &request)
            .expect("frame plan");

        assert_ne!(
            raw_bounds, start_plan.bounds,
            "bottom-left workspace conversion must move generated canvas geometry into machine space"
        );
        assert_eq!(frame_plan.bounds, start_plan.bounds);
    }

    #[test]
    fn material_frame_and_start_share_live_anchor_placement() {
        let request = QualityTestRequest::Material(material_settings());
        let mut profile = MachineProfile::default();
        profile.bed_width_mm = 400.0;
        profile.bed_height_mm = 400.0;
        profile.origin = beambench_core::workspace::WorkspaceOrigin::BottomLeft;
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile.clone()));
        ctx.optimization_runtime
            .lock()
            .expect("runtime lock")
            .current_position = Some((125.0, 90.0));

        for (start_from, user_origin, expected_target) in [
            (StartFromMode::CurrentPosition, None, (125.0, 90.0)),
            (StartFromMode::UserOrigin, Some((70.0, 55.0)), (70.0, 55.0)),
        ] {
            let proj_ctx = ProjectContext {
                workspace: profile_workspace(&profile),
                job_origin: AnchorPoint::TopLeft,
                user_origin,
                start_from,
                optimization: ProjectOptimization::default(),
                material_height_mm: None,
                seed_entry: make_seed(),
            };
            let (synthetic, _warnings) = build_synthetic_project(&request, &proj_ctx, &profile);
            let start_plan = build_live_quality_test_plan(&synthetic, &profile, &ctx, &request)
                .expect("start plan");
            let frame_plan =
                build_live_quality_test_frame_plan(&synthetic, &profile, &ctx, &request)
                    .expect("frame plan");

            assert_eq!(frame_plan.bounds, start_plan.bounds);
            let end = start_plan.segments.last().unwrap().motion_end().unwrap();
            assert_eq!((end.x, end.y), expected_target);
            let offline =
                build_placed_transient_plan(&synthetic, &profile, &request, false).unwrap();
            assert!(!matches!(
                offline.segments.last(),
                Some(PlanSegment::Travel { .. })
            ));
            let mut custom = synthetic.clone();
            custom.optimization.finish_position = beambench_core::FinishPosition::CustomXY;
            custom.optimization.finish_x = Some(18.0);
            custom.optimization.finish_y = Some(42.0);
            let custom_plan =
                build_live_quality_test_plan(&custom, &profile, &ctx, &request).unwrap();
            let end = custom_plan.segments.last().unwrap().motion_end().unwrap();
            assert_eq!((end.x, end.y), (18.0, 42.0));
            let anchor =
                beambench_planner::job_anchor_point(synthetic.job_origin, &start_plan.bounds, true);
            assert!(
                (anchor.0 - expected_target.0).abs() < 1e-6,
                "{start_from:?} X anchor {anchor:?} did not match {expected_target:?}; bounds {:?}",
                start_plan.bounds
            );
            assert!(
                (anchor.1 - expected_target.1).abs() < 1e-6,
                "{start_from:?} Y anchor {anchor:?} did not match {expected_target:?}; bounds {:?}",
                start_plan.bounds
            );
        }
    }

    #[test]
    fn live_quality_test_placement_rejects_missing_relative_origins() {
        let request = QualityTestRequest::Material(material_settings());
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile.clone()));

        for start_from in [StartFromMode::CurrentPosition, StartFromMode::UserOrigin] {
            let proj_ctx = ProjectContext {
                workspace: profile_workspace(&profile),
                job_origin: AnchorPoint::TopLeft,
                user_origin: None,
                start_from,
                optimization: ProjectOptimization::default(),
                material_height_mm: None,
                seed_entry: make_seed(),
            };
            let (synthetic, _warnings) = build_synthetic_project(&request, &proj_ctx, &profile);

            let error = build_live_quality_test_plan(&synthetic, &profile, &ctx, &request)
                .expect_err("missing relative origin must reject start");
            assert!(matches!(
                (start_from, live_placement_error(error)),
                (
                    StartFromMode::CurrentPosition,
                    QualityTestError::CurrentPositionUnavailable,
                ) | (
                    StartFromMode::UserOrigin,
                    QualityTestError::UserOriginNotSet
                )
            ));
            assert!(
                build_live_quality_test_frame_plan(&synthetic, &profile, &ctx, &request).is_err()
            );
        }
    }

    #[test]
    fn center_mode_affects_service_preview_and_export_geometry() {
        let mut settings = material_settings();
        settings.absolute_center_enabled = true;
        settings.x_center_mm = 120.0;
        settings.y_center_mm = 80.0;
        settings.enable_text = false;
        settings.enable_border = false;
        settings.sample_entry = CutEntry::new(OperationType::Line);
        settings.x_axis.count = 1;
        settings.y_axis.count = 1;
        let req = QualityTestRequest::Material(settings);
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));

        let preview = quality_test_preview(&ctx, &req).expect("preview");
        assert_bounds_center(preview.preview.bounds, 120.0, 80.0);

        let path = temp_gcode_path("bb-quality-test-center-export");
        let export = quality_test_export_gcode(&ctx, &req, &path).expect("export");
        let gcode = std::fs::read_to_string(&export.path).expect("gcode");
        assert!(
            gcode.contains("X115") && gcode.contains("X125"),
            "expected centered export geometry in G-code"
        );
        let _ = std::fs::remove_file(export.path);
    }

    #[test]
    fn frame_and_start_reject_centered_geometry_outside_bed() {
        let mut settings = material_settings();
        settings.absolute_center_enabled = true;
        settings.x_center_mm = -1000.0;
        settings.y_center_mm = -1000.0;
        settings.enable_text = false;
        settings.enable_border = false;
        settings.sample_entry = CutEntry::new(OperationType::Line);
        settings.x_axis.count = 1;
        settings.y_axis.count = 1;
        let req = QualityTestRequest::Material(settings);
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));

        assert!(matches!(
            quality_test_frame(&ctx, &req, QualityTestLaunch::capture(&ctx)),
            Err(QualityTestError::BoundsExceeded { .. })
        ));
        assert!(matches!(
            quality_test_start(&ctx, &req, QualityTestLaunch::capture(&ctx)),
            Err(QualityTestError::BoundsExceeded { .. })
        ));
    }

    #[test]
    fn create_material_test_on_canvas_creates_project_when_none_is_open() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        let mut settings = material_settings();
        settings.enable_text = false;
        settings.enable_border = false;
        settings.x_axis.count = 1;
        settings.y_axis.count = 1;

        let resp = quality_test_create_material_on_canvas(&ctx, &settings).expect("create");

        assert_eq!(resp.project.metadata.project_name, "Material Test");
        assert_eq!(resp.created_object_ids.len(), 1);
        assert_eq!(resp.created_layer_ids.len(), 1);
        assert_eq!(resp.project.objects.len(), 1);
        assert_eq!(resp.project.layers.len(), 1);
        assert!(
            ctx.project
                .lock()
                .expect("project lock")
                .as_ref()
                .is_some_and(|project| project.metadata.project_name == "Material Test")
        );
        assert!(!ctx.undo_state().expect("undo state").can_undo);
    }

    #[test]
    fn create_material_test_on_canvas_appends_to_existing_project_with_single_undo() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        *ctx.project.lock().expect("project lock") = Some(Project::new("Existing"));
        let mut settings = material_settings();
        settings.enable_text = false;
        settings.enable_border = false;
        settings.x_axis.count = 1;
        settings.y_axis.count = 1;

        let resp = quality_test_create_material_on_canvas(&ctx, &settings).expect("create");

        assert_eq!(resp.project.metadata.project_name, "Existing");
        assert_eq!(resp.created_object_ids.len(), 1);
        assert_eq!(resp.project.objects.len(), 1);
        assert_eq!(resp.project.layers.len(), 1);
        assert!(ctx.undo_state().expect("undo state").can_undo);

        let restored = crate::ops::project::undo_project(&ctx).expect("undo");
        assert!(restored.objects.is_empty());
        assert!(restored.layers.is_empty());
        assert!(!ctx.undo_state().expect("undo state").can_undo);
    }

    #[test]
    fn create_material_test_on_canvas_honors_absolute_center_fields() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        *ctx.project.lock().expect("project lock") = Some(Project::new("Existing"));
        let mut settings = material_settings();
        settings.absolute_center_enabled = true;
        settings.x_center_mm = 90.0;
        settings.y_center_mm = 70.0;
        settings.enable_text = false;
        settings.enable_border = false;
        settings.x_axis.count = 1;
        settings.y_axis.count = 1;

        let resp = quality_test_create_material_on_canvas(&ctx, &settings).expect("create");
        let bounds = union_bounds(&resp.project.objects).expect("bounds");

        assert_bounds_center(bounds, 90.0, 70.0);
    }

    #[test]
    fn centered_offset_fill_material_test_is_preexpanded_before_translation() {
        let mut settings = material_settings();
        settings.absolute_center_enabled = true;
        settings.x_center_mm = 60.0;
        settings.y_center_mm = 40.0;
        settings.enable_text = false;
        settings.enable_border = false;
        settings.sample_entry = CutEntry::new(OperationType::OffsetFill);
        settings.x_axis.count = 1;
        settings.y_axis.count = 1;
        let request = QualityTestRequest::Material(settings);
        let profile = MachineProfile::default();
        let proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::TopLeft,
            user_origin: None,
            start_from: StartFromMode::AbsoluteCoords,
            optimization: ProjectOptimization::default(),
            material_height_mm: None,
            seed_entry: make_seed(),
        };
        let (synthetic, _warnings) = build_synthetic_project(&request, &proj_ctx, &profile);

        let plan = build_placed_transient_plan(&synthetic, &profile, &request, true).expect("plan");
        assert!(
            plan.segments
                .iter()
                .all(|segment| !matches!(segment, PlanSegment::OffsetFill { .. })),
            "OffsetFill Material Test geometry must be expanded before center placement"
        );
        assert_bounds_center(plan.bounds, 60.0, 40.0);
    }

    #[test]
    fn focus_test_intervals_generate_line_count_plus_one() {
        let s = focus_settings();
        let (layers, samples, labels) = generate_focus_test(&s, &make_seed());
        let expected = s.intervals as usize + 1;
        assert_eq!(layers.len(), expected);
        assert_eq!(samples.len(), expected);
        assert_eq!(labels.len(), expected);
    }

    #[test]
    fn legacy_focus_steps_alias_generates_intervals_plus_one_lines() {
        let s: FocusTestSettings = serde_json::from_str(r#"{"steps":9}"#).unwrap();
        let (layers, samples, labels) = generate_focus_test(&s, &make_seed());
        assert_eq!(s.intervals, 9);
        assert_eq!(layers.len(), 10);
        assert_eq!(samples.len(), 10);
        assert_eq!(labels.len(), 10);
    }

    #[test]
    fn focus_test_intervals_floor_at_one() {
        let mut s = focus_settings();
        s.intervals = 0;
        let (layers, samples, labels) = generate_focus_test(&s, &make_seed());
        assert_eq!(layers.len(), 2);
        assert_eq!(samples.len(), 2);
        assert_eq!(labels.len(), 2);
    }

    #[test]
    fn focus_test_absolute_z_stores_tested_offset() {
        let mut s = focus_settings();
        s.mode = FocusTestZMode::AbsoluteWorkCoord;
        s.z_min_mm = 0.0;
        s.z_max_mm = 0.0;
        s.intervals = 1;
        let (layers, _, _) = generate_focus_test(&s, &make_seed());
        for l in layers {
            assert_eq!(l.entries[0].z_offset_mm, 0.0);
        }
    }

    #[test]
    fn focus_test_relative_z_emits_delta_only() {
        let mut s = focus_settings();
        s.mode = FocusTestZMode::RelativeTemporary;
        s.z_min_mm = 1.0;
        s.z_max_mm = 1.0;
        s.intervals = 1;
        let (layers, _, _) = generate_focus_test(&s, &make_seed());
        for l in layers {
            assert_eq!(l.entries[0].z_offset_mm, 1.0);
        }
    }

    #[test]
    fn focus_test_absolute_export_emits_z_moves_with_profile_feed() {
        let mut profile = MachineProfile::default();
        profile.supports_z_moves = true;
        profile.z_move_feed_mm_min = 450.0;
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        let mut project = Project::new("focus gcode");
        project.material_height_mm = Some(7.5);
        *ctx.project.lock().expect("project lock") = Some(project);
        let mut settings = focus_settings();
        settings.intervals = 1;
        settings.z_min_mm = 0.0;
        settings.z_max_mm = 1.0;
        let path = temp_gcode_path("bb-quality-test-focus-absolute-z");

        let export = quality_test_export_gcode(&ctx, &QualityTestRequest::Focus(settings), &path)
            .expect("export");
        let gcode = std::fs::read_to_string(&export.path).expect("gcode");
        let _ = std::fs::remove_file(export.path);

        assert!(gcode.contains("G1 Z7.500 F450"));
        assert!(gcode.contains("G1 Z8.500 F450"));
    }

    #[test]
    fn focus_frame_gcode_is_xy_only_even_when_z_is_supported() {
        let mut profile = MachineProfile::default();
        profile.supports_z_moves = true;
        profile.z_move_feed_mm_min = 450.0;
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile.clone()));
        let mut project = Project::new("focus frame");
        project.material_height_mm = Some(7.5);
        *ctx.project.lock().expect("project lock") = Some(project);

        let mut settings = focus_settings();
        settings.intervals = 1;
        settings.z_min_mm = 0.0;
        settings.z_max_mm = 1.0;
        let request = QualityTestRequest::Focus(settings);
        let proj_ctx = snapshot_context(&ctx, &request, &profile).expect("context");
        let (synthetic, _warnings) = build_synthetic_project(&request, &proj_ctx, &profile);
        let frame_plan = build_live_quality_test_frame_plan(&synthetic, &profile, &ctx, &request)
            .expect("frame plan");
        let config = quality_test_frame_gcode_config(&synthetic, &profile, &request);
        let gcode = beambench_grbl::generate_gcode(&frame_plan, &config).expect("gcode");

        assert!(!config.z_moves_enabled);
        assert!(!gcode.iter().any(|line| line.starts_with("G1 Z")));
    }

    #[test]
    fn focus_test_relative_equal_min_max_export_emits_no_z_moves() {
        let mut profile = MachineProfile::default();
        profile.supports_z_moves = true;
        let ctx = ServiceContext::with_settings(settings_with_active_profile(profile));
        let mut settings = focus_settings();
        settings.mode = FocusTestZMode::RelativeTemporary;
        settings.intervals = 1;
        settings.z_min_mm = 0.0;
        settings.z_max_mm = 0.0;
        let path = temp_gcode_path("bb-quality-test-focus-relative-zero-z");

        let export = quality_test_export_gcode(&ctx, &QualityTestRequest::Focus(settings), &path)
            .expect("export");
        let gcode = std::fs::read_to_string(&export.path).expect("gcode");
        let _ = std::fs::remove_file(export.path);

        assert!(!gcode.lines().any(|line| line.starts_with("G1 Z")));
    }

    #[test]
    fn interval_test_intervals_strictly_increasing() {
        let s = interval_settings();
        let (layers, _, _) = generate_interval_test(&s, &make_seed(), None);
        let mut prev: Option<f64> = None;
        for l in layers {
            let interval = l.entries[0]
                .raster_settings
                .as_ref()
                .unwrap()
                .line_interval_mm;
            if let Some(p) = prev {
                assert!(interval > p, "intervals must be strictly increasing");
            }
            prev = Some(interval);
        }
    }

    #[test]
    fn interval_test_uses_configured_speed_and_power() {
        let mut s = interval_settings();
        s.speed_mm_min = 2222.0;
        s.power_percent = 37.0;
        let seed = interval_test_internal_seed(&s);
        let (layers, _, _) = generate_interval_test(&s, &seed, None);
        for l in layers {
            assert_eq!(l.entries[0].speed_mm_min, 2222.0);
            assert_eq!(l.entries[0].power_percent, 37.0);
        }
    }

    #[test]
    fn synthetic_project_includes_labels_layer() {
        let s = focus_settings();
        let proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::default(),
            user_origin: None,
            start_from: StartFromMode::default(),
            optimization: ProjectOptimization::default(),
            material_height_mm: Some(0.0),
            seed_entry: make_seed(),
        };
        let (proj, _w) = build_synthetic_project(
            &QualityTestRequest::Focus(s.clone()),
            &proj_ctx,
            &MachineProfile::default(),
        );
        assert!(proj.layers.iter().any(|l| l.name == LABELS_LAYER_NAME));
    }

    #[test]
    fn bounds_check_emits_warning_when_exceeded() {
        let mut s = material_settings();
        s.cell_w_mm = 1000.0;
        s.cell_h_mm = 1000.0;
        let proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::default(),
            user_origin: None,
            start_from: StartFromMode::default(),
            optimization: ProjectOptimization::default(),
            material_height_mm: None,
            seed_entry: make_seed(),
        };
        let (_proj, warnings) = build_synthetic_project(
            &QualityTestRequest::Material(s),
            &proj_ctx,
            &MachineProfile::default(),
        );
        assert!(matches!(
            warnings
                .iter()
                .find(|w| matches!(w, QualityTestWarning::BoundsExceeded { .. })),
            Some(_)
        ));
    }

    #[test]
    fn focus_gate_rejects_when_z_unsupported() {
        let mut settings = AppSettings::default();
        let profile = MachineProfile::default();
        settings.active_profile_id = Some(profile.id);
        settings.machine_profiles.push(profile);
        let ctx = ServiceContext::with_settings(settings);
        let req = QualityTestRequest::Focus(focus_settings());
        assert!(matches!(
            gate_focus_test(&ctx, &req, false),
            Err(QualityTestError::ZSupportRequired)
        ));
    }

    #[test]
    fn focus_test_perforated_labels_targets_labels_not_samples() {
        let mut s = focus_settings();
        s.perforated_labels = true;
        // Sample lines must keep perforation OFF — the toggle is for label glyphs only.
        let (sample_layers, _, _) = generate_focus_test(&s, &make_seed());
        for l in sample_layers {
            let vs = l.entries[0]
                .vector_settings
                .as_ref()
                .expect("vector settings");
            assert!(
                !vs.perforation_enabled,
                "sample lines must not enable perforation just because perforated_labels is on"
            );
        }
        // Label layer entry must enable perforation when the flag is on.
        let proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::default(),
            user_origin: None,
            start_from: StartFromMode::default(),
            optimization: ProjectOptimization::default(),
            material_height_mm: Some(0.0),
            seed_entry: make_seed(),
        };
        let (proj, _w) = build_synthetic_project(
            &QualityTestRequest::Focus(s.clone()),
            &proj_ctx,
            &MachineProfile::default(),
        );
        let label_layer = proj
            .layers
            .iter()
            .find(|l| l.name == LABELS_LAYER_NAME)
            .expect("labels layer present");
        let vs = label_layer.entries[0]
            .vector_settings
            .as_ref()
            .expect("label vector settings");
        assert!(
            vs.perforation_enabled,
            "label entry must enable perforation when perforated_labels is on"
        );
        assert_eq!(vs.perforation_lengths_mm, None);
        assert_eq!((vs.perforation_on_ms, vs.perforation_off_ms), (10.0, 10.0));
        assert_eq!(label_layer.entries[0].power_percent, s.power_percent);
        assert_eq!(label_layer.entries[0].speed_mm_min, s.speed_mm_min);
    }

    #[test]
    fn focus_test_default_labels_have_no_perforation() {
        let s = focus_settings();
        assert!(!s.perforated_labels, "default must be off");
        let proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::default(),
            user_origin: None,
            start_from: StartFromMode::default(),
            optimization: ProjectOptimization::default(),
            material_height_mm: Some(0.0),
            seed_entry: make_seed(),
        };
        let (proj, _w) = build_synthetic_project(
            &QualityTestRequest::Focus(s),
            &proj_ctx,
            &MachineProfile::default(),
        );
        let label_layer = proj
            .layers
            .iter()
            .find(|l| l.name == LABELS_LAYER_NAME)
            .expect("labels layer present");
        let vs = label_layer.entries[0]
            .vector_settings
            .as_ref()
            .expect("label vector settings");
        assert!(!vs.perforation_enabled, "default labels must not perforate");
    }

    #[test]
    fn material_test_uses_fill_operation() {
        let s = material_settings();
        let (layers, _, _) = generate_material_test(&s, None);
        for l in layers
            .iter()
            .filter(|l| l.name.starts_with(SAMPLES_LAYER_PREFIX))
        {
            assert_eq!(l.entries[0].operation, OperationType::Fill);
        }
    }

    #[test]
    fn synthetic_project_does_not_alias_caller_seed() {
        let mut original = make_seed();
        original.power_percent = 42.0;
        let proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::default(),
            user_origin: None,
            start_from: StartFromMode::default(),
            optimization: ProjectOptimization::default(),
            material_height_mm: None,
            seed_entry: original.clone(),
        };
        let (_proj, _w) = build_synthetic_project(
            &QualityTestRequest::Material(material_settings()),
            &proj_ctx,
            &MachineProfile::default(),
        );
        // The caller-supplied seed must remain untouched after generation.
        assert_eq!(proj_ctx.seed_entry.power_percent, 42.0);
    }

    #[test]
    fn synthetic_project_inherits_start_from_and_optimization() {
        use beambench_core::FinishPosition;
        let proj_ctx = ProjectContext {
            workspace: Workspace::default(),
            job_origin: AnchorPoint::Center,
            user_origin: Some((42.0, 7.5)),
            start_from: StartFromMode::UserOrigin,
            optimization: ProjectOptimization {
                finish_position: FinishPosition::CustomXY,
                finish_x: Some(123.0),
                finish_y: Some(45.0),
                ..Default::default()
            },
            material_height_mm: None,
            seed_entry: make_seed(),
        };
        let (proj, _w) = build_synthetic_project(
            &QualityTestRequest::Material(material_settings()),
            &proj_ctx,
            &MachineProfile::default(),
        );
        // Without these copies, transient Frame/Start drift away from the real job's anchor and
        // exported G-code finishes at the planner default instead of the user's chosen position.
        assert_eq!(proj.start_from, StartFromMode::UserOrigin);
        assert_eq!(proj.user_origin, Some((42.0, 7.5)));
        assert_eq!(proj.job_origin, AnchorPoint::Center);
        assert_eq!(proj.optimization.finish_position, FinishPosition::CustomXY);
        assert_eq!(proj.optimization.finish_x, Some(123.0));
        assert_eq!(proj.optimization.finish_y, Some(45.0));
    }
}
