//! The camera line-up from a lasered ring pattern: place the pattern on the
//! canvas, then fit the camera to the burned rings it sees.

use std::collections::HashMap;

use beambench_camera::camera_fit::{FIT_FAILED, PointPair, fit_camera};
use beambench_camera::pattern::PatternLayout;
use beambench_camera::pattern_alignment::alignment_from_fit;
use beambench_camera::pattern_detect::{
    MIN_NUMBERED_RINGS, PatternDetectError, ReferenceMarks, detect_with_marks,
};
use beambench_common::camera::{LensModel, bed_point_from_pixel, project_bed_point};
use beambench_common::{Bounds, CameraAlignment, Point2D, StartFromMode};
use beambench_core::object::{ObjectData, ShapeKind};
use beambench_core::vector::convert::object_to_world_vecpath;
use beambench_core::{
    LayerRef, MachineProfile, OperationType, PatternLayoutTag, Project, ProjectObject, Workspace,
};
use image::GrayImage;
use serde::Serialize;
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::ops::project::{
    append_generated_to_canvas, default_new_layer, galvo_connected,
    new_project_workspace_from_machine_profile,
};

pub const NO_PATTERN: &str = "Place the camera pattern on the canvas and burn it first.";
const BEFORE_BURN: &str =
    "Before burning the pattern, set Start From to Absolute Coords and turn off rotary.";
pub const NOT_ABSOLUTE: &str =
    "Set Start From to Absolute Coords and turn off rotary, then burn the pattern again.";
pub const PATTERN_EDITED: &str =
    "The camera pattern was changed on the canvas, so place it again and burn it.";
pub const AREA_OFF_BED: &str = "Enter a pattern width and height that fit on the work area.";
pub const AREA_TOO_SMALL: &str =
    "Make the pattern area bigger so the camera can see enough rings clearly.";
pub const PATTERN_OFF_BED: &str =
    "Move the camera pattern fully onto the work area, then burn it again.";
pub const FRAME_GONE: &str =
    "The camera picture is no longer available, so take the pictures again.";
pub const CAMERA_NOT_SELECTED: &str = "Select this camera first, then line it up.";
pub const LENS_TOO_WIDE: &str = "This camera's lens is too wide for the pattern line-up, so line it up by clicking points instead.";

/// The layer the pattern is placed on.
pub const LAYER_NAME: &str = "Camera pattern";

/// Fewest rings along each side of a pattern.
const MIN_RINGS_PER_SIDE: u32 = 7;
/// A camera picture usually shows more than the work area; without a saved
/// alignment the size of a pixel on the board is taken this much larger.
const CAPTURE_SCALE_MARGIN: f64 = 1.25;
/// Placed circles stay where the layout put them, as one piece, to within
/// this many millimetres.
const PLACEMENT_TOLERANCE_MM: f64 = 0.05;
/// Circle sizes and the pitch match the layout to within this fraction.
const SIZE_TOLERANCE: f64 = 0.01;

#[derive(Debug, Clone, Serialize)]
pub struct CameraPatternPlaced {
    pub project: Project,
    pub layer_id: LayerRef,
    pub ring_count: u32,
    /// Something to fix before the burn, told as information: the pattern
    /// is placed all the same.
    pub notice: Option<String>,
}

/// Put a ring pattern of `width_mm` x `height_mm` in the middle of the work
/// area, on its own line layer, sized so the camera can see its rings. On a
/// galvo laser it must also fit the field the laser reaches. A pattern placed before
/// is replaced, keeping its layer's power and speed.
pub fn place_camera_pattern(
    ctx: &ServiceContext,
    camera_id: Option<String>,
    width_mm: f64,
    height_mm: f64,
) -> ServiceResult<CameraPatternPlaced> {
    let _ = super::reconcile_active_profile_camera(ctx);
    let profile = super::active_profile(ctx)?;
    let open_workspace = ctx
        .project
        .lock()
        .map_err(|e| super::lock_err("project", e))?
        .as_ref()
        .map(|project| project.workspace.clone());
    let workspace =
        open_workspace.unwrap_or_else(|| new_project_workspace_from_machine_profile(&profile));
    let (bed_w, bed_h) = (workspace.bed_width_mm, workspace.bed_height_mm);
    // The laser's field is centred on the work area, as the pattern is.
    let (max_w, max_h) = if profile.firmware_type == "bsl" {
        (
            bed_w.min(profile.bed_width_mm),
            bed_h.min(profile.bed_height_mm),
        )
    } else {
        (bed_w, bed_h)
    };
    let fits = |size: f64, most: f64| size.is_finite() && size > 0.0 && size <= most + 1e-9;
    if !(fits(width_mm, max_w) && fits(height_mm, max_h)) {
        return Err(ServiceError::invalid_input(AREA_OFF_BED));
    }
    let layout = match camera_mm_per_px(ctx, &profile, camera_id.as_deref(), &workspace) {
        Some(mm_per_px) => PatternLayout::for_area_and_scale(width_mm, height_mm, mm_per_px),
        None => PatternLayout::for_area(width_mm, height_mm),
    }
    .filter(|layout| layout.cols >= MIN_RINGS_PER_SIDE && layout.rows >= MIN_RINGS_PER_SIDE)
    .ok_or_else(|| ServiceError::invalid_input(AREA_TOO_SMALL))?;

    let galvo = galvo_connected(ctx);
    let layer_count = ctx
        .project
        .lock()
        .map_err(|e| super::lock_err("project", e))?
        .as_ref()
        .map_or(0, |project| project.layers.len());
    let mut layer = default_new_layer(layer_count, LAYER_NAME, OperationType::Line, galvo);
    layer.camera_pattern = Some(PatternLayoutTag {
        key_count: Some(layout.keys().len() as u8),
        pitch_mm: layout.pitch_mm,
        cols: layout.cols,
        rows: layout.rows,
    });
    let layer_id = layer.id;
    let origin = ((bed_w - width_mm) / 2.0, (bed_h - height_mm) / 2.0);
    let mut objects = Vec::new();
    for ring in layout.rings() {
        let centre = (origin.0 + ring.center_mm.0, origin.1 + ring.center_mm.1);
        objects.push(circle(layer_id, centre, layout.ring_diameter_mm));
        if ring.key {
            objects.push(circle(layer_id, centre, layout.key_inner_diameter_mm));
        }
    }
    let ring_count = layout.cols * layout.rows;
    let mut generated = Project::new(LAYER_NAME);
    generated.workspace = workspace;
    generated.machine_profile_id = Some(profile.id);
    generated.machine_profile_snapshot = Some(profile.snapshot());
    generated.layers = vec![layer];
    generated.objects = objects;

    let (project, _) =
        append_generated_to_canvas(ctx, generated, LAYER_NAME, |project, generated| {
            // One pattern at a time, so an earlier one is not burned too. Its
            // power and speed, set for this material, carry over.
            let old: Vec<_> = project
                .layers
                .iter()
                .filter(|layer| layer.camera_pattern.is_some())
                .cloned()
                .collect();
            for layer in &old {
                project.remove_layer(layer.id);
            }
            if let (Some(old), Some(new)) = (old.last(), generated.layers.first_mut()) {
                new.entries = old.entries.clone();
                new.color_tag = old.color_tag.clone();
            }
        })?;
    let added = project
        .layers
        .iter()
        .find(|layer| layer.id == layer_id)
        .cloned()
        .ok_or_else(|| ServiceError::internal("The camera pattern layer was not added"))?;
    ctx.emit_event(
        "project.layer.added",
        json!({ "layer": crate::events::layer_summary(&added) }),
    );
    let notice = (!burns_where_placed(&profile, &project)).then(|| BEFORE_BURN.to_string());
    Ok(CameraPatternPlaced {
        project,
        layer_id,
        ring_count,
        notice,
    })
}

/// Whether a job of `project` burns where its circles are. A galvo laser
/// marks only at absolute positions; a gantry job from elsewhere, or around
/// a rotary, lands away from the circles.
fn burns_where_placed(profile: &MachineProfile, project: &Project) -> bool {
    let galvo = profile.galvo.is_some() || profile.firmware_type == "bsl";
    !profile.rotary_enabled && (galvo || project.start_from == StartFromMode::AbsoluteCoords)
}

fn circle(layer_id: LayerRef, centre: (f64, f64), diameter: f64) -> ProjectObject {
    let r = diameter / 2.0;
    ProjectObject::new(
        "Camera pattern ring",
        layer_id,
        Bounds::new(
            Point2D::new(centre.0 - r, centre.1 - r),
            Point2D::new(centre.0 + r, centre.1 + r),
        ),
        ObjectData::Shape {
            kind: ShapeKind::Ellipse,
            width: diameter,
            height: diameter,
            corner_radius: 0.0,
        },
    )
}

