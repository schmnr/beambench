//! Apply only the reviewed machining values. Keep each sub-layer's identity,
//! operation, source, custom commands, focus, image processing and geometry.
use crate::ServiceContext;
use beambench_core::{
    CutEntry, MachineProfile, MaterialPreset, OperationType, Project,
    galvo::{GalvoSourceKind, bsl_mopa_width_fits, jcz_mopa_width_fits},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Serialize)]
pub struct Review {
    revision: String,
    changes: Vec<Change>,
    skipped: usize,
}

#[derive(Serialize)]
struct Change {
    #[serde(skip)]
    layer_index: usize,
    layer: String,
    number: usize,
    preset: String,
    customized: bool,
    previous: Values,
    next: Values,
}

#[derive(Serialize)]
struct Values {
    speed: f64,
    power: f64,
    minimum: f64,
    passes: u32,
    frequency: Option<f64>,
    width: Option<u32>,
}

impl From<&CutEntry> for Values {
    fn from(entry: &CutEntry) -> Self {
        Self {
            speed: entry.speed_mm_min,
            power: entry.power_percent,
            minimum: entry.power_min_percent,
            passes: entry.passes_for_operation(),
            frequency: entry.galvo.as_ref().and_then(|g| g.frequency_khz),
            width: entry.galvo.as_ref().and_then(|g| g.pulse_width_ns),
        }
    }
}

fn compatible_source(profile: &MachineProfile, old: &CutEntry, new: &CutEntry) -> bool {
    if old.gcode_source_id != new.gcode_source_id
        || old.laser_tube != new.laser_tube
        || old
            .gcode_source_id
            .as_ref()
            .is_some_and(|id| !profile.gcode_sources.iter().any(|source| &source.id == id))
        || (!profile.gcode_sources.is_empty() && old.gcode_source_id.is_none())
    {
        return false;
    }
    let Some(galvo) = &profile.galvo else {
        return old.galvo.is_none() && new.galvo.is_none();
    };
    let Some(settings) = &new.galvo else {
        return false;
    };
    let Some(id) = settings.source_id.as_deref() else {
        return false;
    };
    let Some((index, source)) = galvo.source(id) else {
        return false;
    };
    let target = old.galvo.as_ref().and_then(|g| g.source_id.as_deref());
    if !target.map_or(index == 0, |target| target == id)
        || new.power_percent > source.max_power_percent
    {
        return false;
    }
    let frequency = settings
        .frequency_khz
        .unwrap_or(source.default_frequency_khz);
    if !(source.frequency_khz_min..=source.max_job_frequency_khz()).contains(&frequency) {
        return false;
    }
    if source.kind == GalvoSourceKind::Uv && profile.firmware_type == "bsl" {
        return settings.pulse_width_ns.is_none();
    }
    let inherited = source.pulse_widths_ns.first().copied().or_else(|| {
        source
            .g3_pen_pulses
            .as_ref()
            .map(|pen| u32::from(pen.mopa_width_ns))
    });
    if galvo.is_jcz_mopa_source(source)
        && settings
            .pulse_width_ns
            .or(inherited)
            .is_some_and(|w| !jcz_mopa_width_fits(w, frequency))
    {
        return false;
    }
    if source.g3_laser_mode == Some(3)
        && settings
            .pulse_width_ns
            .or(inherited)
            .is_some_and(|w| !bsl_mopa_width_fits(w, frequency))
    {
        return false;
    }
    settings.pulse_width_ns.is_none_or(|width| {
        if galvo.is_jcz_mopa_source(source) {
            jcz_mopa_width_fits(width, frequency)
        } else if galvo.numeric_mopa_width(source) {
            bsl_mopa_width_fits(width, frequency)
        } else {
            source.pulse_widths_ns.contains(&width)
        }
    })
}

fn match_entry<'a>(
    profile: &MachineProfile,
    presets: &[&'a MaterialPreset],
    target: &CutEntry,
) -> Option<(&'a str, CutEntry)> {
    if !target.output_enabled || target.operation == OperationType::Tool {
        return None;
    }
    let mut candidate = None;
    for preset in presets {
        let mut consider = |source: CutEntry| -> Option<()> {
            if !source.output_enabled || !compatible_source(profile, target, &source) {
                return Some(());
            }
            if candidate.is_some() {
                return None;
            }
            candidate = Some((preset.name.as_str(), source));
            Some(())
        };
        if preset.entries.is_empty() {
            if preset.operation == target.operation
                && profile.galvo.is_none()
                && profile.gcode_sources.is_empty()
                && target.laser_tube.is_none()
            {
                consider(crate::material_apply::apply_material_to_entry(preset, target).0)?;
            }
        } else {
            for template in preset
                .entries
                .iter()
                .filter(|e| e.operation == target.operation)
            {
                consider(template.clone().into_entry())?;
            }
        }
    }
    let (name, source) = candidate?;
    let passes = source.passes_for_operation();
    if !(0.0..=profile.max_power_percent.min(100.)).contains(&source.power_percent)
        || !(0.0..=source.power_percent).contains(&source.power_min_percent)
        || !(source.speed_mm_min > 0. && source.speed_mm_min <= profile.max_speed_mm_min)
        || !(1..=10000).contains(&passes)
    {
        return None;
    }
    let mut result = target.clone();
    result.speed_mm_min = source.speed_mm_min;
    result.power_percent = source.power_percent;
    result.power_min_percent = source.power_min_percent;
    match target.operation {
        OperationType::Image | OperationType::Fill => {
            result.raster_settings.as_mut()?.passes = passes
        }
        _ => result.vector_settings.as_mut()?.passes = passes,
    }
    if let Some(settings) = source.galvo {
        let g = result.galvo.get_or_insert_default();
        g.frequency_khz = settings.frequency_khz;
        g.pulse_width_ns = settings.pulse_width_ns;
    }
    (result != *target).then_some((name, result))
}

