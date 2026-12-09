//! Interpret the source mode and selector saved for a G3.
use beambench_core::galvo::{G3SourceSelector, GalvoSourceKind};
use serde::Serialize;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod windows;

/// Value and Mask in the LCS2 masked-port convention.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
pub struct BslSourceOutput {
    pub output_bit: u8,
    pub value: u32,
    pub mask: u32,
}

impl BslSourceOutput {
    pub fn for_marking(selector: G3SourceSelector, source: GalvoSourceKind) -> Option<Self> {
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
}

/// A validated source change for ordinary marking with the output gate disabled.
#[derive(Debug, Copy, Clone)]
pub struct SourceSetup {
    mode: u32,
    output: BslSourceOutput,
}

impl SourceSetup {
    pub fn new(
        kind: GalvoSourceKind,
        saved_mode: Option<u32>,
        output: Option<BslSourceOutput>,
    ) -> Result<Self, String> {
        let mode = saved_mode.ok_or("The machine profile is missing the saved controller mode.")?;
        // factory stores MOPA (3) for the G3 fiber source and PWM (0) for its diode.
        if !matches!(
            (kind, mode),
            (GalvoSourceKind::Fiber, 3) | (GalvoSourceKind::Diode, 0)
        ) {
            return Err(format!(
                "Unsupported saved controller mode {mode} for the {kind:?} source."
            ));
        }
        let output = output.ok_or("The machine profile is missing the G3 source selector.")?;
        if 1_u32.checked_shl(u32::from(output.output_bit)) != Some(output.mask)
            || (output.value != 0 && output.value != output.mask)
        {
            return Err(
                "The G3 selector requires a single output bit and matching masked value.".into(),
            );
        }
        Ok(Self { mode, output })
    }

    pub fn mode(&self) -> u32 {
        self.mode
    }

    pub fn output(&self) -> BslSourceOutput {
        self.output
    }
}
