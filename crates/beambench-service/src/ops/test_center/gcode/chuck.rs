//! Native chuck settings from the manufacturer profiles. Keep these out of
//! the saved profile and the live dispatcher's generic axis substitution.
use super::{ControllerModel, MachineProfile, RotaryAxis};
use beambench_core::RotaryType;
use beambench_grbl::GcodeConfig;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Chuck {
    D1,
    Lx1,
    Lp,
}

fn mode(driver: &str, id: &str) -> Option<Chuck> {
    match (driver, id) {
        (
            "xtool_d1",
            "xtool_d1_5w_10w_usb"
            | "xtool_d1_5w_10w_wifi"
            | "xtool_d1_pro_5w_10w_usb"
            | "xtool_d1_pro_5w_10w_wifi"
            | "xtool_d1_pro_20w_usb"
            | "xtool_d1_pro_20w_wifi"
            | "xtool_d1_pro_40w_usb"
            | "xtool_d1_pro_40w_wifi"
            | "xtool_d1_pro_ir_usb"
            | "xtool_d1_pro_ir_wifi",
        ) => Some(Chuck::D1),
        ("laserpecker", "laserpecker_lx1") => Some(Chuck::Lx1),
        (
            "laserpecker",
            "laserpecker_lp2_plus"
            | "laserpecker_lp4"
            | "laserpecker_lp4_450nm"
            | "laserpecker_lp4_1064nm",
        ) => Some(Chuck::Lp),
        _ => None,
    }
}

pub(in super::super) fn chuck_pitch(driver: &str, id: &str) -> Option<f64> {
    Some(match mode(driver, id)? {
        Chuck::D1 => 128.,
        Chuck::Lx1 => 32.,
        Chuck::Lp => 256.,
    })
}

impl Chuck {
    pub(super) fn for_profile(
        model: ControllerModel,
        p: &MachineProfile,
    ) -> Result<Option<Self>, String> {
        if !p.rotary_enabled {
            return Ok(None);
        }
        let driver = match model {
            ControllerModel::XToolD1 => "xtool_d1",
            ControllerModel::LaserPecker => "laserpecker",
            _ => return Ok(None),
        };
        let id = p.preset_id.as_deref().unwrap_or_default();
        let Some(mode) = mode(driver, id) else {
            return Ok(None);
        };
        if p.rotary_axis != RotaryAxis::Y
            || p.rotary_type != RotaryType::Chuck
            || Some(p.rotary_mm_per_rotation) != chuck_pitch(driver, id)
            || !p
                .rotary_command_scale()
                .is_some_and(|s| s.is_finite() && s != 0.)
            || p.custom_gcode_dialect.as_ref().is_some_and(|d| d.enabled)
        {
            return Err("unsupported: This native chuck needs its matching Y calibration and standard output.".into());
        }
        Ok(Some(mode))
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::D1 => "xTool D1 native RA2 chuck · M102",
            Self::Lx1 => "LaserPecker LX1 Rotation · Y chuck",
            Self::Lp => "LaserPecker rotary extension · M3032 Y chuck",
        }
    }

    pub(super) fn prepare(self, config: &mut GcodeConfig) -> Result<(), String> {
        let prefix = config.gcode_prefix.trim();
        match self {
            // M102 carries the multiplier. Do not also apply GRBL scaling.
            Self::D1 => config.rotary = None,
            Self::Lx1 if prefix.is_empty() && config.gcode_suffix.trim().is_empty() => {
                config.gcode_prefix = "`".into();
                config.gcode_suffix = "M5\n=".into();
            }
            Self::Lp
                if matches!(prefix, "M3030" | "M3030\nM3010" | "M3030\nM3011")
                    && config.gcode_suffix.trim().is_empty() =>
            {
                config.gcode_prefix = prefix.replacen("M3030", "M3032", 1);
                config.gcode_suffix = "M5\nM3030".into();
            }
            _ => return Err("unsupported: Unrecognized rotary setup commands.".into()),
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
enum Phase {
    Setup,
    Active,
    Finished,
}

pub(super) struct Decoder {
    mode: Chuck,
    phase: Phase,
    scale: Option<f64>,
}
impl Decoder {
    pub(super) fn new(mode: Chuck) -> Self {
        Self {
            mode,
            phase: Phase::Setup,
            scale: None,
        }
    }
    pub(super) fn d1_scale(&self) -> Option<f64> {
        self.scale
    }
    pub(super) fn finish(&self) -> Result<(), String> {
        if self.phase != Phase::Finished {
            return Err("Missing chuck exit command.".into());
        }
        Ok(())
    }

    pub(super) fn consume(&mut self, line: &str, off: bool) -> Result<bool, String> {
        let mut scale = self.scale;
        let next = match (self.mode, line) {
            (Chuck::D1, _) if line.starts_with("M102 S") => {
                let multiplier = line[6..]
                    .parse::<f64>()
                    .map_err(|_| "Invalid M102 multiplier.")?;
                if !multiplier.is_finite() || multiplier == 0. {
                    return Err("Invalid M102 multiplier.".into());
                }
                scale = Some(multiplier);
                Phase::Active
            }
            (Chuck::Lx1, "`") | (Chuck::Lp, "M3032") => Phase::Active,
            (Chuck::Lx1, "=") | (Chuck::Lp, "M3030") | (Chuck::D1, "M18") => Phase::Finished,
            (_, "M101" | "M3031") => {
                return Err("Unexpected flat or slide mode in a rotary job.".into());
            }
            _ => {
                if self.phase != Phase::Active
                    && !matches!(line, "G90" | "G21" | "M5" | "M17 S1" | "M106 S0" | "")
                    && !line.starts_with("M205 ")
                {
                    return Err("Job command outside chuck mode.".into());
                }
                return Ok(false);
            }
        };
        if !off
            || !matches!(
                (&self.phase, &next),
                (Phase::Setup, Phase::Active) | (Phase::Active, Phase::Finished)
            )
        {
            return Err("Invalid or powered chuck mode change.".into());
        }
        self.scale = scale;
        self.phase = next;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoder_requires_a_single_complete_unpowered_mode_cycle() {
        for (mode, begin, end) in [
            (Chuck::Lp, "M3032", "M3030"),
            (Chuck::Lx1, "\u{60}", "="),
            (Chuck::D1, "M102 S-1.28", "M18"),
        ] {
            let mut d = Decoder::new(mode);
            assert!(d.consume("G1 X10", true).is_err());
            assert!(d.consume(begin, false).is_err());
            assert_eq!(d.d1_scale(), None);
            assert_eq!(d.consume(begin, true), Ok(true));
            assert!(d.consume(begin, true).is_err());
            assert!(d.consume("M3031", true).is_err());
            assert!(d.finish().is_err());
            assert!(d.consume(end, false).is_err());
            assert_eq!(d.consume(end, true), Ok(true));
            assert!(d.consume("G0 X1", true).is_err());
            d.finish().unwrap();
        }
        for bad in ["M102 S0", "M102 SNaN", "M102 S-1 Y8"] {
            assert!(Decoder::new(Chuck::D1).consume(bad, true).is_err());
        }
    }
}