/// About how many millimetres of the board one camera pixel shows: from the
/// saved alignment when the camera has one (scaled to the picture size the
/// camera takes now), else from its picture size as if the picture just
/// spanned the work area, with a margin. `None` when nothing is known about
/// the camera.
fn camera_mm_per_px(
    ctx: &ServiceContext,
    profile: &MachineProfile,
    camera_id: Option<&str>,
    workspace: &Workspace,
) -> Option<f64> {
    let selected = profile.selected_camera_id.as_deref();
    let resolved_camera = camera_id.map(|id| {
        super::ensure_device(ctx, id)
            .map(|device| device.camera_id)
            .unwrap_or_else(|_| id.to_string())
    });
    let camera = resolved_camera.as_deref().or(selected)?;
    let usable = |value: f64| (value.is_finite() && value > 0.0).then_some(value);
    if resolved_camera
        .as_deref()
        .is_none_or(|id| Some(id) == selected)
        && let Some(alignment) = profile.camera_alignment.as_ref()
    {
        let scale = alignment.transform.scale;
        // The scale is per corrected picture pixel; per camera pixel it
        // grows with how much the correction shrinks the picture.
        let per_px = match (alignment.image_warp.as_ref(), alignment.image_width_px) {
            (Some(warp), Some(width)) if width > 0 => {
                scale * f64::from(warp.output_width_px) / f64::from(width)
            }
            _ => scale,
        };
        // That is per pixel of the picture size the alignment was made at;
        // a camera now set to take larger pictures has smaller pixels.
        let now = super::camera_dimensions_for_profile(ctx, profile, camera)
            .ok()
            .flatten();
        let per_px = match (alignment.image_width_px, now) {
            (Some(then), Some((now_width, _))) if then > 0 && now_width > 0 => {
                per_px * f64::from(then) / f64::from(now_width)
            }
            _ => per_px,
        };
        if let Some(per_px) = usable(per_px) {
            // A saved line-up covers the work area only, so its scale can
            // come out finer than the camera's real pixels. Never size the
            // rings smaller than a camera with no line-up would get.
            let unaligned = camera_dimensions_mm_per_px(now, workspace);
            return Some(unaligned.map_or(per_px, |floor| per_px.max(floor)));
        }
    }
    let size = if Some(camera) == selected {
        super::camera_dimensions_for_profile(ctx, profile, camera).ok()?
    } else {
        super::ensure_device(ctx, camera)
            .ok()
            .map(|device| (device.width_px, device.height_px))
    };
    camera_dimensions_mm_per_px(size, workspace)
}

/// Millimetres per pixel for a camera that sees the whole work area, with
/// room to spare for what it sees around it.
fn camera_dimensions_mm_per_px(size: Option<(u32, u32)>, workspace: &Workspace) -> Option<f64> {
    let size = size.filter(|size| size.0 > 0 && size.1 > 0)?;
    let spread = (workspace.bed_width_mm / f64::from(size.0))
        .max(workspace.bed_height_mm / f64::from(size.1));
    let per_px = spread * CAPTURE_SCALE_MARGIN;
    (per_px.is_finite() && per_px > 0.0).then_some(per_px)
}

/// Projected ring centres are transient preview data, never part of a saved alignment.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum PatternSolution {
    Aligned {
        alignment: Box<CameraAlignment>,
        pixels: Vec<(f64, f64)>,
    },
    Unoriented {
        found: usize,
        total: u32,
        can_mark: bool,
        centre: Option<(u32, u32)>,
    },
}

/// Fit the camera to the pattern burned from the canvas's camera pattern
/// layer, seen in `after_frame_id` (and, to tell the burn from the board,
/// `before_frame_id`). Returns the alignment without saving it.
pub fn solve_pattern_alignment(
    ctx: &ServiceContext,
    camera_id: Option<String>,
    after_frame_id: String,
    before_frame_id: Option<String>,
    marks: Option<ReferenceMarks>,
) -> ServiceResult<PatternSolution> {
    let _ = super::reconcile_active_profile_camera(ctx);
    let profile = super::active_profile(ctx)?;
    let selected = profile
        .selected_camera_id
        .clone()
        .ok_or_else(|| ServiceError::invalid_state("No camera selected on the active profile"))?;
    if let Some(id) = camera_id {
        let resolved = super::ensure_device(ctx, &id)
            .map(|device| device.camera_id)
            .unwrap_or(id);
        if resolved != selected {
            return Err(ServiceError::invalid_state(CAMERA_NOT_SELECTED));
        }
    }
    let camera_id = selected;
    super::ensure_device(ctx, &camera_id)?;
    let project = ctx
        .project
        .lock()
        .map_err(|e| super::lock_err("project", e))?
        .clone()
        .ok_or_else(|| ServiceError::invalid_state(NO_PATTERN))?;
    if !burns_where_placed(&profile, &project) {
        return Err(ServiceError::invalid_state(NOT_ABSOLUTE));
    }
    let (layout, canvas_rings) = rings_on_canvas(&project)?;
    let after = load_frame(ctx, &profile, &after_frame_id)?;
    // The before picture only helps tell the burn from the board. One that
    // is gone (pushed out by later pictures) is left out, not refused.
    let before = before_frame_id.and_then(|id| match load_frame(ctx, &profile, &id) {
        Ok(image) => Some(image),
        Err(_) => {
            tracing::info!("Camera pattern before picture is gone; lining up without it");
            None
        }
    });
    // The fit works in the coordinates the manual line-up uses: the work
    // area on a gantry; on a galvo laser the field, centred on the work area, as the
    // outline line-up places it.
    let workspace = (
        project.workspace.bed_width_mm,
        project.workspace.bed_height_mm,
    );
    let bsl = profile.firmware_type == "bsl";
    let (frame, shift) = if bsl {
        let field = (profile.bed_width_mm, profile.bed_height_mm);
        (
            field,
            ((field.0 - workspace.0) / 2.0, (field.1 - workspace.1) / 2.0),
        )
    } else {
        (workspace, (0.0, 0.0))
    };
    let size = after.dimensions();
    let (start_lens, follows_focus) = if bsl {
        let device = super::ensure_device(ctx, &camera_id)?;
        (
            super::bsl_lens::for_capture(&profile, &camera_id, &device.display_name, size)?,
            device.display_name == super::bsl_lens::FACTORY_CAMERA,
        )
    } else {
        (None, false)
    };
    let solve = |reference: Option<&GrayImage>| {
        let found = match detect_with_marks(&after, reference, &layout, marks) {
            Ok(rings) => rings,
            Err(PatternDetectError::KeyRingsNotFound { found, centre }) => {
                return Ok(PatternSolution::Unoriented {
                    found,
                    total: layout.rows * layout.cols,
                    can_mark: found >= MIN_NUMBERED_RINGS,
                    centre,
                });
            }
            Err(error) => return Err(ServiceError::invalid_state(error.to_string())),
        };

        let pairs: Vec<PointPair> = found
            .iter()
            .filter_map(|ring| {
                let canvas = canvas_rings.get(&ring.index)?;
                Some(PointPair {
                    pixel: ring.center_px,
                    bed_mm: (canvas.0 + shift.0, canvas.1 + shift.1),
                })
            })
            .collect();
        let fit =
            fit_camera(&pairs, size, start_lens).map_err(|reason| plain_fit_error(&reason))?;
        let kept = kept_pairs(&fit, &pairs);
        let area = measured_area(&kept);
        let inside = area[0] >= -1e-6
            && area[1] >= -1e-6
            && area[0] + area[2] <= frame.0 + 1e-6
            && area[1] + area[3] <= frame.1 + 1e-6;
        if !inside {
            return Err(ServiceError::invalid_state(PATTERN_OFF_BED));
        }
        let mut alignment = alignment_from_fit(&fit, area, kept.len() as u32, size, frame)
            .map_err(|reason| plain_fit_error(&reason))?;
        if bsl {
            alignment.centered_bed_mm = Some([frame.0, frame.1]);
            if let Some(model) = alignment.pattern_fit.as_mut() {
                model.constant_working_distance = Some(follows_focus);
                model.factory_lens = start_lens.map(LensModel::Pinhole) == Some(fit.lens);
            }
        }
        super::validate_camera_alignment(&alignment).map_err(plain_validation_error)?;
        // Verify the proposed mapping against the photo. Marking the detected
        // pixels themselves would look perfect even for a poor fit.
        let pixels = kept
            .iter()
            .map(|pair| project_bed_point(&fit.lens, &fit.pose, pair.bed_mm))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| ServiceError::invalid_state(FIT_FAILED))?;
        tracing::info!(
            rings = pairs.len(),
            dropped = fit.dropped_points,
            typical_error_mm = fit.typical_error_mm,
            worst_error_mm = fit.worst_error_mm,
            "Camera lined up from a lasered pattern"
        );
        ctx.emit_event(
            "camera.alignment.solved",
            json!({
                "camera_id": camera_id,
                "profile_id": profile.id,
                "quality_score": alignment.quality_score,
                "point_count": kept.len(),
            }),
        );
        Ok(PatternSolution::Aligned {
            alignment: Box::new(alignment),
            pixels,
        })
    };

    // Subtraction can hide rings or leave a biased set whose lens correction
    // fails validation. Retry the entire measurement on the same photo alone.
    let first = solve(before.as_ref());
    if before.is_none() || matches!(first, Ok(PatternSolution::Aligned { .. })) {
        return first;
    }
    let second = solve(None);
    // If neither fit works, prefer the grid that supports guided recovery.
    let rank = |result: &ServiceResult<PatternSolution>| match result {
        Ok(PatternSolution::Aligned { .. }) => (3, 0),
        Ok(PatternSolution::Unoriented {
            found,
            centre: Some(_),
            ..
        }) => (2, *found),
        Ok(PatternSolution::Unoriented { found, .. }) => (1, *found),
        Err(_) => (0, 0),
    };
    if rank(&second) > rank(&first) {
        second
    } else {
        first
    }
}

