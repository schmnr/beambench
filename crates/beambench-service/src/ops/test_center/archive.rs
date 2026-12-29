//! Validate the generated controller files against the lowered movements.
mod packed;
mod x1;
use super::{ExecutionPlan, MachineProfile, Motion, Project, Trace};
use crate::{aliencell_runtime, ops::output, xtool_v2_runtime as v2};
use beambench_aliencell::AlInstruction;
use beambench_xtool::v2_compiler::compile_v2_job_with_motion;

fn line(
    trace: &mut Trace,
    x: f64,
    y: f64,
    power: f64,
    feed: f64,
    command: &str,
) -> Result<(), String> {
    let (x0, y0, z) = trace
        .motions
        .last()
        .map(|p| (p.x, p.y, p.z))
        .unwrap_or_default();
    let distance = (x - x0).hypot(y - y0);
    trace.push(Motion {
        x,
        y,
        z,
        power: power * 100.,
        ms: distance * 60000. / feed,
        command: command.into(),
        ..Default::default()
    })
}

pub(super) fn compile(
    driver: &str,
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
    virtual_head: Option<(f64, f64)>,
) -> Result<Trace, String> {
    let planar = output::require_planar_output(plan, &project.layers, driver);
    if driver == "aliencell_wifi" && is_x1(profile) && (profile.rotary_enabled || planar.is_err()) {
        if profile.rotary_enabled && planar.is_err() {
            return Err("unsupported: No verified combined X1 rotary and focus output.".into());
        }
        return x1::preview(profile, project, plan, virtual_head);
    }
    if let Err(reason) = planar {
        if driver == "xtool_v2" && focus_supported(profile) {
            return focus_preview(profile, project, plan);
        }
        return Err(format!("unsupported: {reason}"));
    }
    if driver == "aliencell_wifi" {
        if profile.rotary_enabled {
            if beambench_common::machine::DeviceCapabilities::aliencell_wifi().supports_rotary {
                return Err(
                    "Aliencell rotary capabilities changed. Review archive encoding.".into(),
                );
            }
            return Err("unsupported: No rotary archive encoding.".into());
        }
        // Native .al compilation renders two 2.84 px/mm RGBA bed previews.
        if profile.bed_width_mm.ceil() * profile.bed_height_mm.ceil() > 2_000_000. {
            return Err("untested: Aliencell preview exceeds virtual bed limit.".into());
        }
        let mut config = output::build_gcode_config(&project.optimization, profile);
        output::apply_project_gcode_metadata(&mut config, project);
        let (file, instructions) = aliencell_runtime::compile_aliencell_with_instructions(
            plan,
            &config,
            profile,
            match profile.preset_id.as_deref() {
                Some("aliencell_e1_wifi") => "E1-PW20-01",
                Some(id) if id.contains("60w") => "X1-PW60-01",
                _ => "X1-PW20-01",
            },
        )?;
        return packed::aliencell(&file.al_bytes, &instructions, profile.max_speed_mm_min);
    }
    let model = profile
        .xtool_v2_model
        .as_deref()
        .and_then(v2::parse_v2_model)
        .ok_or("untested: Select an xTool V2 model.")?;
    let thickness = v2::resolve_v2_material_thickness_mm(model, project.material_height_mm)?;
    let config = v2::build_v2_compile_config(profile, model, thickness, Some(&project.layers))?;
    let mut trace = Trace::new("xTool V2 encoder input");
    let mut result = Ok(());
    let mut expected = Vec::new();
    let job = compile_v2_job_with_motion(plan, &config, |moves, repeats| {
        if result.is_err() {
            return;
        }
        expected.push(moves.to_vec());
        if config.model.job_format() == beambench_xtool::XToolV2JobFormat::PSeriesBgcode {
            return;
        }
        for _ in 0..repeats {
            for m in moves {
                result = line(
                    &mut trace,
                    m.x,
                    m.y,
                    m.power,
                    if m.feed > 0. {
                        m.feed
                    } else {
                        profile.max_speed_mm_min
                    },
                    if m.rapid { "V2 RAPID" } else { "V2 MOVE" },
                );
                if result.is_err() {
                    return;
                }
            }
        }
    })
    .map_err(|e| match e {
        beambench_xtool::XToolV2CompileError::RotaryUnsupported => format!("unsupported: {e}"),
        _ => e.to_string(),
    })?;
    if profile.rotary_enabled {
        return Err("Unexpected rotary output from the xTool V2 compiler.".into());
    }
    result?;
    if job.format == beambench_xtool::XToolV2JobFormat::PSeriesBgcode {
        return packed::p_series(&job.bytes, &config, &expected, profile.max_speed_mm_min);
    }
    beambench_xtool::v2_verify::verify_file(&job, &config, &expected)?;
    trace.fidelity = format!("xTool V2 {} verified · encoder coordinates", job.filename);
    trace.warnings.push("Checked the packaged motion. Showing encoder coordinates before device corrections and autofocus.".into());
    Ok(trace)
}

