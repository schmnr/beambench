//! Curated, strictly allowlisted Ruida EEPROM register map and validators.
//!
//! Only explicitly verified Ruida memory addresses may be read or written via
//! the machine-settings workflow. Arbitrary or unverified addresses are
//! rejected fail-closed before any command is encoded or transmitted.
//!
//! Wire framing:
//! - Read (`0xDA 0x00 <addr_hi> <addr_lo>`): returns a 9-byte `0xDA 0x01`
//!   reply carrying a 5-byte 35-bit unsigned integer value.
//! - Write (`0xDA 0x01 <addr_hi> <addr_lo> <val_5> <copy_val_5>`): 14-byte
//!   command repeating the 5-byte value twice for integrity, followed by
//!   readback verification via `0xDA 0x00`.
//!
//! Address sources:
//! - MIT-licensed PiLight (`crates/core/src/ruida.rs`, commit `1aed62f`):
//!   `0x0026` (`MEM_BED_X`), `0x0036` (`MEM_BED_Y`).
//! - EduTechWiki (UNIGE) Ruida controller protocol & parameter table:
//!   `0x0005` (`G0 Velocity` / idle speed), `0x020A` (`Idle Acc` / G0 accel),
//!   `0x0201` (`Start Speed` / turn velocity), `0x000C` (`Home Velocity`),
//!   `0x0010` (`System Control Mode` / return position bits `0xC000`),
//!   `0x0021`/`0x0031` (`Axis Precision 1/2` — X/Y step length),
//!   `0x0026`/`0x0036` (`Axis Range 1/2` — X/Y max travel),
//!   `0x0020`/`0x0030` (`Axis Control Para 1/2` — home/direction/limit polarity),
//!   `0x0012`/`0x0013` (`Laser Min/Max Power 1`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MEMORY_IDLE_SPEED: u16 = 0x0005;
pub const MEMORY_HOME_SPEED: u16 = 0x000C;
pub const MEMORY_SYSTEM_CONTROL_MODE: u16 = 0x0010;
pub const MEMORY_LASER1_MIN_POWER: u16 = 0x0012;
pub const MEMORY_LASER1_MAX_POWER: u16 = 0x0013;
pub const MEMORY_X_AXIS_CONTROL: u16 = 0x0020;
pub const MEMORY_X_STEP_LENGTH: u16 = 0x0021;
pub const MEMORY_X_MAX_TRAVEL: u16 = 0x0026;
pub const MEMORY_Y_AXIS_CONTROL: u16 = 0x0030;
pub const MEMORY_Y_STEP_LENGTH: u16 = 0x0031;
pub const MEMORY_Y_MAX_TRAVEL: u16 = 0x0036;
pub const MEMORY_START_SPEED: u16 = 0x0201;
pub const MEMORY_IDLE_ACCEL: u16 = 0x020A;

pub const RETURN_POSITION_MASK: u64 = 0xC000;
pub const RETURN_POSITION_ORIGIN: u64 = 0x0000;
pub const RETURN_POSITION_NONE: u64 = 0x4000;
pub const RETURN_POSITION_ABSOLUTE_ORIGIN: u64 = 0x8000;