fn load_frame(
    ctx: &ServiceContext,
    profile: &MachineProfile,
    handle_id: &str,
) -> ServiceResult<GrayImage> {
    let frame = super::frame_by_id(ctx, profile.id, handle_id)?
        .ok_or_else(|| ServiceError::invalid_state(FRAME_GONE))?;
    image::open(&frame.file_path)
        .map(|image| image.to_luma8())
        .map_err(|_| ServiceError::invalid_state(FRAME_GONE))
}

/// The pairs the fit kept: it leaves out the ones that fit its camera worst.
fn kept_pairs(
    fit: &beambench_camera::camera_fit::CameraFit,
    pairs: &[PointPair],
) -> Vec<PointPair> {
    let error = |pair: &PointPair| {
        bed_point_from_pixel(&fit.lens, &fit.pose, pair.pixel)
            .map(|seen| (seen.0 - pair.bed_mm.0).hypot(seen.1 - pair.bed_mm.1))
            .filter(|e| e.is_finite())
            .unwrap_or(f64::INFINITY)
    };
    let mut ranked: Vec<(f64, PointPair)> = pairs.iter().map(|p| (error(p), *p)).collect();
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    ranked.truncate(pairs.len().saturating_sub(fit.dropped_points));
    ranked.into_iter().map(|(_, pair)| pair).collect()
}