pub(super) fn is_x1(profile: &MachineProfile) -> bool {
    profile.preset_id.as_deref() == Some("aliencell_x1_wifi")
}

pub(super) fn focus_supported(profile: &MachineProfile) -> bool {
    relative_focus(profile) || profile.xtool_v2_model.as_deref() == Some("p3")
}

pub(super) fn relative_focus(profile: &MachineProfile) -> bool {
    matches!(
        profile.xtool_v2_model.as_deref(),
        Some("f2_ultra" | "f2_ultra_uv")
    )
}

fn focus_steps(project: &Project) -> std::collections::BTreeMap<String, f64> {
    let mut steps = std::collections::BTreeMap::new();
    for layer in &project.layers {
        if !layer.enabled
            || layer.is_tool_layer
            || (layer.global_passes > 1 && layer.focus_step_mm != 0.)
        {
            continue;
        }
        for entry in &layer.entries {
            if entry.output_enabled && entry.z_offset_mm == 0. {
                let change = if entry.passes_for_operation() > 1 {
                    entry.z_step_per_pass_mm
                } else {
                    0.
                };
                steps.insert(entry.id.to_string(), change);
            }
        }
    }
    steps
}

fn focus_preview(
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
) -> Result<Trace, String> {
    let model = profile
        .xtool_v2_model
        .as_deref()
        .and_then(v2::parse_v2_model)
        .ok_or("Unknown focus model.")?;
    let thickness = v2::resolve_v2_material_thickness_mm(model, project.material_height_mm)?;
    let config = v2::build_v2_compile_config(profile, model, thickness, Some(&project.layers))?;
    let steps = focus_steps(project);
    if model == beambench_xtool::XToolV2Model::P3 {
        let preview = beambench_xtool::v2_focus::p3_preview(plan, &config, &steps)?;
        return packed::p3_focus(&preview, &config, profile.max_speed_mm_min);
    }
    let sections = beambench_xtool::v2_focus::preview(plan, &config, &steps)?;
    let mut trace = Trace::new("xTool XF · verified relative focus and vector passes");
    trace.warnings.push("Z is relative to the starting focus. Timing excludes controller synchronization and settling.".into());
    for section in sections {
        focus_move(&mut trace, section.relative_z_mm)?;
        for m in section.moves {
            line(
                &mut trace,
                m.x,
                m.y,
                m.power,
                m.feed,
                if m.rapid { "XF RAPID" } else { "XF MARK" },
            )?;
        }
    }
    focus_move(&mut trace, 0.)?;
    Ok(trace)
}

fn focus_move(trace: &mut Trace, z: f64) -> Result<(), String> {
    let Some(last) = trace.motions.last() else {
        return Ok(());
    };
    let delta = z - last.z;
    if delta.abs() < 1e-6 {
        return Ok(());
    }
    trace.push(Motion {
        x: last.x,
        y: last.y,
        z,
        power: 0.,
        ms: delta.abs() * 60000. / 600.,
        command: format!("XF G91 G0 Z{delta:.3} F600 G90"),
        ..Default::default()
    })
}
