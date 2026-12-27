//! Offline vector-pass verification. Live compilation still rejects planner
//! Z steps. No job from this module is dispatched to a controller.
use crate::{
    XToolV2CompileConfig, XToolV2Model,
    v2_compiler::{self, V2Move},
    v2_galvo_xf, v2_verify,
};
use beambench_planner::ExecutionPlan;
use std::collections::BTreeMap;

fn compile_error(err: crate::XToolV2CompileError) -> String {
    use crate::XToolV2CompileError::*;
    match err {
        UnsupportedFeature(_) | RotaryUnsupported | FocusOutOfRange(_) => {
            format!("unsupported: {err}")
        }
        _ => err.to_string(),
    }
}

pub struct FocusSection {
    pub relative_z_mm: f64,
    pub moves: Vec<V2Move>,
}

/// Build the real XF container, unpack it again and compare the motion and
/// focus of each pass. The final return to starting height is mandatory.
pub fn preview(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
    steps: &BTreeMap<String, f64>,
) -> Result<Vec<FocusSection>, String> {
    if !matches!(
        config.model,
        XToolV2Model::F2Ultra | XToolV2Model::F2UltraUv
    ) {
        return Err("No verified relative XF focus mode for this model.".into());
    }
    v2_compiler::validate_common_config(config).map_err(compile_error)?;
    let lowered =
        v2_compiler::lower_with_steps(plan, config, Some(steps)).map_err(compile_error)?;
    let bounds = lowered.bounds_mm.ok_or("Empty focus job.")?;
    let mut encode = config.clone();
    encode.allow_experimental_galvo_z = true;
    let job =
        v2_galvo_xf::compile_galvo_xf(&lowered, &encode, bounds, true).map_err(compile_error)?;
    let heights: Vec<_> = lowered
        .sections
        .iter()
        .map(|s| -s.settings.z_depth_mm)
        .collect();
    let expected: Vec<_> = lowered.sections.into_iter().map(|s| s.moves).collect();
    let text = v2_verify::read_xf(&job, config, &expected)?;
    let (flat, decoded) = decode(&text, config.model.galvo_marker(), &heights)?;
    // Reject any extra Z word, including one buried inside a marking block.
    encode.allow_experimental_galvo_z = false;
    v2_verify::verify_motion(&flat, &encode, &expected)?;
    Ok(expected
        .into_iter()
        .zip(decoded)
        .map(|(moves, relative_z_mm)| FocusSection {
            moves,
            relative_z_mm,
        })
        .collect())
}

// Packed decimal words decode with zero padding. Only strip a complete,
// beam-off, synchronized lift in a gap between vector blocks. The ordinary
// XF verifier must still check the entire remaining motion stream.
fn decode(text: &str, marker: &str, heights: &[f64]) -> Result<(String, Vec<f64>), String> {
    let mut out = String::with_capacity(text.len());
    let mut levels = Vec::with_capacity(heights.len());
    let head = format!("# {marker} VECTOR HEAD");
    let mut z = 0.;
    let (body, end) = text.split_once("# END\n").ok_or("Missing XF end marker.")?;
    if end.trim_end() != format!("# {marker} TAIL\nG90\nG00 S00\nG01 F180000\nM0536 U00\nM06 P01") {
        return Err("Invalid XF shutdown or late focus return.".into());
    }
    let mut lines = body.lines();
    let mut gap = false;
    let mut lifted = false;
    while let Some(line) = lines.next() {
        if gap && line == "G00 S00" {
            if lifted || lines.next() != Some("G0102") || lines.next() != Some("G91") {
                return Err("Invalid XF lift start.".into());
            }
            let delta = lines
                .next()
                .and_then(|l| l.strip_prefix("G00Z"))
                .and_then(|s| s.strip_suffix("F0600"))
                .and_then(|s| s.parse::<f64>().ok())
                .ok_or("Invalid XF focus move.")?;
            if !delta.is_finite()
                || delta == 0.
                || lines.next() != Some("G90")
                || lines.next() != Some("G0103")
                || lines.next() != Some("G00F180000")
            {
                return Err("Invalid XF lift finish.".into());
            }
            z += delta;
            lifted = true;
            continue;
        }
        if gap && line != head {
            return Err("Unexpected command between XF sections.".into());
        }
        if line == head && !levels.is_empty() && !gap {
            return Err("Missing XF motion boundary.".into());
        }
        gap = line == "# motion_end";
        if line == head {
            if !heights
                .get(levels.len())
                .is_some_and(|expected| (expected - z).abs() <= 0.000501)
            {
                return Err("XF does not mark at the planned focus.".into());
            }
            levels.push(z);
            lifted = false;
        }
        out.push_str(line);
        out.push('\n');
    }
    if !gap || levels.len() != heights.len() || z.abs() > 1e-6 {
        return Err("Incomplete XF focus sequence or missing return.".into());
    }
    out.push_str("# END\n");
    out.push_str(end);
    Ok((out, levels))
}

