//! Validate the generated controller files against the lowered movements.
mod packed;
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
    let last = trace.motions.last().map(|p| (p.x, p.y)).unwrap_or_default();
    let distance = (x - last.0).hypot(y - last.1);
    trace.push(Motion {
        x,
        y,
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
) -> Result<Trace, String> {
    output::require_planar_output(plan, &project.layers, driver)
        .map_err(|s| format!("unsupported: {s}"))?;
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
            "X1-PW20-01",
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