fn plan(
    project: &Project,
    profile: &MachineProfile,
    presets: &[&MaterialPreset],
) -> Result<(Review, Vec<beambench_core::Layer>), String> {
    let mut layers = project.layers.clone();
    let mut changes = vec![];
    let mut skipped = 0;
    let locked: std::collections::HashSet<_> = project
        .objects
        .iter()
        .filter(|o| o.locked)
        .map(|o| o.layer_id)
        .collect();
    for (layer_index, layer) in layers.iter_mut().enumerate() {
        if layer.is_tool_layer || !layer.visible || !layer.enabled || locked.contains(&layer.id) {
            skipped += layer.entries.len();
            continue;
        }
        for (i, entry) in layer.entries.iter_mut().enumerate() {
            let Some((name, next)) = match_entry(profile, presets, entry) else {
                skipped += 1;
                continue;
            };
            changes.push(Change {
                layer_index,
                layer: layer.name.clone(),
                number: i + 1,
                preset: name.to_owned(),
                // No edit provenance is stored. Treat every departure from
                // operation defaults as intentional, including source overrides.
                customized: {
                    let mut defaults = CutEntry::defaults_for(entry.operation);
                    defaults.id = entry.id;
                    defaults != *entry
                },
                previous: Values::from(&*entry),
                next: Values::from(&next),
            });
            *entry = next;
        }
    }
    let mut digest = Sha256::new();
    serde_json::to_writer(
        &mut digest,
        &(
            project.metadata.project_id,
            &project.objects,
            project.material_height_mm,
            profile,
            presets,
            &project.layers,
            &layers,
        ),
    )
    .map_err(|e| e.to_string())?;
    Ok((
        Review {
            revision: format!("{:x}", digest.finalize()),
            changes,
            skipped,
        },
        layers,
    ))
}

