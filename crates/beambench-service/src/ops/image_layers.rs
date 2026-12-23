//! Image processing is shared by all artwork on a layer. A move must not
//! silently change either the incoming artwork or images already there.
use crate::error::{ServiceError, ServiceResult};
use crate::material_apply::preserve_image_settings;
use beambench_common::RasterMode;
use beambench_core::{
    Layer, LayerId, ObjectData, ObjectId, OperationType, Project, RasterSettings,
};

#[derive(Default)]
pub(crate) struct LayerImages {
    pub present: bool,
    pub inverted: bool,
}

pub(crate) fn layer_images(project: &Project, layer_id: LayerId) -> LayerImages {
    let mut images = LayerImages::default();
    for object in project
        .objects
        .iter()
        .filter(|obj| obj.layer_id == layer_id)
    {
        let resolved = project.resolve_clone(object);
        if let ObjectData::RasterImage { adjustments, .. } =
            &resolved.as_ref().unwrap_or(object).data
        {
            images.present = true;
            if adjustments
                .as_ref()
                .is_some_and(|adjustments| adjustments.invert)
            {
                images.inverted = true;
                break;
            }
        }
    }

    images
}

fn conflict() -> ServiceError {
    ServiceError::invalid_input(
        "These images need different processing settings. Move them to separate empty Image layers or match their image settings first.",
    )
}

// Compare only settings that affect this mode. Speed, power and ordinary
// scan spacing belong to the destination. Pass-through spacing sets size.
fn compatible(a: &RasterSettings, b: &RasterSettings) -> bool {
    if a.pass_through != b.pass_through || a.mode != b.mode {
        return false;
    }
    if a.pass_through && a.mode != RasterMode::DepthMap {
        return a.effective_dpi() == b.effective_dpi();
    }
    match a.mode {
        RasterMode::Halftone => {
            a.halftone_cells_per_inch == b.halftone_cells_per_inch
                && a.halftone_angle_deg == b.halftone_angle_deg
        }
        RasterMode::Newsprint => {
            a.newsprint_angle_deg == b.newsprint_angle_deg
                && a.newsprint_frequency == b.newsprint_frequency
        }
        RasterMode::DepthMap => {
            a.depth_layers == b.depth_layers
                && a.depth_start_layer == b.depth_start_layer
                && a.depth_cleanup == b.depth_cleanup
                && a.depth_focus_step_mm == b.depth_focus_step_mm
        }
        _ => true,
    }
}

fn image_steps(layer: &Layer) -> impl Iterator<Item = &beambench_core::CutEntry> {
    layer
        .entries
        .iter()
        .filter(|entry| entry.operation == OperationType::Image)
}

/// One object adjustment applies to every step. It can offset a difference in
/// layer Negative only if every active image step needs the same adjustment.
fn needs_invert(source: &Layer, destination: &Layer) -> ServiceResult<bool> {
    let defaults = RasterSettings::default();
    let mut flip = None;
    for (from, to) in image_steps(source).zip(image_steps(destination)) {
        let a = from.raster_settings.as_ref().unwrap_or(&defaults);
        let b = to.raster_settings.as_ref().unwrap_or(&defaults);
        if !compatible(a, b) {
            return Err(conflict());
        }
        if a.pass_through && a.mode != RasterMode::DepthMap {
            continue;
        }
        let different = a.invert != b.invert;
        if flip.is_some_and(|prior| prior != different) {
            return Err(conflict());
        }
        flip = Some(different);
    }
    Ok(flip.unwrap_or(false))
}

/// Called inside the move's undo transaction with the expanded group members.
/// Validate the complete selection before writing any changes.
pub(super) fn prepare_move(
    project: &mut Project,
    ids: &[ObjectId],
    target: LayerId,
) -> ServiceResult<()> {
    let destination = project
        .find_layer(target)
        .ok_or_else(|| ServiceError::not_found("Layer not found"))?;
    if destination.is_tool_layer || image_steps(destination).next().is_none() {
        return Ok(());
    }
    let mut candidate = None;
    let mut flip_ids = Vec::new();
    for id in ids {
        let Some(object) = project.find_object(*id) else {
            continue;
        };
        if object.layer_id == target
            || !crate::validation::effective_is_raster(&object.data, project)
        {
            continue;
        }
        let source = project
            .find_layer(object.layer_id)
            .ok_or_else(|| ServiceError::not_found("Layer not found"))?;
        if source.is_tool_layer {
            continue;
        }
        let layer = candidate.get_or_insert_with(|| {
            let mut layer = destination.clone();
            if !layer_images(project, target).present {
                preserve_image_settings(
                    &source.entries,
                    &mut layer.entries,
                    true,
                    false,
                    &mut Vec::new(),
                );
            }
            layer
        });
        if needs_invert(source, layer)? {
            // A clone shares its source's adjustments. Changing them would
            // silently alter artwork outside the selection.
            if matches!(object.data, ObjectData::VirtualClone { .. })
                || project.objects.iter().any(|other| matches!(other.data, ObjectData::VirtualClone { source_id } if source_id == *id))
            {
                return Err(conflict());
            }
            flip_ids.push(*id);
        }
    }
    if let Some(layer) = candidate {
        *project
            .find_layer_mut(target)
            .expect("validated destination") = layer;
    }
    for id in flip_ids {
        if let Some(object) = project.find_object_mut(id)
            && let ObjectData::RasterImage { adjustments, .. } = &mut object.data
        {
            let adj = adjustments.get_or_insert_default();
            adj.invert = !adj.invert;
        }
    }
    Ok(())
}