/// x, y, width and height of the box around the pairs' bed positions.
fn measured_area(pairs: &[PointPair]) -> [f64; 4] {
    let (mut min, mut max) = (
        (f64::INFINITY, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for pair in pairs {
        min = (min.0.min(pair.bed_mm.0), min.1.min(pair.bed_mm.1));
        max = (max.0.max(pair.bed_mm.0), max.1.max(pair.bed_mm.1));
    }
    [min.0, min.1, max.0 - min.0, max.1 - min.1]
}

/// Canvas positions of the rings, by ring index.
type RingPositions = HashMap<(i32, i32), (f64, f64)>;

/// The ring positions of the camera pattern layer as the circles lie now,
/// by ring index, and the layout they were placed from. The layer may have
/// been moved, turned or mirrored as a whole; any other change is refused.
fn rings_on_canvas(project: &Project) -> ServiceResult<(PatternLayout, RingPositions)> {
    let edited = || ServiceError::invalid_state(PATTERN_EDITED);
    let mut tagged = project
        .layers
        .iter()
        .filter(|layer| layer.camera_pattern.is_some());
    let layer = tagged
        .next()
        .ok_or_else(|| ServiceError::invalid_state(NO_PATTERN))?;
    if tagged.next().is_some() {
        return Err(edited());
    }
    let tag = layer.camera_pattern.ok_or_else(edited)?;
    let layout = PatternLayout::from_grid(tag.pitch_mm, tag.cols, tag.rows)
        .and_then(|grid| grid.with_key_count(tag.key_count.unwrap_or(3)))
        .ok_or_else(edited)?;
    let pitch = layout.pitch_mm;
    let matches = |value: f64, expected: f64| (value - expected).abs() <= SIZE_TOLERANCE * expected;

    // Every object on the layer is a ring or a key's inner ring. A group
    // only gathers them; its children are objects of their own.
    let (mut outer, mut inner) = (Vec::new(), Vec::new());
    for object in project
        .objects
        .iter()
        .filter(|o| o.layer_id == layer.id && !matches!(o.data, ObjectData::Group { .. }))
    {
        let path = object_to_world_vecpath(object).ok_or_else(edited)?;
        let bounds = path
            .visual_bounds()
            .or_else(|| path.bounds())
            .ok_or_else(edited)?;
        let (w, h) = (bounds.width(), bounds.height());
        let centre = (
            (bounds.min.x + bounds.max.x) / 2.0,
            (bounds.min.y + bounds.max.y) / 2.0,
        );
        if !matches(w, h) {
            return Err(edited());
        }
        let diameter = (w + h) / 2.0;
        if matches(diameter, layout.ring_diameter_mm) {
            outer.push(centre);
        } else if matches(diameter, layout.key_inner_diameter_mm) {
            inner.push(centre);
        } else {
            return Err(edited());
        }
    }
    let key_count = layout.keys().len();
    if outer.len() != (layout.cols * layout.rows) as usize || inner.len() != key_count {
        return Err(edited());
    }
    let distance = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let mut keys = Vec::new();
    for &centre in &inner {
        let mut around = outer
            .iter()
            .filter(|&&ring| distance(ring, centre) <= PLACEMENT_TOLERANCE_MM);
        let ring = *around.next().ok_or_else(edited)?;
        if around.next().is_some() {
            return Err(edited());
        }
        keys.push(ring);
    }
    // Keys (0, 0), (1, 0) and (0, 2): one pitch and two pitches apart.
    let near = |d: f64, expected: f64| (d - expected).abs() <= PLACEMENT_TOLERANCE_MM;
    let n = keys.len();
    let (middle, along, down) = (0..n * n * n)
        .map(|k| (k / (n * n), k / n % n, k % n))
        .filter(|&(a, b, c)| a != b && b != c && a != c)
        .map(|(a, b, c)| (keys[a], keys[b], keys[c]))
        .find(|&(m, a, d)| near(distance(m, a), pitch) && near(distance(m, d), 2.0 * pitch))
        .ok_or_else(edited)?;
    let u = ((along.0 - middle.0) / pitch, (along.1 - middle.1) / pitch);
    let v = (
        (down.0 - middle.0) / (2.0 * pitch),
        (down.1 - middle.1) / (2.0 * pitch),
    );
    if (u.0 * v.0 + u.1 * v.1).abs() > SIZE_TOLERANCE {
        return Err(edited());
    }
    // Each ring sits on the grid the keys span, once.
    let (half_cols, half_rows) = ((layout.cols / 2) as i32, (layout.rows / 2) as i32);
    let mut rings = HashMap::with_capacity(outer.len());
    for &centre in &outer {
        let offset = ((centre.0 - middle.0) / pitch, (centre.1 - middle.1) / pitch);
        let i = (offset.0 * u.0 + offset.1 * u.1).round() as i32;
        let j = (offset.0 * v.0 + offset.1 * v.1).round() as i32;
        let expected = (
            middle.0 + pitch * (f64::from(i) * u.0 + f64::from(j) * v.0),
            middle.1 + pitch * (f64::from(i) * u.1 + f64::from(j) * v.1),
        );
        if i.abs() > half_cols
            || j.abs() > half_rows
            || distance(centre, expected) > PLACEMENT_TOLERANCE_MM
            || rings.insert((i, j), centre).is_some()
        {
            return Err(edited());
        }
    }
    // A correct count and central L alone cannot rule out a misplaced
    // backup ring. Each expected key must have its own inner circle.
    if !layout
        .keys()
        .iter()
        .all(|index| rings.get(index).is_some_and(|ring| keys.contains(ring)))
    {
        return Err(edited());
    }
    Ok((layout, rings))
}

/// A fit that could not be turned into an alignment, told in one plain
/// sentence with what to do. The technical reason goes to the log.
fn plain_fit_error(reason: &str) -> ServiceError {
    tracing::warn!(%reason, "Camera pattern line-up could not be fitted");
    ServiceError::invalid_state(FIT_FAILED)
}

/// Validation refuses only what the canvas cannot draw. A lens model that
/// does not reach the picture's corners is told as a lens too wide for this
/// line-up; anything else as a pattern the camera could not be lined up from.
fn plain_validation_error(error: ServiceError) -> ServiceError {
    if error.message.contains("Unstable camera lens correction") {
        ServiceError::invalid_state(LENS_TOO_WIDE)
    } else {
        ServiceError::invalid_state(FIT_FAILED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::camera::bsl_lens::{FACTORY_CAMERA, made_up_calibration, parse_factory};
    use crate::ops::camera::{
        SaveCameraFrameBytesInput, get_camera_alignment, save_camera_alignment,
        save_camera_frame_bytes,
    };
    use beambench_camera::pattern::PatternLayout;
    use beambench_camera::test_render::{RenderOptions, render_pattern};
    use beambench_common::camera::{CameraPose, LensModel, PinholeLens, project_bed_point};
    use beambench_common::{
        CameraAlignmentSource, CameraBackendKind, CameraDeviceInfo, CameraFrameHandle,
        SimilarityTransform, StartFromMode,
    };
    use beambench_core::galvo::GalvoProfileSettings;
    use beambench_core::object::{ObjectData, ShapeKind};
    use beambench_core::{AppSettings, Layer, MachineProfile, OperationType, Workspace};
    use image::GrayImage;

    const CAMERA: &str = "cam-pattern";
    const BSL_CAMERA: &str = "cam-bsl";
    const SIZE: (u32, u32) = (1280, 960);

    /// A machine, its open project and the true camera that sees its bed.
    /// `shift` takes a canvas position to the bed the camera sees: zero on a
    /// gantry, the field centring on a galvo laser.
    struct Bench {
        ctx: ServiceContext,
        lens: LensModel,
        pose: CameraPose,
        shift: (f64, f64),
        workspace: (f64, f64),
    }

    fn device(id: &str, name: &str) -> CameraDeviceInfo {
        CameraDeviceInfo {
            camera_id: id.to_string(),
            display_name: name.to_string(),
            backend_kind: CameraBackendKind::MockSnapshot,
            available: true,
            width_px: SIZE.0,
            height_px: SIZE.1,
            status_text: "Ready".to_string(),
            legacy_camera_ids: Vec::new(),
        }
    }

    fn context(profile: MachineProfile, workspace: (f64, f64)) -> ServiceContext {
        let mut settings = AppSettings::default();
        settings.active_profile_id = Some(profile.id);
        settings.machine_profiles.push(profile);
        let ctx = ServiceContext::with_settings(settings);
        *ctx.camera_devices_override.lock().unwrap() = Some(vec![
            device(CAMERA, "Pattern Camera"),
            device(BSL_CAMERA, FACTORY_CAMERA),
        ]);
        let mut project = Project::new("Line-up");
        project.workspace = Workspace {
            bed_width_mm: workspace.0,
            bed_height_mm: workspace.1,
            ..Workspace::default()
        };
        project.start_from = StartFromMode::AbsoluteCoords;
        *ctx.project.lock().unwrap() = Some(project);
        ctx
    }

    /// Rotation vector of a rotation matrix under 180 degrees.
    fn rotation_vector(r: [[f64; 3]; 3]) -> [f64; 3] {
        let v = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]];
        let s = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let angle = s.atan2(r[0][0] + r[1][1] + r[2][2] - 1.0);
        if s < 1e-15 {
            return [0.0; 3];
        }
        v.map(|x| x / s * angle)
    }

    fn multiply(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
        let mut out = [[0.0; 3]; 3];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, value) in row.iter_mut().enumerate() {
                *value = (0..3).map(|k| a[i][k] * b[k][j]).sum();
            }
        }
        out
    }

    /// A camera `distance_mm` from `target` (bed mm), tilted `tilt_deg` off
    /// square to the bed. Over the board is the negative z side, so the
    /// picture is not mirrored.
    fn look_at(target: (f64, f64), distance_mm: f64, tilt_deg: f64) -> CameraPose {
        let (tilt, azimuth) = (tilt_deg.to_radians(), 30f64.to_radians());
        let c = [
            target.0 + distance_mm * tilt.sin() * azimuth.cos(),
            target.1 + distance_mm * tilt.sin() * azimuth.sin(),
            -distance_mm * tilt.cos(),
        ];
        let normalize = |v: [f64; 3]| {
            let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|x| x / n)
        };
        let z = normalize([target.0 - c[0], target.1 - c[1], -c[2]]);
        let a = [3f64.to_radians().cos(), 3f64.to_radians().sin(), 0.0];
        let dot = a[0] * z[0] + a[1] * z[1] + a[2] * z[2];
        let x = normalize([a[0] - dot * z[0], a[1] - dot * z[1], a[2] - dot * z[2]]);
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        let r = [x, y, z];
        let mut pose = CameraPose {
            rotation: rotation_vector(r),
            translation_mm: [0.0; 3],
        };
        for (row, t) in pose.translation_mm.iter_mut().enumerate() {
            *t = -(r[row][0] * c[0] + r[row][1] * c[1] + r[row][2] * c[2]);
        }
        pose
    }

    fn gantry() -> Bench {
        let profile = MachineProfile {
            name: "Gantry".into(),
            bed_width_mm: 320.0,
            bed_height_mm: 240.0,
            selected_camera_id: Some(CAMERA.into()),
            ..MachineProfile::default()
        };
        Bench {
            ctx: context(profile, (320.0, 240.0)),
            lens: LensModel::Pinhole(PinholeLens {
                focal_px: [1000.0, 1000.0],
                center_px: [652.0, 471.0],
                distortion: [-0.08, 0.03, 0.0005, -0.0003, 0.0],
            }),
            pose: look_at((160.0, 120.0), 320.0, 8.0),
            shift: (0.0, 0.0),
            workspace: (320.0, 240.0),
        }
    }

    /// A galvo laser whose project is wider than its 170 mm field, so the field sits
    /// in the middle of the canvas, with the factory calibration saved.
    fn bsl() -> Bench {
        let profile = MachineProfile {
            name: "Galvo laser".into(),
            firmware_type: "bsl".into(),
            bed_width_mm: 170.0,
            bed_height_mm: 170.0,
            galvo: Some(GalvoProfileSettings {
                field_width_mm: 170.0,
                field_height_mm: 170.0,
                ..Default::default()
            }),
            selected_camera_id: Some(BSL_CAMERA.into()),
            ..MachineProfile::default()
        };
        let path = crate::ops::bsl_setup::camera_calibration_path(profile.id).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, made_up_calibration(false)).unwrap();
        let factory = parse_factory(&made_up_calibration(false)).unwrap();
        Bench {
            ctx: context(profile, (190.0, 190.0)),
            lens: LensModel::Pinhole(factory.lens),
            pose: look_at((85.0, 85.0), 190.0, 5.0),
            shift: (-10.0, -10.0),
            workspace: (190.0, 190.0),
        }
    }

    fn project(ctx: &ServiceContext) -> Project {
        ctx.project.lock().unwrap().clone().unwrap()
    }

    fn pattern_layer(project: &Project) -> Layer {
        let found: Vec<&Layer> = project
            .layers
            .iter()
            .filter(|layer| layer.camera_pattern.is_some())
            .collect();
        assert_eq!(found.len(), 1);
        found[0].clone()
    }

    /// World centre and diameter of each circle on the pattern layer.
    fn circles(project: &Project) -> Vec<((f64, f64), f64)> {
        let layer = pattern_layer(project);
        project
            .objects
            .iter()
            .filter(|object| object.layer_id == layer.id)
            .filter(|object| !matches!(object.data, ObjectData::Group { .. }))
            .map(|object| {
                assert!(matches!(
                    object.data,
                    ObjectData::Shape {
                        kind: ShapeKind::Ellipse,
                        ..
                    }
                ));
                let path =
                    beambench_core::vector::convert::object_to_world_vecpath(object).unwrap();
                let b = path.visual_bounds().or_else(|| path.bounds()).unwrap();
                (
                    ((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0),
                    (b.width() + b.height()) / 2.0,
                )
            })
            .collect()
    }

    fn layout_of(project: &Project) -> PatternLayout {
        let tag = pattern_layer(project).camera_pattern.unwrap();
        PatternLayout::from_grid(tag.pitch_mm, tag.cols, tag.rows)
            .unwrap()
            .with_key_count(tag.key_count.unwrap_or(3))
            .unwrap()
    }

    /// Canvas centres of the outer circles, the keys' found by their inner circle.
    fn key_centres(project: &Project) -> Vec<(f64, f64)> {
        let layout = layout_of(project);
        circles(project)
            .into_iter()
            .filter(|(_, d)| (d - layout.key_inner_diameter_mm).abs() < 0.01)
            .map(|(c, _)| c)
            .collect()
    }

    fn png(image: &GrayImage) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(image.clone())
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn save_frame(bench: &Bench, camera: &str, image: &GrayImage) -> CameraFrameHandle {
        save_camera_frame_bytes(
            &bench.ctx,
            SaveCameraFrameBytesInput {
                camera_id: camera.into(),
                image_data: png(image),
                width_px: image.width(),
                height_px: image.height(),
                media_type: "image/png".into(),
            },
        )
        .unwrap()
    }

    /// The camera pictures of the pattern as it now lies on the canvas,
    /// burned where its circles are: (after, before).
    fn burn(bench: &Bench) -> (GrayImage, GrayImage) {
        burn_with(bench, &RenderOptions::default())
    }

    /// `burn` on a board rendered with `options`.
    fn burn_with(bench: &Bench, options: &RenderOptions) -> (GrayImage, GrayImage) {
        let project = project(&bench.ctx);
        let layout = layout_of(&project);
        let keys = key_centres(&project);
        let rings: Vec<(f64, f64)> = circles(&project)
            .into_iter()
            .filter(|(_, d)| (d - layout.ring_diameter_mm).abs() < 0.01)
            .map(|(c, _)| c)
            .collect();
        let near = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1) < 1e-6;
        let key_rings: Vec<(f64, f64)> = rings
            .iter()
            .copied()
            .filter(|&c| keys.iter().any(|&k| near(c, k)))
            .collect();
        // Ring (0, 0) is the key one pitch from one key and two from the other.
        let pitch = layout.pitch_mm;
        let distance = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
        let middle = *key_rings
            .iter()
            .find(|&&k| {
                let mut d: Vec<f64> = key_rings.iter().map(|&o| distance(k, o)).collect();
                d.sort_by(f64::total_cmp);
                (d[1] - pitch).abs() < 0.01 && (d[2] - 2.0 * pitch).abs() < 0.01
            })
            .unwrap();
        let next = *key_rings
            .iter()
            .find(|&&k| (distance(k, middle) - pitch).abs() < 0.01)
            .unwrap();
        // The pattern's own frame, with ring (0, 0) at the layout's middle,
        // turned and shifted to where the circles are on the bed.
        let angle = (next.1 - middle.1).atan2(next.0 - middle.0);
        let (sin, cos) = angle.sin_cos();
        let local_middle = (
            f64::from(layout.cols) * pitch / 2.0,
            f64::from(layout.rows) * pitch / 2.0,
        );
        let bed_middle = (middle.0 + bench.shift.0, middle.1 + bench.shift.1);
        let d = (
            bed_middle.0 - (cos * local_middle.0 - sin * local_middle.1),
            bed_middle.1 - (sin * local_middle.0 + cos * local_middle.1),
        );
        let turn = [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]];
        let r = bench.pose.rotation_matrix();
        let t = bench.pose.translation_mm;
        let mut pose = CameraPose {
            rotation: rotation_vector(multiply(r, turn)),
            translation_mm: [0.0; 3],
        };
        for (row, value) in pose.translation_mm.iter_mut().enumerate() {
            *value = r[row][0] * d.0 + r[row][1] * d.1 + t[row];
        }
        render_pattern(&layout, &bench.lens, &pose, (0.0, 0.0), SIZE, options)
    }

    /// A plain board, like cardboard, where the after picture alone shows the
    /// rings. On strongly grained wood only the before picture tells them apart.
    fn plain_board() -> RenderOptions {
        RenderOptions {
            grain: 0.03,
            ..RenderOptions::default()
        }
    }

    /// The canvas mapping: lens correction, radial division, homography,
    /// output pixels, the similarity transform, then the shift that centres
    /// a field on the work area.
    fn on_canvas(
        alignment: &CameraAlignment,
        workspace: (f64, f64),
        pixel: (f64, f64),
    ) -> (f64, f64) {
        let warp = alignment.image_warp.as_ref().unwrap();
        let (w, h) = (
            f64::from(alignment.image_width_px.unwrap()),
            f64::from(alignment.image_height_px.unwrap()),
        );
        let pixel = match (warp.pinhole_lens, warp.fisheye_lens) {
            (Some(lens), None) => lens.undistort_pixel(pixel).unwrap(),
            (None, Some(lens)) => lens.undistort_pixel(pixel).unwrap(),
            _ => pixel,
        };
        let x = pixel.0 * 2.0 / w - 1.0;
        let y = pixel.1 * 2.0 / h - 1.0;
        let denominator = 1.0 + warp.radial_coefficient * (x * x + y * y);
        let (rx, ry) = (x / denominator, y / denominator);
        let m = &warp.homography;
        let q = m[6] * rx + m[7] * ry + m[8];
        let out = (
            ((m[0] * rx + m[1] * ry + m[2]) / q + 1.0) * f64::from(warp.output_width_px) / 2.0,
            ((m[3] * rx + m[4] * ry + m[5]) / q + 1.0) * f64::from(warp.output_height_px) / 2.0,
        );
        let t = &alignment.transform;
        let (sin, cos) = t.rotation_deg.to_radians().sin_cos();
        let offset = alignment.centered_bed_mm.map_or((0.0, 0.0), |[fw, fh]| {
            ((workspace.0 - fw) / 2.0, (workspace.1 - fh) / 2.0)
        });
        (
            t.scale * (cos * out.0 - sin * out.1) + t.translation_x + offset.0,
            t.scale * (sin * out.0 + cos * out.1) + t.translation_y + offset.1,
        )
    }

    /// Worst distance, in mm, between each ring's circle on the canvas and
    /// where the overlay draws the camera's view of the burned ring.
    fn worst_overlay_error(bench: &Bench, alignment: &CameraAlignment) -> f64 {
        let project = project(&bench.ctx);
        let layout = layout_of(&project);
        circles(&project)
            .into_iter()
            .filter(|(_, d)| (d - layout.ring_diameter_mm).abs() < 0.01)
            .map(|(c, _)| {
                let bed = (c.0 + bench.shift.0, c.1 + bench.shift.1);
                let pixel = project_bed_point(&bench.lens, &bench.pose, bed).unwrap();
                let seen = on_canvas(alignment, bench.workspace, pixel);
                (seen.0 - c.0).hypot(seen.1 - c.1)
            })
            .fold(0.0, f64::max)
    }

    fn solve_pattern_alignment(
        ctx: &ServiceContext,
        camera: Option<String>,
        after: String,
        before: Option<String>,
    ) -> ServiceResult<CameraAlignment> {
        match super::solve_pattern_alignment(ctx, camera, after, before, None)? {
            PatternSolution::Aligned { alignment, pixels } => {
                assert_eq!(
                    alignment.pattern_fit.as_ref().unwrap().point_count as usize,
                    pixels.len()
                );
                // Verification dots should show the proposed placement of
                // design centres, not simply echo the measured pixels.
                let project = project(ctx);
                let (_, rings) = rings_on_canvas(&project).unwrap();
                let workspace = (
                    project.workspace.bed_width_mm,
                    project.workspace.bed_height_mm,
                );
                for pixel in pixels {
                    let (x, y) = on_canvas(&alignment, workspace, pixel);
                    assert!(
                        rings
                            .values()
                            .any(|&(cx, cy)| (cx - x).hypot(cy - y) < 0.01)
                    );
                }
                Ok(*alignment)
            }
            other => panic!("Expected a solved pattern, got {other:?}"),
        }
    }

    fn line_up(bench: &Bench, camera: &str) -> ServiceResult<CameraAlignment> {
        let (after, before) = burn(bench);
        let before = save_frame(bench, camera, &before);
        let after = save_frame(bench, camera, &after);
        solve_pattern_alignment(&bench.ctx, None, after.handle_id, Some(before.handle_id))
    }

    fn saved_alignment() -> CameraAlignment {
        CameraAlignment {
            transform: SimilarityTransform {
                scale: 0.25,
                rotation_deg: 0.0,
                translation_x: 0.0,
                translation_y: 0.0,
            },
            image_warp: None,
            image_width_px: Some(SIZE.0),
            image_height_px: Some(SIZE.1),
            rmse_mm: 0.1,
            quality_score: 0.9,
            solved_at: "2026-12-11T00:00:00Z".into(),
            centered_bed_mm: None,
            source: CameraAlignmentSource::SolvedPoints,
            pattern_fit: None,
        }
    }

    #[test]
    fn places_one_tagged_layer_with_a_circle_per_ring() {
        let bench = gantry();
        let before = project(&bench.ctx);
        let placed = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let project = project(&bench.ctx);
        assert_eq!(placed.project.layers.len(), before.layers.len() + 1);
        assert_eq!(project.layers.len(), before.layers.len() + 1);
        let layer = pattern_layer(&project);
        assert_eq!(layer.id, placed.layer_id);
        assert_eq!(layer.name, LAYER_NAME);
        // The camera shows the 320 mm bed over 1280 pixels: 0.25 mm per
        // pixel, 0.3125 with the margin, so a 16 mm pitch.
        let tag = layer.camera_pattern.unwrap();
        assert_eq!((tag.pitch_mm, tag.cols, tag.rows), (16.0, 13, 9));
        assert_eq!(placed.ring_count, 13 * 9);
        let fresh = Layer::new_single_entry("x", OperationType::Line);
        let entry = layer.primary_entry();
        assert_eq!(entry.operation, OperationType::Line);
        assert_eq!(entry.power_percent, fresh.primary_entry().power_percent);
        assert_eq!(entry.speed_mm_min, fresh.primary_entry().speed_mm_min);

        let circles = circles(&project);
        assert_eq!(tag.key_count, Some(6));
        assert_eq!(circles.len(), 13 * 9 + 6);
        let outer: Vec<_> = circles
            .iter()
            .filter(|(_, d)| (d - 6.4).abs() < 1e-6)
            .collect();
        let inner: Vec<_> = circles
            .iter()
            .filter(|(_, d)| (d - 3.2).abs() < 1e-6)
            .collect();
        assert_eq!((outer.len(), inner.len()), (13 * 9, 6));
        for (centre, _) in &inner {
            assert!(
                outer
                    .iter()
                    .any(|(c, _)| (c.0 - centre.0).hypot(c.1 - centre.1) < 1e-9)
            );
        }
        // Centred on the work area.
        let n = outer.len() as f64;
        let mean = outer
            .iter()
            .fold((0.0, 0.0), |s, (c, _)| (s.0 + c.0 / n, s.1 + c.1 / n));
        assert!((mean.0 - 160.0).abs() < 1e-9 && (mean.1 - 120.0).abs() < 1e-9);
        // One undo step takes it away again.
        crate::ops::project::undo_project(&bench.ctx).unwrap();
        assert_eq!(project_layers(&bench.ctx), before.layers.len());
    }

    fn project_layers(ctx: &ServiceContext) -> usize {
        project(ctx).layers.len()
    }

    #[test]
    fn without_an_open_project_the_pattern_opens_as_a_new_one() {
        let bench = gantry();
        *bench.ctx.project.lock().unwrap() = None;
        let placed = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let project = project(&bench.ctx);
        assert_eq!(project, placed.project);
        assert_eq!(project.layers.len(), 1);
        assert_eq!(project.start_from, StartFromMode::AbsoluteCoords);
        assert_eq!(
            (
                project.workspace.bed_width_mm,
                project.workspace.bed_height_mm
            ),
            (320.0, 240.0)
        );
        assert_eq!(circles(&project).len(), 13 * 9 + 6);
    }

    #[test]
    fn sizes_the_rings_for_what_the_camera_sees() {
        let bench = gantry();
        // A saved alignment says 0.4 mm per pixel: a 20 mm pitch, no margin.
        let mut alignment = saved_alignment();
        alignment.transform.scale = 0.4;
        save_camera_alignment(&bench.ctx, None, alignment).unwrap();
        let placed = place_camera_pattern(&bench.ctx, None, 300.0, 200.0).unwrap();
        let tag = pattern_layer(&placed.project).camera_pattern.unwrap();
        assert_eq!((tag.pitch_mm, tag.cols, tag.rows), (20.0, 15, 9));

        // At 0.6 mm per pixel a 30 mm pitch leaves fewer than 7 rings down.
        let mut alignment = saved_alignment();
        alignment.transform.scale = 0.6;
        save_camera_alignment(&bench.ctx, None, alignment).unwrap();
        let before = project(&bench.ctx);
        let error = place_camera_pattern(&bench.ctx, None, 300.0, 200.0).unwrap_err();
        assert_eq!(error.message, AREA_TOO_SMALL);
        assert_eq!(project(&bench.ctx), before);
    }

    #[test]
    fn refuses_sizes_that_do_not_fit_the_work_area() {
        let bench = gantry();
        let before = project(&bench.ctx);
        for (w, h) in [
            (f64::NAN, 100.0),
            (100.0, f64::INFINITY),
            (0.0, 100.0),
            (-100.0, 100.0),
            (321.0, 100.0),
            (100.0, 241.0),
        ] {
            let error = place_camera_pattern(&bench.ctx, None, w, h).unwrap_err();
            assert_eq!(error.message, AREA_OFF_BED, "{w} x {h}");
        }
        let error = place_camera_pattern(&bench.ctx, None, 50.0, 50.0).unwrap_err();
        assert_eq!(error.message, AREA_TOO_SMALL);
        assert_eq!(project(&bench.ctx), before);
    }

    #[test]
    fn placing_again_replaces_the_pattern_and_keeps_its_power_and_speed() {
        let bench = gantry();
        let first = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        {
            let mut guard = bench.ctx.project.lock().unwrap();
            let layer = guard
                .as_mut()
                .unwrap()
                .layers
                .iter_mut()
                .find(|layer| layer.id == first.layer_id)
                .unwrap();
            layer.primary_entry_mut().power_percent = 7.0;
            layer.primary_entry_mut().speed_mm_min = 4321.0;
        }
        let second = place_camera_pattern(&bench.ctx, None, 300.0, 200.0).unwrap();
        let layer = pattern_layer(&second.project);
        assert_eq!(layer.id, second.layer_id);
        assert_ne!(layer.id, first.layer_id);
        assert_eq!(layer.primary_entry().power_percent, 7.0);
        assert_eq!(layer.primary_entry().speed_mm_min, 4321.0);
        assert!(
            second
                .project
                .objects
                .iter()
                .all(|object| object.layer_id != first.layer_id)
        );
    }

    #[test]
    fn lines_up_from_a_burned_pattern_on_a_gantry_profile() {
        let bench = gantry();
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let alignment = line_up(&bench, CAMERA).unwrap();
        let worst = worst_overlay_error(&bench, &alignment);
        let fit = alignment.pattern_fit.clone().unwrap();
        println!(
            "gantry: worst overlay error {worst:.4} mm, fit typical {:.4} worst {:.4}, {} rings, area {:?}",
            fit.typical_error_mm, fit.worst_error_mm, fit.point_count, fit.measured_area_mm
        );
        assert!(worst < 0.25, "{worst}");
        assert_eq!(alignment.source, CameraAlignmentSource::Pattern);
        assert_eq!(alignment.centered_bed_mm, None);
        assert_eq!(fit.point_count, 13 * 9);
        // The area the rings cover: 12 and 8 pitches around the middle.
        let [x, y, w, h] = fit.measured_area_mm;
        assert!(
            (x - 64.0).abs() < 1e-9 && (y - 56.0).abs() < 1e-9,
            "{x} {y}"
        );
        assert!(
            (w - 192.0).abs() < 1e-9 && (h - 128.0).abs() < 1e-9,
            "{w} {h}"
        );
        // Nothing is saved until the dialog saves it, and then it is accepted.
        assert_eq!(get_camera_alignment(&bench.ctx).unwrap(), None);
        save_camera_alignment(&bench.ctx, None, alignment.clone()).unwrap();
        assert_eq!(get_camera_alignment(&bench.ctx).unwrap(), Some(alignment));
    }

    #[test]
    fn lines_up_from_a_burned_pattern_on_a_bsl_profile() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let bench = bsl();
        place_camera_pattern(&bench.ctx, None, 150.0, 150.0).unwrap();
        let alignment = line_up(&bench, BSL_CAMERA).unwrap();
        let worst = worst_overlay_error(&bench, &alignment);
        let fit = alignment.pattern_fit.clone().unwrap();
        println!(
            "bsl: worst overlay error {worst:.4} mm, fit typical {:.4} worst {:.4}, {} rings, area {:?}",
            fit.typical_error_mm, fit.worst_error_mm, fit.point_count, fit.measured_area_mm
        );
        assert!(worst < 0.25, "{worst}");
        // Field coordinates, centred on the work area as the outline line-up does.
        assert_eq!(alignment.centered_bed_mm, Some([170.0, 170.0]));
        assert_eq!(fit.constant_working_distance, Some(true));
        let [x, y, w, h] = fit.measured_area_mm;
        assert!(x >= 0.0 && y >= 0.0 && x + w <= 170.0 && y + h <= 170.0);
        assert!(((x + w / 2.0) - 85.0).abs() < 1e-9 && ((y + h / 2.0) - 85.0).abs() < 1e-9);
        // The fit started from the factory lens: it keeps its focal aspect.
        let LensModel::Pinhole(lens) = fit.lens else {
            panic!("expected the factory lens kind");
        };
        assert!((lens.focal_px[1] / lens.focal_px[0] - 880.0 / 900.0).abs() < 1e-9);
        save_camera_alignment(&bench.ctx, None, alignment).unwrap();
    }

    #[test]
    fn uses_where_the_pattern_is_now_after_it_was_moved_and_turned() {
        let bench = gantry();
        let placed = place_camera_pattern(&bench.ctx, None, 200.0, 140.0).unwrap();
        {
            let mut guard = bench.ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            let ids: Vec<_> = project
                .objects
                .iter()
                .filter(|object| object.layer_id == placed.layer_id)
                .map(|object| object.id)
                .collect();
            for object in project.objects.iter_mut() {
                if ids.contains(&object.id) {
                    object.bounds = beambench_common::Bounds::new(
                        beambench_common::Point2D::new(
                            object.bounds.min.x + 20.0,
                            object.bounds.min.y,
                        ),
                        beambench_common::Point2D::new(
                            object.bounds.max.x + 20.0,
                            object.bounds.max.y,
                        ),
                    );
                }
            }
            beambench_core::rotate_objects(
                project,
                &ids,
                10.0,
                Some(beambench_common::Point2D::new(180.0, 120.0)),
            );
        }
        // The middle ring moved with the layer.
        let keys = key_centres(&project(&bench.ctx));
        assert!(keys.iter().any(|k| (k.0 - 180.0).hypot(k.1 - 120.0) < 1e-6));
        assert!(
            keys.iter()
                .all(|k| (k.0 - 160.0).abs() > 1.0 || (k.1 - 120.0).abs() > 1.0)
        );

        let alignment = line_up(&bench, CAMERA).unwrap();
        let worst = worst_overlay_error(&bench, &alignment);
        let fit = alignment.pattern_fit.clone().unwrap();
        println!(
            "moved and turned: worst overlay error {worst:.4} mm, fit typical {:.4} worst {:.4}, {} rings, area {:?}",
            fit.typical_error_mm, fit.worst_error_mm, fit.point_count, fit.measured_area_mm
        );
        assert!(worst < 0.25, "{worst}");
    }

    #[test]
    fn a_grouped_and_moved_pattern_still_lines_up() {
        let bench = gantry();
        let placed = place_camera_pattern(&bench.ctx, None, 200.0, 140.0).unwrap();
        {
            let mut guard = bench.ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            let ids: Vec<_> = project
                .objects
                .iter()
                .filter(|object| object.layer_id == placed.layer_id)
                .map(|object| object.id)
                .collect();
            let group = crate::ops::vector::group_objects_in_project(
                project,
                crate::ops::vector::GroupObjectsInput { object_ids: ids },
            )
            .unwrap();
            assert_eq!(group.layer_id, placed.layer_id);
            beambench_core::operations::nudge_objects(project, &[group.id], 15.0, -10.0);
        }
        let keys = key_centres(&project(&bench.ctx));
        assert!(keys.iter().any(|k| (k.0 - 175.0).hypot(k.1 - 110.0) < 1e-6));

        let alignment = line_up(&bench, CAMERA).unwrap();
        let worst = worst_overlay_error(&bench, &alignment);
        assert!(worst < 0.25, "{worst}");
        let layout = layout_of(&project(&bench.ctx));
        assert_eq!(
            alignment.pattern_fit.unwrap().point_count,
            layout.cols * layout.rows
        );
    }

    #[test]
    fn placing_tells_a_gantry_profile_to_burn_from_absolute_coords() {
        let bench = gantry();
        let placed = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        assert_eq!(placed.notice, None);
        for mode in [StartFromMode::UserOrigin, StartFromMode::CurrentPosition] {
            bench
                .ctx
                .project
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .start_from = mode;
            // Placed all the same, with the sentence as information.
            let placed = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
            assert_eq!(placed.notice.as_deref(), Some(BEFORE_BURN));
            assert_eq!(pattern_layer(&placed.project).id, placed.layer_id);
        }
        bench
            .ctx
            .project
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .start_from = StartFromMode::AbsoluteCoords;
        crate::ops::camera::update_active_profile(&bench.ctx, |profile| {
            profile.rotary_enabled = true;
            Ok(())
        })
        .unwrap();
        let placed = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        assert_eq!(placed.notice.as_deref(), Some(BEFORE_BURN));
    }

    #[test]
    fn placing_on_a_galvo_ignores_start_from() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let bench = bsl();
        bench
            .ctx
            .project
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .start_from = StartFromMode::UserOrigin;
        let placed = place_camera_pattern(&bench.ctx, None, 150.0, 150.0).unwrap();
        assert_eq!(placed.notice, None);
    }

    #[test]
    fn a_bsl_pattern_must_fit_its_field() {
        let _guard = crate::test_support::PersistTestGuard::new();
        // The 190 mm work area is wider than the 170 mm field the laser reaches.
        let bench = bsl();
        let before = project(&bench.ctx);
        for (w, h) in [(180.0, 150.0), (150.0, 180.0)] {
            let error = place_camera_pattern(&bench.ctx, None, w, h).unwrap_err();
            assert_eq!(error.message, AREA_OFF_BED, "{w} x {h}");
        }
        assert_eq!(project(&bench.ctx), before);
        place_camera_pattern(&bench.ctx, None, 170.0, 170.0).unwrap();
    }

    #[test]
    fn ring_size_follows_a_change_of_picture_size() {
        let bench = gantry();
        // Saved at half the width the camera now takes (1280 px): 0.8 mm per
        // pixel then is 0.4 mm per pixel now, a 20 mm pitch.
        let mut alignment = saved_alignment();
        alignment.transform.scale = 0.8;
        alignment.image_width_px = Some(SIZE.0 / 2);
        alignment.image_height_px = Some(SIZE.1 / 2);
        // Saved before the camera's picture size was changed.
        crate::ops::camera::update_active_profile(&bench.ctx, |profile| {
            profile.camera_alignment = Some(alignment);
            Ok(())
        })
        .unwrap();
        let placed = place_camera_pattern(&bench.ctx, None, 300.0, 200.0).unwrap();
        let tag = pattern_layer(&placed.project).camera_pattern.unwrap();
        assert_eq!((tag.pitch_mm, tag.cols, tag.rows), (20.0, 15, 9));
    }

    #[test]
    fn removing_the_pattern_layer_is_one_undo_step() {
        let bench = gantry();
        let before = project(&bench.ctx);
        let placed = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let with_pattern = project(&bench.ctx);
        crate::ops::project::remove_layer(&bench.ctx, placed.layer_id).unwrap();
        let removed = project(&bench.ctx);
        assert_eq!(removed.layers.len(), before.layers.len());
        assert!(removed.layers.iter().all(|l| l.camera_pattern.is_none()));
        assert!(
            removed
                .objects
                .iter()
                .all(|object| object.layer_id != placed.layer_id)
        );
        crate::ops::project::undo_project(&bench.ctx).unwrap();
        let restored = project(&bench.ctx);
        assert_eq!(restored.layers, with_pattern.layers);
        assert_eq!(restored.objects, with_pattern.objects);
    }

    #[test]
    fn reopens_and_solves_an_original_three_key_project_without_upgrading_it() {
        let bench = gantry();
        let placed = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let mut old = project(&bench.ctx);
        let layout = layout_of(&old);
        let (_, positions) = rings_on_canvas(&old).unwrap();
        // Recreate a pre-six-key layer, with only the central L.
        old.objects.retain(|object| {
            let b = object.bounds;
            let centre = ((b.min.x + b.max.x) / 2., (b.min.y + b.max.y) / 2.);
            object.layer_id != placed.layer_id
                || (b.width() - layout.key_inner_diameter_mm).abs() > 0.01
                || layout.keys()[..3].iter().any(|index| {
                    let (x, y) = positions[index];
                    (x - centre.0).hypot(y - centre.1) < 0.01
                })
        });
        assert_eq!(key_centres(&old).len(), 3);
        // Losing the backups from a tagged six-key layer is an edit.
        assert_eq!(rings_on_canvas(&old).unwrap_err().message, PATTERN_EDITED);
        old.layers
            .iter_mut()
            .find_map(|l| l.camera_pattern.as_mut())
            .unwrap()
            .key_count = None;
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("key_count"));
        let bytes = beambench_project::persistence::save_project_to_bytes(&old).unwrap();
        let loaded = beambench_project::persistence::load_project_from_bytes(&bytes).unwrap();
        assert_eq!(rings_on_canvas(&loaded).unwrap().0.keys().len(), 3);
        *bench.ctx.project.lock().unwrap() = Some(loaded);
        let alignment = line_up(&bench, CAMERA).unwrap();
        assert!(worst_overlay_error(&bench, &alignment) < 0.25);
    }

    #[test]
    fn rejects_a_backup_ring_moved_to_another_grid_cell() {
        let bench = gantry();
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let mut edited = project(&bench.ctx);
        let (layout, positions) = rings_on_canvas(&edited).unwrap();
        let (x, y) = positions[&layout.keys()[3]];
        let backup = edited
            .objects
            .iter_mut()
            .find(|o| {
                let b = o.bounds;
                (b.width() - layout.key_inner_diameter_mm).abs() < 0.01
                    && (x - (b.min.x + b.max.x) / 2.).hypot(y - (b.min.y + b.max.y) / 2.) < 0.01
            })
            .unwrap();
        backup.bounds.min.x += layout.pitch_mm;
        backup.bounds.max.x += layout.pitch_mm;
        assert_eq!(
            rings_on_canvas(&edited).unwrap_err().message,
            PATTERN_EDITED
        );
    }

    #[test]
    fn refuses_a_pattern_edited_circle_by_circle() {
        let bench = gantry();
        let placed = place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let edit = |change: &dyn Fn(&mut Project)| {
            let mut guard = bench.ctx.project.lock().unwrap();
            change(guard.as_mut().unwrap());
        };
        let refused = || {
            solve_pattern_alignment(&bench.ctx, None, "after".into(), Some("before".into()))
                .unwrap_err()
                .message
        };
        let original = project(&bench.ctx);
        // One circle moved on its own.
        edit(&|project| {
            let object = project
                .objects
                .iter_mut()
                .find(|object| object.layer_id == placed.layer_id)
                .unwrap();
            object.bounds.min.x += 3.0;
            object.bounds.max.x += 3.0;
        });
        assert_eq!(refused(), PATTERN_EDITED);
        // One circle deleted.
        *bench.ctx.project.lock().unwrap() = Some(original.clone());
        edit(&|project| {
            let id = project
                .objects
                .iter()
                .find(|object| object.layer_id == placed.layer_id)
                .unwrap()
                .id;
            project.remove_object(id);
        });
        assert_eq!(refused(), PATTERN_EDITED);
        // A shape added to the layer.
        *bench.ctx.project.lock().unwrap() = Some(original.clone());
        edit(&|project| {
            let mut extra = project
                .objects
                .iter()
                .find(|object| object.layer_id == placed.layer_id)
                .unwrap()
                .clone();
            extra.id = beambench_core::ObjectId::new();
            extra.bounds.min.x += 4.0;
            extra.bounds.max.x += 4.0;
            project.objects.push(extra);
        });
        assert_eq!(refused(), PATTERN_EDITED);
        // Untouched, the line-up goes on to the pictures.
        *bench.ctx.project.lock().unwrap() = Some(original.clone());
        assert_eq!(refused(), FRAME_GONE);
        // So it does when the whole layer is mirrored: each ring still
        // burns where its circle is.
        edit(&|project| {
            let ids: Vec<_> = project
                .objects
                .iter()
                .filter(|object| object.layer_id == placed.layer_id)
                .map(|object| object.id)
                .collect();
            beambench_core::flip_objects(project, &ids, true, None);
        });
        assert_ne!(project(&bench.ctx), original);
        assert_eq!(refused(), FRAME_GONE);
    }

    #[test]
    fn refuses_when_start_from_is_not_absolute() {
        let bench = gantry();
        save_camera_alignment(&bench.ctx, None, saved_alignment()).unwrap();
        let saved = get_camera_alignment(&bench.ctx).unwrap();
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let (after, before) = burn(&bench);
        let before = save_frame(&bench, CAMERA, &before);
        let after = save_frame(&bench, CAMERA, &after);
        let solve = || {
            solve_pattern_alignment(
                &bench.ctx,
                None,
                after.handle_id.clone(),
                Some(before.handle_id.clone()),
            )
        };
        for mode in [StartFromMode::UserOrigin, StartFromMode::CurrentPosition] {
            bench
                .ctx
                .project
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .start_from = mode;
            assert_eq!(solve().unwrap_err().message, NOT_ABSOLUTE);
        }
        bench
            .ctx
            .project
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .start_from = StartFromMode::AbsoluteCoords;
        crate::ops::camera::update_active_profile(&bench.ctx, |profile| {
            profile.rotary_enabled = true;
            Ok(())
        })
        .unwrap();
        assert_eq!(solve().unwrap_err().message, NOT_ABSOLUTE);
        assert_eq!(get_camera_alignment(&bench.ctx).unwrap(), saved);
    }

    #[test]
    fn another_camera_is_refused_without_touching_the_selected_one() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let bench = gantry();
        crate::ops::camera::update_active_profile(&bench.ctx, |profile| {
            profile.camera_calibration = Some(beambench_common::CameraCalibration {
                image_width_px: SIZE.0,
                image_height_px: SIZE.1,
                transform: SimilarityTransform {
                    scale: 1.0,
                    rotation_deg: 0.0,
                    translation_x: 0.0,
                    translation_y: 0.0,
                },
                rmse_px: 0.1,
                quality_score: 0.9,
                solved_at: "2026-12-11T00:00:00Z".into(),
            });
            Ok(())
        })
        .unwrap();
        // About this camera's real scale, so the pattern it sizes is readable.
        let mut alignment = saved_alignment();
        alignment.transform.scale = 0.33;
        save_camera_alignment(&bench.ctx, None, alignment).unwrap();
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let (after, before) = burn(&bench);
        let before = save_frame(&bench, CAMERA, &before);
        let after = save_frame(&bench, CAMERA, &after);
        let active = || crate::ops::camera::active_profile(&bench.ctx).unwrap();
        let on_disk = || {
            let settings = crate::persist::load_settings();
            settings
                .machine_profiles
                .into_iter()
                .find(|profile| Some(profile.id) == settings.active_profile_id)
                .unwrap()
        };
        let (profile, disk) = (active(), on_disk());
        assert!(profile.camera_alignment.is_some() && profile.camera_calibration.is_some());
        assert_eq!(disk.camera_alignment, profile.camera_alignment);

        let error = solve_pattern_alignment(
            &bench.ctx,
            Some(BSL_CAMERA.into()),
            after.handle_id.clone(),
            Some(before.handle_id.clone()),
        )
        .unwrap_err();
        assert_eq!(error.message, CAMERA_NOT_SELECTED);
        let (now, disk_now) = (active(), on_disk());
        assert_eq!(now.selected_camera_id.as_deref(), Some(CAMERA));
        assert_eq!(now.camera_alignment, profile.camera_alignment);
        assert_eq!(now.camera_calibration, profile.camera_calibration);
        assert_eq!(disk_now.camera_alignment, disk.camera_alignment);
        assert_eq!(disk_now.camera_calibration, disk.camera_calibration);
        assert_eq!(disk_now.selected_camera_id, disk.selected_camera_id);
        for frame in [&before, &after] {
            assert_eq!(
                crate::ops::camera::frame_by_id(&bench.ctx, now.id, &frame.handle_id).unwrap(),
                Some(frame.clone())
            );
        }
        // Naming the selected camera is the same as naming none.
        let alignment = solve_pattern_alignment(
            &bench.ctx,
            Some(CAMERA.into()),
            after.handle_id,
            Some(before.handle_id),
        )
        .unwrap();
        assert_eq!(alignment.source, CameraAlignmentSource::Pattern);
        assert_eq!(active().camera_alignment, profile.camera_alignment);
    }

    #[test]
    fn a_galvo_profile_is_not_held_to_start_from() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let bench = bsl();
        place_camera_pattern(&bench.ctx, None, 150.0, 150.0).unwrap();
        bench
            .ctx
            .project
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .start_from = StartFromMode::UserOrigin;
        let error = solve_pattern_alignment(&bench.ctx, None, "after".into(), None).unwrap_err();
        assert_eq!(error.message, FRAME_GONE);
    }

    #[test]
    fn refuses_without_a_placed_pattern() {
        let bench = gantry();
        let solve = || {
            solve_pattern_alignment(&bench.ctx, None, "after".into(), Some("before".into()))
                .unwrap_err()
                .message
        };
        assert_eq!(solve(), NO_PATTERN);
        *bench.ctx.project.lock().unwrap() = None;
        assert_eq!(solve(), NO_PATTERN);
    }

    #[test]
    fn too_few_rings_changes_nothing() {
        let bench = gantry();
        save_camera_alignment(&bench.ctx, None, saved_alignment()).unwrap();
        let saved = get_camera_alignment(&bench.ctx).unwrap();
        assert!(saved.is_some());
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        // Nothing was burned: the after picture is the board as it was.
        let (_, board) = burn(&bench);
        let before = save_frame(&bench, CAMERA, &board);
        let after = save_frame(&bench, CAMERA, &board);
        let error =
            solve_pattern_alignment(&bench.ctx, None, after.handle_id, Some(before.handle_id))
                .unwrap_err();
        assert!(error.message.contains("found only"), "{}", error.message);
        assert!(!error.message.contains('\u{2014}'));
        assert_eq!(get_camera_alignment(&bench.ctx).unwrap(), saved);
    }

    #[test]
    fn a_before_picture_that_is_gone_is_left_out() {
        let bench = gantry();
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let (burned, board) = burn_with(&bench, &plain_board());
        let before = save_frame(&bench, CAMERA, &board);
        // Other pictures taken between placing and lining up push it out.
        for _ in 0..6 {
            save_frame(&bench, CAMERA, &board);
        }
        let after = save_frame(&bench, CAMERA, &burned);
        let alignment =
            solve_pattern_alignment(&bench.ctx, None, after.handle_id, Some(before.handle_id))
                .unwrap();
        assert_eq!(alignment.pattern_fit.unwrap().point_count, 13 * 9);
    }

    #[test]
    fn a_before_picture_of_the_burned_board_is_left_out() {
        // Placed again after the burn, so the before picture already shows it.
        let bench = gantry();
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let (burned, _) = burn_with(&bench, &plain_board());
        let before = save_frame(&bench, CAMERA, &burned);
        let after = save_frame(&bench, CAMERA, &burned);
        let alignment =
            solve_pattern_alignment(&bench.ctx, None, after.handle_id, Some(before.handle_id))
                .unwrap();
        assert_eq!(alignment.pattern_fit.unwrap().point_count, 13 * 9);
    }

    #[test]
    fn a_missing_after_picture_is_still_refused() {
        let bench = gantry();
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let (_, board) = burn(&bench);
        let before = save_frame(&bench, CAMERA, &board);
        let error = solve_pattern_alignment(
            &bench.ctx,
            None,
            "no-such-picture".into(),
            Some(before.handle_id),
        )
        .unwrap_err();
        assert_eq!(error.message, FRAME_GONE);
    }

    #[test]
    fn a_lens_too_wide_for_the_picture_is_explained_plainly() {
        let unstable = ServiceError::invalid_input("Unstable camera lens correction");
        assert_eq!(plain_validation_error(unstable).message, LENS_TOO_WIDE);
        let other = ServiceError::invalid_input(
            "Camera perspective correction folds inside the captured frame",
        );
        assert_eq!(
            plain_validation_error(other).message,
            beambench_camera::camera_fit::FIT_FAILED
        );
    }

    #[test]
    fn a_fit_that_fails_is_told_plainly_with_what_to_do() {
        let error = plain_fit_error("Workspace points must span a non-zero area");
        assert_eq!(error.message, FIT_FAILED);
        assert_eq!(
            FIT_FAILED,
            "Beam Bench could not line up the camera from this pattern. Burn the pattern again on a flat board and keep it still."
        );
    }

    #[test]
    fn project_files_without_the_pattern_tag_load_unchanged() {
        let bytes = include_bytes!(
            "../../../../beambench-planner/tests/fixtures/benchmarks/fixture-origin-placement.lzrproj"
        );
        let loaded = beambench_project::persistence::load_project_from_bytes(bytes).unwrap();
        assert!(!loaded.layers.is_empty());
        assert!(
            loaded
                .layers
                .iter()
                .all(|layer| layer.camera_pattern.is_none())
        );
        let json = serde_json::to_string(&loaded.layers).unwrap();
        assert!(!json.contains("camera_pattern"));
        let saved = beambench_project::persistence::save_project_to_bytes(&loaded).unwrap();
        let reloaded = beambench_project::persistence::load_project_from_bytes(&saved).unwrap();
        assert_eq!(reloaded.layers, loaded.layers);
        assert_eq!(reloaded.objects, loaded.objects);

        // A placed pattern keeps its tag through a save.
        let bench = gantry();
        place_camera_pattern(&bench.ctx, None, 220.0, 150.0).unwrap();
        let with_pattern = project(&bench.ctx);
        let saved = beambench_project::persistence::save_project_to_bytes(&with_pattern).unwrap();
        let reloaded = beambench_project::persistence::load_project_from_bytes(&saved).unwrap();
        assert_eq!(
            pattern_layer(&reloaded).camera_pattern,
            pattern_layer(&with_pattern).camera_pattern
        );
    }
}