/// Packed P3 data and independent inputs for the P-series replay.
pub struct P3Preview {
    pub bytes: Vec<u8>,
    pub start_v: f64,
    pub depths: Vec<f64>,
    pub moves: Vec<Vec<V2Move>>,
}

pub fn p3_preview(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
    steps: &BTreeMap<String, f64>,
) -> Result<P3Preview, String> {
    use crate::v2_pseries::{compile_pseries_bgcode, resolve_p3_lift};
    if config.model != XToolV2Model::P3 {
        return Err("Expected P3 lifting platform.".into());
    }
    v2_compiler::validate_common_config(config).map_err(compile_error)?;
    let lowered =
        v2_compiler::lower_with_steps(plan, config, Some(steps)).map_err(compile_error)?;
    let start_v = resolve_p3_lift(config).map_err(compile_error)?;
    let mut depths = Vec::new();
    for s in &lowered.sections {
        let depth = s.settings.z_depth_mm;
        if !depth.is_finite() || depth > config.material_thickness_mm || depth < 0. {
            return Err("P3 focus exceeds the material thickness.".into());
        }
        for mv in &s.moves {
            let (x, y) = config.corrected(mv.x, mv.y);
            config.check_output_point(x, y).map_err(compile_error)?;
        }
        depths.push(depth);
    }
    let bounds = lowered.bounds_mm.ok_or("Missing P3 focus bounds.")?;
    let job = compile_pseries_bgcode(&lowered, config, bounds).map_err(compile_error)?;
    Ok(P3Preview {
        bytes: job.bytes,
        start_v,
        depths,
        moves: lowered.sections.into_iter().map(|s| s.moves).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lift_must_be_complete_in_the_correct_gap_and_return() {
        let block = "# GS004-4 VECTOR HEAD\n# motion_end\n";
        let down = "G00 S00\nG0102\nG91\nG00Z-00.50F0600\nG90\nG0103\nG00F180000\n";
        let up = down.replace("Z-", "Z");
        let tail = "# END\n# GS004-4 TAIL\nG90\nG00 S00\nG01 F180000\nM0536 U00\nM06 P01\n";
        let data = format!("{block}{down}{block}{up}{tail}");
        let check = |s: &str| decode(s, "GS004-4", &[0., -0.5]);
        assert_eq!(check(&data).unwrap().1, [0., -0.5]);
        assert!(check(&format!("{block}{down}{block}{tail}{up}")).is_err());
        for (from, to) in [
            ("M0536 U00", "M0536 U10"),
            ("M06 P01", ""),
            ("G00 S00", "G00 S10"),
            ("G91", "G90"),
            ("# motion_end", ""),
            ("G0103", "G0102"),
            ("F0600", "F0300"),
            ("Z-00.50", "Z-01.00"),
            ("G90\n", ""),
            (&up, ""),
            (down, ""),
        ] {
            assert!(check(&data.replacen(from, to, 1)).is_err(), "{from}");
        }
    }
}
