//! Commands from the bundled G-code presets. Only recognize a manufacturer's
//! exact commands in a matching profile. Never treat arbitrary macros as moves.
use super::{Flavor, Gate, Replay, Trace};

impl Replay<'_> {
    pub(super) fn preset_command(&mut self, line: &str, trace: &mut Trace) -> Result<bool, String> {
        if self.flavor != Flavor::Grbl
            || self
                .profile
                .custom_gcode_dialect
                .as_ref()
                .is_some_and(|d| d.enabled)
        {
            return Ok(false);
        }
        let Some(id) = self.profile.preset_id.as_deref() else {
            return Ok(false);
        };
        if (id == "flux_beambox_ii"
            && matches!(
                line,
                "M136P173"
                    | "M136P5Q1000"
                    | "M136P1"
                    | "M136P3"
                    | "M171"
                    | "M172"
                    | "M137P34"
                    | "M136P6"
                    | "M136P2"
                    | "M136P4"
            ))
            || (crate::ops::profiles::flux_bridge(id)
                && matches!(line, "B1" | "B5" | "B34" | "B2" | "B6" | "M171" | "M172"))
            || (matches!(id, "wecreat_lumos_diode_10w" | "wecreat_lumos_fiber_50w")
                && matches!(line, "M1S0" | "M1S1" | "M38F48"))
        {
            return Ok(true);
        }
        // The source table owns switches between layers and their power scales.
        // These commands appear only in a stock header or footer.
        if !matches!(
            line,
            "JOB_START" | "G28 Z0" | "G28" | "G4M1000" | "G22" | "T0M6" | "T1M6"
        ) && !line.starts_with(['$', 'S', 'M'])
        {
            return Ok(false);
        }
        if !self
            .profile
            .job_header_gcode
            .lines()
            .chain(self.profile.job_footer_gcode.lines())
            .any(|cmd| cmd.trim() == line)
        {
            return Ok(false);
        }
        let note = match (id, line) {
            (
                "longer_nano_6w"
                | "longer_nano_pro_12w"
                | "longer_nano_duo_450nm"
                | "longer_nano_duo_1064nm",
                "$nano/work/mode=1",
            )
            | ("longer_nano_duo_450nm", "T0M6")
            | ("longer_nano_duo_1064nm", "T1M6") => {
                "Nano engraving mode and laser selection are treated as setup without motion."
            }
            ("laserpecker_lx2", "START_PRINT") => {
                "START_PRINT is treated as setup. Internal actions and delays are unknown."
            }
            (
                "wecreat_lumos" | "wecreat_lumos_455nm" | "wecreat_lumos_1064nm",
                "M15S1" | "M16" | "M57A130B120" | "M107X-60Y-60" | "M19S0" | "M18S1" | "M18S0",
            ) => {
                "Lumos startup parameters and laser selection are treated as setup without motion. Firmware effects are unverified."
            }
            ("wecreat_lumos_flex" | "wecreat_lumos_fiber_50w" | "wecreat_lumos_diode_10w", _) => {
                "Lumos startup parameters and laser selection are treated as setup without motion. Firmware effects are unverified."
            }
            ("wecreat_vision" | "wecreat_vision_pro" | "wecreat_vista", _) => {
                "Vision and Vista fan commands are treated as setup without motion. Firmware effects are unverified."
            }
            (
                "xtool_f1_455nm"
                | "xtool_f1_1064nm"
                | "xtool_f1_ultra_455nm"
                | "xtool_f1_ultra_1064nm",
                "$L" | "$P" | "M114S1" | "M114S2" | "M116A127B127" | "M6" | "G22",
            ) => {
                "F1 startup, laser selection and shutdown are treated as setup without motion. Firmware effects are unverified."
            }
            (
                "xtool_s1_10w" | "xtool_s1_20w" | "xtool_s1_40w",
                "$L" | "M109 S1" | "M96 S0" | "M110 X1Y1Z1" | "M7 S1",
            ) => {
                "S1 startup commands are treated as setup without motion. Firmware effects are unverified."
            }
            ("xtool_f1_ultra_1064nm", "G4M1000") => {
                "The F1 Ultra fiber selection delay is modeled as one second."
            }
            (
                "aliencell_x1_20_40w_usb_1074"
                | "aliencell_x1_60w_usb_1074"
                | "aliencell_x1_lite_usb"
                | "aliencell_x1_lite_60w_usb",
                "JOB_START"
                | "SET_PIN PIN=cross_laser VALUE=0"
                | "SET_PIN PIN=cross_laser VALUE=1"
                | "M400"
                | "M107T30"
                | "M109T30",
            ) => {
                "Aliencell job setup, pointer and fan commands are treated as stationary. Check firmware and Z clearance before use."
            }
            (
                "aliencell_x1_usb"
                | "aliencell_x1_60w_usb"
                | "aliencell_x1_lite_usb"
                | "aliencell_e1_usb",
                "G28 Z0" | "G28" | "M84",
            ) => {
                "Aliencell USB homing assumes a direct laser-off return to zero at rapid speed. Switch travel and settling are excluded."
            }
            (
                "creality_falcon_t1c_450nm" | "creality_falcon_t1c_1030nm",
                "M500 D11" | "M500 D12",
            ) => "",
            (
                "laserpecker_lp2_plus"
                | "laserpecker_lp2_plus_slide"
                | "laserpecker_lp4"
                | "laserpecker_lp5"
                | "laserpecker_lp4_450nm"
                | "laserpecker_lp4_1064nm"
                | "laserpecker_lp5_450nm"
                | "laserpecker_lp5_1064nm"
                | "laserpecker_lp4_slide_450nm"
                | "laserpecker_lp4_slide_1064nm"
                | "laserpecker_lp5_slide_450nm"
                | "laserpecker_lp5_slide_1064nm",
                "M3010" | "M3011" | "M3030" | "M3031",
            ) => "",
            _ => return Ok(false),
        };
        if self.gate != Gate::Off && self.power_word != 0. {
            return Err("Vendor setup command while the laser is powered.".into());
        }
        if !note.is_empty() && !trace.warnings.iter().any(|w| w == note) {
            trace.warnings.push(note.into());
        }
        match line {
            "G4M1000" => self.push(trace, line, 1000., false)?,
            "G28 Z0" | "G28" => {
                let from = self.pos;
                if line == "G28 Z0" {
                    self.pos[2] = 0.;
                } else {
                    self.pos = [0.; 4];
                }
                let distance = from
                    .into_iter()
                    .zip(self.pos)
                    .fold(0_f64, |d, (a, b)| d.hypot(a - b));
                self.push(trace, line, distance * 60_000. / self.rapid_speed, false)?;
            }
            _ => {}
        }
        Ok(true)
    }
}