pub const AXIS_CONTROL_DIR_POLARITY: u64 = 0x0001;
pub const AXIS_CONTROL_LIMIT_POLARITY: u64 = 0x0002;
pub const AXIS_CONTROL_KEYPAD_POLARITY: u64 = 0x0004;
pub const AXIS_CONTROL_AUTO_HOME: u64 = 0x0080;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuidaSettingGroup {
    User,
    Vendor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuidaSettingValueKind {
    Number,
    ReturnPosition,
    AxisControlBitmask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuidaCalibrationAxis {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RuidaSettingSpec {
    pub address: u16,
    pub id: &'static str,
    pub key: &'static str,
    pub group: RuidaSettingGroup,
    pub value_kind: RuidaSettingValueKind,
    pub scale: f64,
    pub unit: Option<&'static str>,
    pub raw_min: u64,
    pub raw_max: u64,
    pub default_raw: u64,
    pub calibratable_axis: Option<RuidaCalibrationAxis>,
    pub source: &'static str,
}

impl RuidaSettingSpec {
    pub fn raw_to_display(&self, raw: u64) -> f64 {
        raw as f64 / self.scale
    }

    pub fn min_display(&self) -> f64 {
        self.raw_to_display(self.raw_min)
    }

    pub fn max_display(&self) -> f64 {
        self.raw_to_display(self.raw_max)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuidaSettingValue {
    pub address: u16,
    pub id: String,
    pub key: String,
    pub group: RuidaSettingGroup,
    pub value_kind: RuidaSettingValueKind,
    pub raw_value: u64,
    pub display_value: f64,
    pub scale: f64,
    #[serde(default)]
    pub unit: Option<String>,
    pub min_display: f64,
    pub max_display: f64,
    pub raw_min: u64,
    pub raw_max: u64,
    #[serde(default)]
    pub calibratable_axis: Option<RuidaCalibrationAxis>,
    pub source: String,
}

impl RuidaSettingValue {
    pub fn from_spec(spec: &RuidaSettingSpec, raw_value: u64) -> Self {
        Self {
            address: spec.address,
            id: spec.id.to_string(),
            key: spec.key.to_string(),
            group: spec.group,
            value_kind: spec.value_kind,
            raw_value,
            display_value: spec.raw_to_display(raw_value),
            scale: spec.scale,
            unit: spec.unit.map(str::to_string),
            min_display: spec.min_display(),
            max_display: spec.max_display(),
            raw_min: spec.raw_min,
            raw_max: spec.raw_max,
            calibratable_axis: spec.calibratable_axis,
            source: spec.source.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RuidaSettingsError {
    #[error("Laser 1 requires a minimum power no greater than the maximum, both within 0–100%.")]
    InvalidPowerRange,
    #[error("Ruida EEPROM address {address:#06x} is not in the curated safety allowlist")]
    AddressNotAllowlisted { address: u16 },
    #[error(
        "Ruida setting {id} ({address:#06x}) value {value} is outside allowed range {min}..={max}"
    )]
    ValueOutOfBounds {
        id: &'static str,
        address: u16,
        value: u64,
        min: u64,
        max: u64,
    },
    #[error(
        "Ruida setting {id} ({address:#06x}) has an unsupported return-position bit combination {bits:#06x}"
    )]
    InvalidReturnPosition {
        id: &'static str,
        address: u16,
        bits: u64,
    },
}

/// Curated, safety-allowlisted Ruida EEPROM registers.
///
/// User Settings are safe operational motion parameters; Vendor Settings
/// govern axis scaling, bed travel, homing/direction polarity, and tube power
/// limits and must stay collapsed behind a caution notice in the UI.
pub const RUIDA_SETTING_ALLOWLIST: &[RuidaSettingSpec] = &[
    // --- User Settings ---
    RuidaSettingSpec {
        address: MEMORY_IDLE_SPEED,
        id: "0x0005",
        key: "idle_speed_mm_s",
        group: RuidaSettingGroup::User,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1_000.0,
        unit: Some("mm/s"),
        raw_min: 1_000,
        raw_max: 2_000_000,
        default_raw: 200_000,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x0005 G0 Velocity (um/s)",
    },
    RuidaSettingSpec {
        address: MEMORY_IDLE_ACCEL,
        id: "0x020A",
        key: "idle_accel_mm_s2",
        group: RuidaSettingGroup::User,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1_000.0,
        unit: Some("mm/s²"),
        raw_min: 10_000,
        raw_max: 50_000_000,
        default_raw: 3_000_000,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x020A Idle Acc / G0 Acc (um/s^2)",
    },
    RuidaSettingSpec {
        address: MEMORY_START_SPEED,
        id: "0x0201",
        key: "start_speed_mm_s",
        group: RuidaSettingGroup::User,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1_000.0,
        unit: Some("mm/s"),
        raw_min: 1_000,
        raw_max: 500_000,
        default_raw: 20_000,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x0201 Start Speed / Turn Velocity (um/s)",
    },
    RuidaSettingSpec {
        address: MEMORY_HOME_SPEED,
        id: "0x000C",
        key: "home_speed_mm_s",
        group: RuidaSettingGroup::User,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1_000.0,
        unit: Some("mm/s"),
        raw_min: 1_000,
        raw_max: 500_000,
        default_raw: 20_000,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x000C Home Velocity (um/s)",
    },
    RuidaSettingSpec {
        address: MEMORY_SYSTEM_CONTROL_MODE,
        id: "0x0010",
        key: "return_position",
        group: RuidaSettingGroup::User,
        value_kind: RuidaSettingValueKind::ReturnPosition,
        scale: 1.0,
        unit: None,
        raw_min: 0,
        raw_max: 0xFFFF,
        default_raw: RETURN_POSITION_ORIGIN,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x0010 System Control Mode (return position bits 0xC000: 0x0000 Origin, 0x4000 No Return, 0x8000 Absolute Origin)",
    },
    // --- Vendor Settings ---
    RuidaSettingSpec {
        address: MEMORY_X_STEP_LENGTH,
        id: "0x0021",
        key: "x_step_length_um",
        group: RuidaSettingGroup::Vendor,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1_000.0,
        unit: Some("µm"),
        raw_min: 100,
        raw_max: 500_000,
        default_raw: 10_000,
        calibratable_axis: Some(RuidaCalibrationAxis::X),
        source: "EduTechWiki Ruida protocol table: 0x0021 Axis Precision 1 (X step length in 0.001 um/pulse)",
    },
    RuidaSettingSpec {
        address: MEMORY_Y_STEP_LENGTH,
        id: "0x0031",
        key: "y_step_length_um",
        group: RuidaSettingGroup::Vendor,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1_000.0,
        unit: Some("µm"),
        raw_min: 100,
        raw_max: 500_000,
        default_raw: 10_000,
        calibratable_axis: Some(RuidaCalibrationAxis::Y),
        source: "EduTechWiki Ruida protocol table: 0x0031 Axis Precision 2 (Y step length in 0.001 um/pulse)",
    },
    RuidaSettingSpec {
        address: MEMORY_X_MAX_TRAVEL,
        id: "0x0026",
        key: "x_max_travel_mm",
        group: RuidaSettingGroup::Vendor,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1_000.0,
        unit: Some("mm"),
        raw_min: 10_000,
        raw_max: 5_000_000,
        default_raw: 500_000,
        calibratable_axis: None,
        source: "Ruida bed travel (0x0026) + EduTechWiki Axis Range 1 (um)",
    },
    RuidaSettingSpec {
        address: MEMORY_Y_MAX_TRAVEL,
        id: "0x0036",
        key: "y_max_travel_mm",
        group: RuidaSettingGroup::Vendor,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1_000.0,
        unit: Some("mm"),
        raw_min: 10_000,
        raw_max: 5_000_000,
        default_raw: 300_000,
        calibratable_axis: None,
        source: "Ruida bed travel (0x0036) + EduTechWiki Axis Range 2 (um)",
    },
    RuidaSettingSpec {
        address: MEMORY_X_AXIS_CONTROL,
        id: "0x0020",
        key: "x_axis_control",
        group: RuidaSettingGroup::Vendor,
        value_kind: RuidaSettingValueKind::AxisControlBitmask,
        scale: 1.0,
        unit: None,
        raw_min: 0,
        raw_max: 0xFFFF,
        default_raw: AXIS_CONTROL_AUTO_HOME,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x0020 Axis Control Para 1 (X polarity/homing flags)",
    },
    RuidaSettingSpec {
        address: MEMORY_Y_AXIS_CONTROL,
        id: "0x0030",
        key: "y_axis_control",
        group: RuidaSettingGroup::Vendor,
        value_kind: RuidaSettingValueKind::AxisControlBitmask,
        scale: 1.0,
        unit: None,
        raw_min: 0,
        raw_max: 0xFFFF,
        default_raw: AXIS_CONTROL_AUTO_HOME,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x0030 Axis Control Para 2 (Y polarity/homing flags)",
    },
    RuidaSettingSpec {
        address: MEMORY_LASER1_MIN_POWER,
        id: "0x0012",
        key: "laser1_min_power_pct",
        group: RuidaSettingGroup::Vendor,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1.0,
        unit: Some("%"),
        raw_min: 0,
        raw_max: 100,
        default_raw: 10,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x0012 Laser Min Power 1 (%)",
    },
    RuidaSettingSpec {
        address: MEMORY_LASER1_MAX_POWER,
        id: "0x0013",
        key: "laser1_max_power_pct",
        group: RuidaSettingGroup::Vendor,
        value_kind: RuidaSettingValueKind::Number,
        scale: 1.0,
        unit: Some("%"),
        raw_min: 1,
        raw_max: 100,
        default_raw: 100,
        calibratable_axis: None,
        source: "EduTechWiki Ruida protocol table: 0x0013 Laser Max Power 1 (%)",
    },
];

pub fn find_ruida_setting(address: u16) -> Option<&'static RuidaSettingSpec> {
    RUIDA_SETTING_ALLOWLIST
        .iter()
        .find(|spec| spec.address == address)
}

/// Fail-closed validation for any Ruida EEPROM write request.
pub fn validate_ruida_setting_write(
    address: u16,
    raw: u64,
) -> Result<&'static RuidaSettingSpec, RuidaSettingsError> {
    let spec =
        find_ruida_setting(address).ok_or(RuidaSettingsError::AddressNotAllowlisted { address })?;
    if raw < spec.raw_min || raw > spec.raw_max {
        return Err(RuidaSettingsError::ValueOutOfBounds {
            id: spec.id,
            address,
            value: raw,
            min: spec.raw_min,
            max: spec.raw_max,
        });
    }
    if spec.value_kind == RuidaSettingValueKind::ReturnPosition {
        let bits = raw & RETURN_POSITION_MASK;
        if !matches!(
            bits,
            RETURN_POSITION_ORIGIN | RETURN_POSITION_NONE | RETURN_POSITION_ABSOLUTE_ORIGIN
        ) {
            return Err(RuidaSettingsError::InvalidReturnPosition {
                id: spec.id,
                address,
                bits,
            });
        }
    }
    Ok(spec)
}

pub fn default_virtual_settings() -> BTreeMap<u16, u64> {
    RUIDA_SETTING_ALLOWLIST
        .iter()
        .map(|spec| (spec.address, spec.default_raw))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn allowlist_has_unique_addresses_keys_and_valid_defaults() {
        let mut addresses = HashSet::new();
        let mut keys = HashSet::new();
        for spec in RUIDA_SETTING_ALLOWLIST {
            assert!(
                addresses.insert(spec.address),
                "duplicate address {:#06x}",
                spec.address
            );
            assert!(keys.insert(spec.key), "duplicate key {}", spec.key);
            // Wire address bytes must each be 7-bit clean (MSB clear).
            assert_eq!((spec.address >> 8) & 0x80, 0);
            assert_eq!(spec.address & 0x80, 0);
            validate_ruida_setting_write(spec.address, spec.default_raw)
                .expect("default value must satisfy allowlist validator");
        }
    }

    #[test]
    fn validator_rejects_unallowlisted_and_out_of_bounds_writes() {
        // Card ID and unknown addresses must never be writable.
        assert!(matches!(
            validate_ruida_setting_write(0x057E, 0x1234),
            Err(RuidaSettingsError::AddressNotAllowlisted { address: 0x057E })
        ));
        assert!(matches!(
            validate_ruida_setting_write(0x0199, 10),
            Err(RuidaSettingsError::AddressNotAllowlisted { address: 0x0199 })
        ));
        // Out-of-bounds step length or laser power.
        assert!(matches!(
            validate_ruida_setting_write(MEMORY_X_STEP_LENGTH, 10),
            Err(RuidaSettingsError::ValueOutOfBounds { .. })
        ));
        assert!(matches!(
            validate_ruida_setting_write(MEMORY_LASER1_MAX_POWER, 101),
            Err(RuidaSettingsError::ValueOutOfBounds { .. })
        ));
        // Reserved return-position combination (0xC000) is rejected.
        assert!(matches!(
            validate_ruida_setting_write(MEMORY_SYSTEM_CONTROL_MODE, 0xC000),
            Err(RuidaSettingsError::InvalidReturnPosition { bits: 0xC000, .. })
        ));
    }
}
