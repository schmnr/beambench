//! Controller-bound door input polarity used to monitor a marking job.

#[derive(Debug)]
pub struct DoorInput {
    pub(super) controller_sha256: String,
    pub(super) input_bit: u8,
    permissive_high: bool,
}

impl DoorInput {
    pub fn controller_fingerprint(&self) -> &str {
        &self.controller_sha256
    }

    /// The caller supplies readings from the same profile and controller, in
    /// closed, open and closed-again order. Only the configured input may vary.
    pub fn from_comparison(controller_sha256: &str, input_bit: u8, masks: &[u32]) -> Option<Self> {
        let [closed, open, reclosed] = masks else {
            return None;
        };
        let bit = 1u32.checked_shl(input_bit.into())?;
        if closed != reclosed || closed ^ open != bit {
            return None;
        }
        Self::from_alarm(controller_sha256, input_bit, closed & bit == 0)
    }

    /// Bind the configured alarm polarity to the controller read at preflight.
    pub fn from_alarm(controller_sha256: &str, input_bit: u8, active_high: bool) -> Option<Self> {
        if input_bit >= 32
            || controller_sha256.len() != 64
            || !controller_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        Some(Self {
            controller_sha256: controller_sha256.to_ascii_lowercase(),
            input_bit,
            permissive_high: !active_high,
        })
    }

    pub fn matches_input(&self, word: u32) -> bool {
        (word & (1u32 << self.input_bit) != 0) == self.permissive_high
    }
}

/// Compatibility name for callers using operator-labelled input comparisons.
pub type ObservedCover = DoorInput;
