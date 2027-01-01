//! Check the behavior behind each exclusion, without counting it as a
//! successful hardware capability or passing a partial job to playback.
use super::{Serialize, Target, Trace, validate};

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LimitationCheck {
    Rejected,
    NoRotarySupport,
    UnpoweredDwell,
    BinaryOnly,
    SimulatedLiftOnly,
}

pub(super) fn check(
    target: &Target,
    id: &str,
    output: Result<Trace, String>,
) -> Result<LimitationCheck, String> {
    match (target.driver, id) {
        ("lihuiyu" | "hpgl", "grayscale") => {
            // A plotter uses pen up/down, and a Nano switches the beam on/off.
            // Check that the full tile survived and the conversion was reported.
            let trace = output?;
            validate(target, "raster", &trace)?;
            let notice = if target.driver == "hpgl" {
                "constant pen strokes"
            } else {
                "converted variable power to binary output"
            };
            if !trace.warnings.iter().any(|s| s.contains(notice))
                || trace
                    .motions
                    .iter()
                    .any(|m| m.power != 0. && m.power != 100.)
            {
                return Err("Expected binary-only marking with a conversion warning.".into());
            }
            Ok(LimitationCheck::BinaryOnly)
        }
        ("laserpecker", "focus") => {
            // Generic G-code can express this with a simulated lift. Stock
            // profiles do not establish per-pass hardware support.
            let trace = output?;
            validate(target, id, &trace)?;
            // Replay the same project on the stock profile, leaving the
            // simulated lift on a disposable copy of its settings.
            let job = super::fixtures::build(target, &mut target.profile.clone(), id)?;
            let stock = super::generate(target, "current", Some(job))?;
            validate(target, "passes", &stock)?;
            if stock.motions.iter().any(|m| m.z.abs() > 0.001) {
                return Err("Stock profile emitted unexpected Z motion.".into());
            }
            Ok(LimitationCheck::SimulatedLiftOnly)
        }
        ("xtool_m1", "dots") => {
            // Native M1 output can encode the pauses. Dynamic power at
            // zero speed does not prove that a stationary mark is made.
            let trace = output?;
            if trace.motions.iter().any(|m| m.power != 0.)
                || trace
                    .motions
                    .windows(2)
                    .filter(|w| {
                        let m = &w[1];
                        m.command.starts_with("G4 ")
                            && (m.ms - 20.).abs() < 0.01
                            && w[0].x == m.x
                            && w[0].y == m.y
                    })
                    .count()
                    < 2
            {
                return Err("Expected repeated unpowered 20 ms dwells in M1 replay.".into());
            }
            Ok(LimitationCheck::UnpoweredDwell)
        }
        (driver, job) => {
            // Match the feature-specific failure. An unrelated error (such
            // as invalid bounds or an empty plan) must fail the check.
            let expected = match (driver, job) {
                ("xtool_d1", "dots") => "does not support generated command G4",
                ("smoothieware", "dots") => "cannot produce stationary pulses",
                ("lihuiyu", "dots") => "does not accept dot mode segments",
                ("bsl", "focus") if target.profile.relative_lift_blocked() => {
                    "Relative Z is blocked for this lift."
                }
                ("bsl", "dots") => "uses Dot Mode, which galvo output does not support",
                ("aliencell_wifi", "dots") => "cannot represent Dot Mode",
                ("xtool_v2", "dots") => "Dot Mode is not supported",
                ("hpgl" | "trocen" | "topwisdom", "dots") => "does not support Dot Mode",
                ("hpgl" | "trocen" | "topwisdom", "rotary") => "does not support rotary-enabled",
                ("hpgl" | "trocen" | "topwisdom", "focus") => "cannot encode per-pass Z movement",
                ("trocen" | "topwisdom", "grayscale") => "does not support grayscale",
                ("lihuiyu", "rotary") => "does not report an absolute current position",
                ("xtool_v2", "rotary") => "xTool V2 does not support rotary attachments",
                ("aliencell_wifi", "rotary") => "No rotary archive encoding",
                ("laserpecker" | "xtool_d1" | "xtool_m1", "rotary") => {
                    "requires its own rotary mode"
                }
                ("xtool_d1" | "xtool_m1" | "xtool_v2" | "aliencell_wifi" | "lihuiyu", "focus") => {
                    "cannot represent Z offsets or focus changes"
                }
                _ => return Err(format!("Missing limitation check for {driver} {job}.")),
            };
            match output {
                Err(message) if message.contains(expected) => {
                    if job == "rotary"
                        && matches!(
                            driver,
                            "laserpecker" | "xtool_d1" | "xtool_m1" | "aliencell_wifi"
                        )
                    {
                        Ok(LimitationCheck::NoRotarySupport)
                    } else {
                        Ok(LimitationCheck::Rejected)
                    }
                }
                Err(message) => Err(format!("Expected '{expected}', got: {message}")),
                Ok(_) => Err(format!(
                    "Unexpected output for {driver} {job}. Review support before enabling it."
                )),
            }
        }
    }
}