/// Review and commit use the same matching pass. Reject stale approvals.
pub fn apply(
    ctx: &ServiceContext,
    project_id: String,
    profile_id: String,
    ids: Vec<Uuid>,
    reviewed: Option<String>,
    selected: Option<Vec<usize>>,
) -> Result<Review, String> {
    let settings = ctx.settings.lock().map_err(|e| e.to_string())?;
    let profile = settings
        .machine_profiles
        .iter()
        .find(|p| Some(p.id) == settings.active_profile_id && p.id.to_string() == profile_id)
        .ok_or("Check the active laser profile.")?;
    let library = ctx.material_presets.lock().map_err(|e| e.to_string())?;
    let presets: Vec<_> = library.iter().filter(|p| ids.contains(&p.id)).collect();
    let first = presets.first().ok_or("Choose a material.")?;
    if presets.len() != ids.len()
        || first.material.trim().is_empty()
        || !first.thickness_mm.is_finite()
        || first.thickness_mm < 0.
        || presets
            .iter()
            .any(|p| p.thickness_mm != first.thickness_mm || p.material != first.material)
    {
        return Err("Review the material and thickness again.".into());
    }
    let mut guard = ctx
        .project
        .try_lock()
        .map_err(|_| "Project busy. Review the material again.")?;
    let project = guard
        .as_mut()
        .filter(|p| p.metadata.project_id.to_string() == project_id)
        .ok_or("Project changed.")?;
    let compatible = presets
        .into_iter()
        .filter(|p| {
            (match p.device_profile.as_deref().filter(|name| !name.is_empty()) {
                Some(device) => {
                    device == profile.name
                        && settings
                            .machine_profiles
                            .iter()
                            .filter(|mp| mp.name == device)
                            .count()
                            == 1
                }
                None => profile.galvo.is_none() && profile.gcode_sources.is_empty(),
            }) && project
                .material_height_mm
                .is_none_or(|h| (h - p.thickness_mm).abs() < 0.0005)
        })
        .collect::<Vec<_>>();
    let (mut review, mut layers) = plan(project, profile, &compatible)?;
    let Some(expected) = reviewed else {
        return Ok(review);
    };
    if review.revision != expected {
        return Err("Project or material changed. Review again.".into());
    }
    if review.changes.is_empty() {
        return Ok(review);
    }
    // Indices address the ordered diff covered by the revision above. Require
    // explicit inclusion even for old clients that omit the selection.
    let selected = selected.ok_or("Select the sub-layers to update.")?;
    if selected.is_empty()
        || selected.windows(2).any(|pair| pair[0] >= pair[1])
        || selected.last().is_some_and(|&i| i >= review.changes.len())
    {
        return Err("Check the selected sub-layers again.".into());
    }
    review.skipped += review.changes.len() - selected.len();
    review.changes = review
        .changes
        .into_iter()
        .enumerate()
        .filter_map(|(i, change)| {
            if selected.binary_search(&i).is_ok() {
                return Some(change);
            }
            let row = change.layer_index;
            let entry = change.number - 1;
            layers[row].entries[entry].clone_from(&project.layers[row].entries[entry]);
            None
        })
        .collect();
    drop(library);
    drop(settings);
    let mut cache = ctx
        .plan_cache
        .try_lock()
        .map_err(|_| "Plan busy. Review the material again.")?;
    ctx.push_project_undo_snapshot(project)?;
    *cache = None;
    drop(cache);
    project.layers = layers;
    project.dirty = true;
    drop(guard);
    ctx.emit_event("project.layer.updated", serde_json::json!({}));
    Ok(review)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::{AppSettings, Layer};

    #[test]
    fn batch_review_is_atomic_and_keeps_unmatched_entries() {
        let profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile.clone()],
            ..Default::default()
        });
        let mut project = Project::new("Example");
        let mut layer = Layer::new("Marks", OperationType::Line);
        layer.entries.extend([
            CutEntry::new(OperationType::Line),
            CutEntry::new(OperationType::Image),
        ]);
        project.layers = vec![layer, Layer::new("Guides", OperationType::Tool)];
        let preset = MaterialPreset {
            material: "Wood".into(),
            speed_mm_min: 400.,
            power_percent: 23.,
            passes: 2,
            ..Default::default()
        };
        project.layers[0].entries[1].speed_mm_min = 741.;
        let original = project.layers.clone();
        let project_id = project.metadata.project_id.to_string();
        *ctx.project.lock().unwrap() = Some(project);
        ctx.material_presets.lock().unwrap().push(preset.clone());
        let run = |review, selected| {
            apply(
                &ctx,
                project_id.clone(),
                profile.id.to_string(),
                vec![preset.id],
                review,
                selected,
            )
        };
        let preview = run(None, None).unwrap();
        assert_eq!(preview.changes.len(), 2);
        assert_eq!(preview.skipped, 2);
        assert!(!preview.changes[0].customized);
        assert!(preview.changes[1].customized);
        assert!(!ctx.undo_state().unwrap().can_undo);
        ctx.material_presets.lock().unwrap()[0].power_percent = 24.;
        assert!(run(Some(preview.revision), Some(vec![0])).is_err());
        assert!(!ctx.undo_state().unwrap().can_undo);
        let revision = run(None, None).unwrap().revision;
        for invalid in [None, Some(vec![]), Some(vec![2]), Some(vec![1, 1])] {
            assert!(run(Some(revision.clone()), invalid).is_err());
            assert!(!ctx.undo_state().unwrap().can_undo);
        }
        let partial = run(Some(revision), Some(vec![0])).unwrap();
        assert_eq!(partial.changes.len(), 1);
        let partial_layers = ctx.project.lock().unwrap().as_ref().unwrap().layers.clone();
        assert_eq!(partial_layers[0].entries[1], original[0].entries[1]);
        assert_eq!(partial_layers[0].entries[0].power_percent, 24.);
        assert_eq!(
            super::super::project::undo_project(&ctx).unwrap().layers,
            original
        );
        run(Some(run(None, None).unwrap().revision), Some(vec![0, 1])).unwrap();
        let after = ctx.project.lock().unwrap().as_ref().unwrap().layers.clone();
        for (before, entry) in original[0].entries.iter().zip(&after[0].entries).take(2) {
            assert_eq!(entry.id, before.id);
            assert_eq!(entry.power_percent, 24.);
            assert_eq!(entry.passes_for_operation(), 2);
        }
        assert_eq!(after[0].entries[2], original[0].entries[2]);
        assert_eq!(
            super::super::project::undo_project(&ctx).unwrap().layers,
            original
        );
        assert!(!ctx.undo_state().unwrap().can_undo);
    }

    #[test]
    fn no_guess_on_ambiguous_or_disabled_recipes() {
        let profile = MachineProfile::default();
        let mut target = CutEntry::new(OperationType::Line);
        let preset = MaterialPreset {
            power_percent: 23.,
            ..Default::default()
        };
        assert!(match_entry(&profile, &[&preset, &preset], &target).is_none());
        target.output_enabled = false;
        assert!(match_entry(&profile, &[&preset], &target).is_none());
    }
}
