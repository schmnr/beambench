//! Interpret the source mode and selector saved for a galvo laser.
use beambench_core::galvo::{BslSourceSelector, GalvoSourceKind};
use serde::Serialize;

/// Value and Mask in the LCS2 masked-port convention.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
pub struct BslSourceOutput {
    pub output_bit: u8,
    pub value: u32,
    pub mask: u32,
}

impl BslSourceOutput {
    pub fn for_marking(selector: BslSourceSelector, source: GalvoSourceKind) -> Option<Self> {
        let high = match source {
            GalvoSourceKind::Diode => selector.active_high,
            GalvoSourceKind::Fiber => !selector.active_high,
            _ => return None,
        };
        let mask = 1_u32.checked_shl(u32::from(selector.output_bit))?;
        Some(Self {
            output_bit: selector.output_bit,
            value: if high { mask } else { 0 },
            mask,
        })
    }

    /// A laser with one source has nothing to switch: no output is written
    /// and none is watched.
    pub fn unswitched() -> Self {
        Self {
            output_bit: 0,
            value: 0,
            mask: 0,
        }
    }

    pub fn is_switched(&self) -> bool {
        self.mask != 0
    }
}

/// A validated source change for ordinary marking with the output gate disabled.
#[derive(Debug, Copy, Clone)]
pub struct SourceSetup {
    kind: GalvoSourceKind,
    mode: u32,
    output: BslSourceOutput,
    curve: super::pulses::MopaPowerCurve,
}

impl SourceSetup {
    pub fn new(
        kind: GalvoSourceKind,
        saved_mode: Option<u32>,
        output: Option<BslSourceOutput>,
    ) -> Result<Self, String> {
        let mode = saved_mode.ok_or("The machine profile is missing the saved controller mode.")?;
        // factory stores MOPA (3) for the fiber source and PWM (0) for its
        // diode. A fiber saved with any other type is a standard fiber, which
        // takes power and frequency. Type 0 is the PWM signal, which UV and
        // CO₂ sources take as well and a fiber never does.
        if !matches!(
            (kind, mode),
            (GalvoSourceKind::Fiber, 1..)
                | (
                    GalvoSourceKind::Diode | GalvoSourceKind::Uv | GalvoSourceKind::Co2,
                    0
                )
        ) {
            return Err(format!(
                "Unsupported saved controller mode {mode} for the {kind:?} source."
            ));
        }
        let output = output.ok_or(
            "This laser's settings do not say how it switches between its two laser sources, so Beam Bench cannot choose one.",
        )?;
        if output.is_switched()
            && (1_u32.checked_shl(u32::from(output.output_bit)) != Some(output.mask)
                || (output.value != 0 && output.value != output.mask))
            || (!output.is_switched() && output != BslSourceOutput::unswitched())
        {
            return Err(
                "The selector requires a single output bit and matching masked value.".into(),
            );
        }
        Ok(Self {
            kind,
            mode,
            output,
            curve: Default::default(),
        })
    }

    pub fn with_mopa_curve(mut self, curve: super::pulses::MopaPowerCurve) -> Self {
        self.curve = curve;
        self
    }

    pub fn mopa_curve(&self) -> super::pulses::MopaPowerCurve {
        self.curve
    }

    /// A fiber without a MOPA oscillator: power and frequency, no pulse width.
    pub fn is_standard_fiber(&self) -> bool {
        self.kind == GalvoSourceKind::Fiber && self.mode != 3
    }

    pub fn mode(&self) -> u32 {
        self.mode
    }

    pub fn output(&self) -> BslSourceOutput {
        self.output
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_laser_that_cannot_switch_between_its_sources_says_so() {
        let message = SourceSetup::new(GalvoSourceKind::Fiber, Some(3), None).unwrap_err();
        assert_eq!(
            message,
            "This laser's settings do not say how it switches between its two laser sources, so Beam Bench cannot choose one."
        );
    }
    use super::*;

    #[test]
    fn uv_and_co2_sources_take_the_same_signal_as_a_diode() {
        let one = Some(BslSourceOutput::unswitched());
        for kind in [GalvoSourceKind::Uv, GalvoSourceKind::Co2] {
            let setup = SourceSetup::new(kind, Some(0), one).unwrap();
            assert_eq!(setup.mode(), 0);
            assert!(!setup.is_standard_fiber());
            assert!(SourceSetup::new(kind, Some(1), one).is_err());
        }
    }

    #[test]
    fn a_diode_with_an_unknown_mode_is_still_refused() {
        let one = Some(BslSourceOutput::unswitched());
        assert!(SourceSetup::new(GalvoSourceKind::Diode, Some(0), one).is_ok());
        for mode in [1, 3, 5] {
            assert!(SourceSetup::new(GalvoSourceKind::Diode, Some(mode), one).is_err());
        }
        // Mode 0 is the PWM signal, never a fiber's.
        assert!(SourceSetup::new(GalvoSourceKind::Fiber, Some(0), one).is_err());
        assert!(SourceSetup::new(GalvoSourceKind::Fiber, Some(1), one).is_ok());
    }

    #[test]
    fn a_laser_with_one_source_switches_no_output() {
        let single = SourceSetup::new(
            GalvoSourceKind::Fiber,
            Some(3),
            Some(BslSourceOutput::unswitched()),
        )
        .unwrap();
        assert!(!single.output().is_switched());
        // A value without a mask is not a way to say "nothing to switch".
        let stray = BslSourceOutput {
            output_bit: 4,
            value: 0,
            mask: 0,
        };
        assert!(SourceSetup::new(GalvoSourceKind::Fiber, Some(3), Some(stray)).is_err());
        // A profile that names no output at all is still refused.
        let error = SourceSetup::new(GalvoSourceKind::Fiber, Some(3), None).unwrap_err();
        assert!(error.contains("cannot choose one"), "{error}");
    }
}
