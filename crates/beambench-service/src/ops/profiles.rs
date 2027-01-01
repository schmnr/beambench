use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use beambench_common::laser_catalog::DeclarativeMachineProfile;
use beambench_common::{CameraAlignment, CameraCalibration};
use beambench_core::WorkspaceOrigin;
use beambench_core::import_lbdev::{
    DeviceFileImportReport, MAX_DEVICE_FILE_BYTES, MAX_DEVICES_PER_IMPORT, parse_device_file_bytes,
};
use beambench_core::{
    CustomGcodeDialect, GcodeLaserSource, GcodeSourceKind, GrblJogMode,
    MachineConnectionPreference, MachineProfile, MachineProfileId, MarlinLaserCommandMode,
    QualityTestSettings, RotaryAxis, RotaryType, RuidaRotaryAxis, RuidaTableAxis,
    SavedCameraConfig, ScanningOffsetEntry, SerialDtrMode, TransferMode, ZAxisMode,
    is_valid_ruida_magic_key,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::events;
use crate::persist::persist_settings_to_disk;

pub const MACHINE_PROFILE_FILE_EXTENSION: &str = "bbprofile";
pub const MACHINE_PROFILE_FILE_FORMAT: &str = "beam-bench.machine-profile";
pub const MACHINE_PROFILE_FILE_FORMAT_VERSION: &str = "1.0";
pub(crate) const FALCON2_PRO_40W_PRESET: &str = "creality_falcon2_pro_40w";

/// Portable, versioned wrapper for sharing one machine profile.
///
/// Connection and camera details are deliberately excluded from exported and
/// imported profiles because those values describe a specific host or local
/// network rather than portable machine capabilities.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MachineProfileFile {
    pub format: String,
    pub format_version: String,
    pub app_version: String,
    pub created_at: String,
    pub profile: MachineProfile,
}

#[derive(Debug, Clone)]
pub struct SaveProfileInput {
    pub profile_id: Option<MachineProfileId>,
    pub name: String,
    pub preset_id: Option<String>,
    pub preset_version: Option<u32>,
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    pub max_speed_mm_min: f64,
    pub acceleration_mm_s2: f64,
    pub grbl_use_controller_bed: bool,
    pub exhaust_direction: Option<beambench_core::machine_profile::ExhaustDirection>,
    pub junction_deviation_mm: Option<f64>,
    pub max_power_percent: f64,
    pub s_value_max: u32,
    pub homing_enabled: bool,
    pub home_on_connect: bool,
    pub default_baud_rate: u32,
    pub firmware_type: String,
    pub notes: String,
    pub connection_preference: Option<MachineConnectionPreference>,
    pub selected_camera_id: Option<String>,
    pub selected_camera_name: Option<String>,
    pub camera_calibration: Option<CameraCalibration>,
    pub camera_alignment: Option<CameraAlignment>,
    pub origin: WorkspaceOrigin,
    pub laser_offset_x: f64,
    pub laser_offset_y: f64,
    pub enable_laser_offset: bool,
    pub swap_xy: bool,
    pub job_checklist: bool,
    pub frame_continuously: bool,
    pub laser_on_when_framing: bool,
    pub tab_pulse_width_ms: f64,
    pub cnc_machine: bool,
    pub use_constant_power: bool,
    pub emit_s_every_g1: bool,
    pub grbl_raster_clustering: bool,
    pub use_g0_for_overscan: bool,
    pub air_assist_on_gcode: String,
    pub air_assist_off_gcode: String,
    pub air_assist_on_delay_ms: u32,
    pub job_header_gcode: String,
    pub job_footer_gcode: String,
    pub transfer_mode: TransferMode,
    pub serial_dtr_mode: SerialDtrMode,
    pub grbl_jog_mode: GrblJogMode,
    pub preferred_default_origin: Option<WorkspaceOrigin>,
    pub scanning_offsets: Vec<ScanningOffsetEntry>,
    pub enable_scanning_offset: bool,
    pub dot_width_mm: f64,
    pub enable_dot_width: bool,
    pub supports_z_moves: bool,
    pub z_move_feed_mm_min: f64,
    pub z_mode: ZAxisMode,
    pub z_reverse_direction: bool,
    pub optimize_z_moves: bool,
    pub ruida_table_axis: RuidaTableAxis,
    pub ruida_magic_key: Option<u8>,
    pub ruida_two_tubes: bool,
    pub ruida_head2_offset_x_mm: f64,
    pub ruida_head2_offset_y_mm: f64,
    pub ruida_rotary_axis: RuidaRotaryAxis,
    pub ruida_rotary_steps_per_rotation: u32,
    pub marlin_laser_command_mode: MarlinLaserCommandMode,
    pub enable_laser_fire_button: bool,
    pub default_fire_power_percent: f64,
    pub speed_time_unit: Option<beambench_core::SpeedTimeUnit>,
    pub quality_test_settings: QualityTestSettings,
    pub rotary_enabled: bool,
    pub rotary_type: RotaryType,
    pub rotary_axis: RotaryAxis,
    pub rotary_mm_per_rotation: f64,
    pub rotary_roller_diameter_mm: f64,
    pub rotary_object_diameter_mm: f64,
    pub rotary_reverse_direction: bool,
    pub galvo_rotary_steps_per_rotation: Option<f64>,
    pub galvo_rotary_strip_width_mm: Option<f64>,
    pub galvo_rotary_front_to_back: Option<bool>,
    pub galvo_rotary_overlap_mm: f64,
    pub galvo_rotary_run_whole_shapes: bool,
    pub galvo_rotary_max_shape_size_mm: f64,
    pub galvo_z_axis: Option<beambench_core::galvo::GalvoZAxisConfig>,
    pub mirror_distance_mm: Option<f64>,
    pub gcode_sources: Vec<GcodeLaserSource>,
    pub custom_gcode_dialect: Option<CustomGcodeDialect>,
}

#[derive(Debug, Clone)]
pub enum ProfileLookup {
    Id(MachineProfileId),
    Name(String),
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MachineProfilePreset {
    pub id: Cow<'static, str>,
    pub version: u32,
    pub name: Cow<'static, str>,
    pub description: Cow<'static, str>,
    /// Shared localized setup copy, parameterized by the preset's X/Y travel.
    /// Without a key the UI looks up the preset ID as usual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guidance_key: Option<Cow<'static, str>>,
    pub advisory_text: Option<Cow<'static, str>>,
    pub firmware_type: Cow<'static, str>,
    pub default_baud_rate: u32,
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    pub max_speed_mm_min: f64,
    pub max_power_percent: f64,
    pub s_value_max: u32,
    pub homing_enabled: bool,
    pub origin: WorkspaceOrigin,
    pub use_constant_power: bool,
    pub emit_s_every_g1: bool,
    pub use_g0_for_overscan: bool,
    pub air_assist_on_gcode: Cow<'static, str>,
    pub air_assist_off_gcode: Cow<'static, str>,
    pub air_assist_on_delay_ms: u32,
    pub job_header_gcode: Cow<'static, str>,
    pub job_footer_gcode: Cow<'static, str>,
    pub transfer_mode: TransferMode,
    pub preferred_default_origin: Option<WorkspaceOrigin>,
    /// Optional laser-source metadata carried through from declarative catalog profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_capabilities: Option<beambench_common::laser_catalog::DeclarativeSourceCapabilities>,
    /// Selectable laser sources for unified multi-source G-code presets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gcode_sources: Vec<GcodeLaserSource>,
}

/// Zero-copy static builder for built-in presets compiled into the binary.
struct StaticProfilePreset {
    id: &'static str,
    version: u32,
    name: &'static str,
    description: &'static str,
    guidance_key: Option<&'static str>,
    advisory_text: Option<&'static str>,
    firmware_type: &'static str,
    default_baud_rate: u32,
    bed_width_mm: f64,
    bed_height_mm: f64,
    max_speed_mm_min: f64,
    max_power_percent: f64,
    s_value_max: u32,
    homing_enabled: bool,
    origin: WorkspaceOrigin,
    use_constant_power: bool,
    emit_s_every_g1: bool,
    use_g0_for_overscan: bool,
    air_assist_on_gcode: &'static str,
    air_assist_off_gcode: &'static str,
    air_assist_on_delay_ms: u32,
    job_header_gcode: &'static str,
    job_footer_gcode: &'static str,
    transfer_mode: TransferMode,
    preferred_default_origin: Option<WorkspaceOrigin>,
}

impl From<StaticProfilePreset> for MachineProfilePreset {
    fn from(preset: StaticProfilePreset) -> Self {
        Self {
            id: Cow::Borrowed(preset.id),
            version: preset.version,
            name: Cow::Borrowed(preset.name),
            description: Cow::Borrowed(preset.description),
            guidance_key: preset.guidance_key.map(Cow::Borrowed),
            advisory_text: preset.advisory_text.map(Cow::Borrowed),
            firmware_type: Cow::Borrowed(preset.firmware_type),
            default_baud_rate: preset.default_baud_rate,
            bed_width_mm: preset.bed_width_mm,
            bed_height_mm: preset.bed_height_mm,
            max_speed_mm_min: preset.max_speed_mm_min,
            max_power_percent: preset.max_power_percent,
            s_value_max: preset.s_value_max,
            homing_enabled: preset.homing_enabled,
            origin: preset.origin,
            use_constant_power: preset.use_constant_power,
            emit_s_every_g1: preset.emit_s_every_g1,
            use_g0_for_overscan: preset.use_g0_for_overscan,
            air_assist_on_gcode: Cow::Borrowed(preset.air_assist_on_gcode),
            air_assist_off_gcode: Cow::Borrowed(preset.air_assist_off_gcode),
            air_assist_on_delay_ms: preset.air_assist_on_delay_ms,
            job_header_gcode: Cow::Borrowed(preset.job_header_gcode),
            job_footer_gcode: Cow::Borrowed(preset.job_footer_gcode),
            transfer_mode: preset.transfer_mode,
            preferred_default_origin: preset.preferred_default_origin,
            source_capabilities: None,
            gcode_sources: builtin_preset_gcode_sources(preset.id),
        }
    }
}

fn builtin_preset_gcode_sources(preset_id: &str) -> Vec<GcodeLaserSource> {
    match preset_id {
        "creality_falcon_t1c" => vec![
            GcodeLaserSource {
                id: "diode_450nm".to_string(),
                name: "450 nm Blue Diode".to_string(),
                wavelength_nm: 450,
                kind: GcodeSourceKind::Diode,
                select_gcode: FALCON_T1C_BLUE_HEADER.to_string(),
                visible_for_framing: true,
                power_scale_max: None,
            },
            GcodeLaserSource {
                id: "ir_1030nm".to_string(),
                name: "1030 nm Infrared".to_string(),
                wavelength_nm: 1030,
                kind: GcodeSourceKind::Infrared,
                select_gcode: FALCON_T1C_INFRARED_HEADER.to_string(),
                visible_for_framing: false,
                power_scale_max: None,
            },
        ],
        "laserpecker_lp4" | "laserpecker_lp5" => vec![
            GcodeLaserSource {
                id: "diode_450nm".to_string(),
                name: "450 nm Blue Diode".to_string(),
                wavelength_nm: 450,
                kind: GcodeSourceKind::Diode,
                select_gcode: "M3010".to_string(),
                visible_for_framing: true,
                power_scale_max: None,
            },
            GcodeLaserSource {
                id: "ir_1064nm".to_string(),
                name: "1064 nm Infrared".to_string(),
                wavelength_nm: 1064,
                kind: GcodeSourceKind::Infrared,
                select_gcode: "M3011".to_string(),
                visible_for_framing: false,
                power_scale_max: None,
            },
        ],
        "wecreat_lumos" | "wecreat_lumos_flex" => vec![
            GcodeLaserSource {
                id: "diode_455nm".to_string(),
                name: "455 nm Blue Diode".to_string(),
                wavelength_nm: 455,
                kind: GcodeSourceKind::Diode,
                select_gcode: "M18S1".to_string(),
                visible_for_framing: true,
                power_scale_max: None,
            },
            GcodeLaserSource {
                id: "ir_1064nm".to_string(),
                name: "1064 nm Infrared".to_string(),
                wavelength_nm: 1064,
                kind: GcodeSourceKind::Infrared,
                select_gcode: "M18S0".to_string(),
                visible_for_framing: false,
                power_scale_max: None,
            },
        ],
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProfileFieldDiff {
    pub field: &'static str,
    pub old: serde_json::Value,
    pub new: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PresetSuggestion {
    pub suggestion: Option<&'static str>,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ApplyPresetResult {
    pub applied: bool,
    pub profile: MachineProfile,
    pub diff: Vec<ProfileFieldDiff>,
}

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

fn portable_profile(mut profile: MachineProfile) -> MachineProfile {
    if let Some(dialect) = &mut profile.custom_gcode_dialect {
        dialect.allow_live_streaming = false;
    }
    profile.connection_preference = None;
    profile.home_on_connect = false;
    profile.selected_camera_id = None;
    profile.selected_camera_name = None;
    profile.network_camera_url = None;
    profile.camera_calibration = None;
    profile.camera_alignment = None;
    profile.camera_configs.clear();
    // Pairing tokens and machine-local focus references must never leave this host.
    profile.xtool_v2_credentials = None;
    profile.xtool_v2_focus_v_mm = None;
    // Paths on one computer mean nothing on another.
    if let Some(galvo) = profile.galvo.as_mut() {
        galvo.g3_area_profile = None;
        for slot in &mut galvo.lens_slots {
            slot.bsl_area_profile = None;
        }
    }
    profile
}

/// Settings backups are portable across machines. Reapply these exclusions
/// on import too, since the file may have been edited outside the app.
pub(super) fn backup_profile(profile: MachineProfile) -> MachineProfile {
    let mut profile = portable_profile(profile);
    profile.enable_laser_fire_button = false;
    profile.laser_on_when_framing = false;
    profile.frame_continuously = false;
    if let Some(galvo) = &mut profile.galvo {
        galvo.correction_file = None;
        galvo.cover_check_disabled = false;
        for slot in &mut galvo.lens_slots {
            slot.cor_file_path = None;
        }
    }
    profile
}

pub(super) fn append_backup_profiles(
    existing: &mut Vec<MachineProfile>,
    profiles: Vec<MachineProfile>,
) -> ServiceResult<()> {
    if profiles.is_empty() {
        return Err(ServiceError::invalid_input(
            "[preferences_no_profiles] This file contains no machine profiles.",
        ));
    }
    // A settings backup can contain several device imports. Index existing
    // names and IDs once so repeated names don't require rescanning the list.
    let mut ids: HashSet<_> = existing.iter().map(|p| p.id).collect();
    let mut names: HashSet<_> = existing.iter().map(|p| p.name.clone()).collect();
    let mut next_suffix = BTreeMap::new();
    let mut restored = Vec::with_capacity(profiles.len());
    for profile in profiles {
        let mut clean = backup_profile(profile);
        super::output::normalize_scanning_offsets(&mut clean.scanning_offsets);
        validate_profile(&clean)?;
        loop {
            clean.id = MachineProfileId::new();
            if ids.insert(clean.id) {
                break;
            }
        }
        let base = clean.name.trim();
        if names.insert(base.to_owned()) {
            clean.name = base.to_owned();
        } else {
            let suffix = next_suffix.entry(base.to_owned()).or_insert(1usize);
            clean.name = loop {
                let candidate = if *suffix == 1 {
                    format!("{base} (Imported)")
                } else {
                    format!("{base} (Imported {suffix})")
                };
                *suffix += 1;
                if names.insert(candidate.clone()) {
                    break candidate;
                }
            };
        }
        restored.push(clean);
    }
    existing.extend(restored);
    Ok(())
}

pub(super) fn validate_bsl_inputs(io: &beambench_core::galvo::GalvoIoConfig) -> ServiceResult<()> {
    if io.stop_input_bit.is_some() || io.door_input_bit.is_some() {
        return Err(ServiceError::invalid_input(
            "BSL cannot monitor generic stop or door inputs during marking. Clear these inputs in Galvo IO before running a job. The factory cover input is separate.",
        ));
    }
    Ok(())
}

fn validate_profile(profile: &MachineProfile) -> ServiceResult<()> {
    if profile.firmware_type.eq_ignore_ascii_case("bsl")
        && let Some(galvo) = &profile.galvo
    {
        validate_bsl_inputs(&galvo.io)?;
    }
    if profile.name.trim().is_empty() {
        return Err(ServiceError::invalid_input(
            "Machine profile name cannot be blank",
        ));
    }

    for (label, value) in [
        ("bed width", profile.bed_width_mm),
        ("bed height", profile.bed_height_mm),
        ("maximum speed", profile.max_speed_mm_min),
        ("Z move feed", profile.z_move_feed_mm_min),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile {label} must be a positive finite number"
            )));
        }
    }

    if profile
        .grbl_acceleration_xy
        .is_some_and(|axes| axes.iter().any(|a| !a.is_finite() || *a <= 0.))
    {
        return Err(ServiceError::invalid_input(
            "Both axis accelerations must be positive and finite.",
        ));
    }
    if profile
        .junction_deviation_mm
        .is_some_and(|d| !d.is_finite() || d < 0.)
    {
        return Err(ServiceError::invalid_input(
            "Junction deviation must be finite and nonnegative.",
        ));
    }
    if !profile.acceleration_mm_s2.is_finite() || profile.acceleration_mm_s2 < 0.0 {
        return Err(ServiceError::invalid_input(
            "Machine profile acceleration must be zero (unknown) or a positive finite number",
        ));
    }

    if let Some(connection) = &profile.connection_preference {
        match connection {
            MachineConnectionPreference::Serial {
                port_name,
                baud_rate,
                ..
            } => {
                if port_name.trim().is_empty() || *baud_rate == 0 {
                    return Err(ServiceError::invalid_input(
                        "Machine profile serial connection must have a port and baud rate",
                    ));
                }
            }
            MachineConnectionPreference::Network { host, port, .. } => {
                if host.trim().is_empty() || *port == 0 {
                    return Err(ServiceError::invalid_input(
                        "Machine profile network connection must have a host and port",
                    ));
                }
            }
        }
    }

    for (label, value) in [
        ("maximum power", profile.max_power_percent),
        ("default fire power", profile.default_fire_power_percent),
    ] {
        if !value.is_finite() || !(0.0..=100.0).contains(&value) {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile {label} must be between 0 and 100"
            )));
        }
    }

    if profile.s_value_max == 0 {
        return Err(ServiceError::invalid_input(
            "Machine profile S-value maximum must be greater than zero",
        ));
    }
    if profile.default_baud_rate == 0 {
        return Err(ServiceError::invalid_input(
            "Machine profile baud rate must be greater than zero",
        ));
    }

    for (label, value) in [
        ("laser X offset", profile.laser_offset_x),
        ("laser Y offset", profile.laser_offset_y),
    ] {
        if !value.is_finite() {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile {label} must be finite"
            )));
        }
    }

    if !profile.dot_width_mm.is_finite() || profile.dot_width_mm < 0.0 {
        return Err(ServiceError::invalid_input(
            "Machine profile dot width must be a non-negative finite number",
        ));
    }
    if !profile.tab_pulse_width_ms.is_finite() || profile.tab_pulse_width_ms < 0.0 {
        return Err(ServiceError::invalid_input(
            "Machine profile tab pulse width must be a non-negative finite number",
        ));
    }

    if !profile.galvo_rotary_overlap_mm.is_finite()
        || !(0.0..=2.0).contains(&profile.galvo_rotary_overlap_mm)
    {
        return Err(ServiceError::invalid_input(
            "Machine profile galvo rotary overlap must be between 0 and 2 mm",
        ));
    }
    if !profile.galvo_rotary_max_shape_size_mm.is_finite()
        || profile.galvo_rotary_max_shape_size_mm < 0.0
    {
        return Err(ServiceError::invalid_input(
            "Machine profile galvo rotary max shape size must be a non-negative finite number",
        ));
    }

    if !profile.ruida_head2_offset_x_mm.is_finite()
        || !profile.ruida_head2_offset_y_mm.is_finite()
        || (profile.ruida_two_tubes
            && (profile.ruida_head2_offset_x_mm.abs() >= profile.bed_width_mm
                || profile.ruida_head2_offset_y_mm.abs() >= profile.bed_height_mm))
    {
        return Err(ServiceError::invalid_input(
            "Ruida head separation must fit inside the work area.",
        ));
    }

    if let Some(magic) = profile.ruida_magic_key
        && !is_valid_ruida_magic_key(magic)
    {
        return Err(ServiceError::invalid_input(format!(
            "Machine profile Ruida protocol key 0x{magic:02X} is not in the documented Ruida key allowlist"
        )));
    }

    if profile.ruida_rotary_steps_per_rotation == 0
        || profile.ruida_rotary_steps_per_rotation > 1_000_000
    {
        return Err(ServiceError::invalid_input(
            "Machine profile Ruida rotary steps per rotation must be between 1 and 1,000,000",
        ));
    }

    if profile.rotary_enabled {
        for (label, value) in [
            ("rotary mm per rotation", profile.rotary_mm_per_rotation),
            ("rotary object diameter", profile.rotary_object_diameter_mm),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(ServiceError::invalid_input(format!(
                    "Machine profile {label} must be a positive finite number"
                )));
            }
        }
        if profile.rotary_type == RotaryType::Roller
            && (!profile.rotary_roller_diameter_mm.is_finite()
                || profile.rotary_roller_diameter_mm <= 0.0)
        {
            return Err(ServiceError::invalid_input(
                "Machine profile rotary roller diameter must be a positive finite number",
            ));
        }
    }

    for (index, entry) in profile.scanning_offsets.iter().enumerate() {
        if !entry.speed_mm_min.is_finite() || entry.speed_mm_min <= 0.0 {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile scanning offset {} has an invalid speed",
                index + 1
            )));
        }
        if !entry.offset_mm.is_finite() {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile scanning offset {} has an invalid offset",
                index + 1
            )));
        }
    }

    let mut seen_source_ids = HashSet::with_capacity(profile.gcode_sources.len());
    for (index, source) in profile.gcode_sources.iter().enumerate() {
        let id = source.id.trim();
        if id.is_empty() {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile G-code laser source {} must have a non-empty ID",
                index + 1
            )));
        }
        if !seen_source_ids.insert(id.to_string()) {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile has duplicate G-code laser source ID '{id}'"
            )));
        }
        if source.name.trim().is_empty() {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile G-code laser source '{id}' must have a non-empty name"
            )));
        }
        if source.wavelength_nm == 0 {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile G-code laser source '{id}' must have a positive wavelength"
            )));
        }
        if source.select_gcode.trim().is_empty() {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile G-code laser source '{id}' must define a select_gcode command"
            )));
        }
        if source.power_scale_max == Some(0) {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile G-code laser source '{id}' power_scale_max must be greater than zero"
            )));
        }
    }

    if let Some(dialect) = &profile.custom_gcode_dialect {
        let validation = if dialect.enabled {
            dialect.validate()
        } else {
            dialect.validate_structural_safety()
        };
        if let Err(errors) = validation {
            return Err(ServiceError::invalid_input(format!(
                "Machine profile Custom G-Code Dialect is invalid: {}",
                errors.join("; ")
            )));
        }
    }

    Ok(())
}

fn machine_profile_payload(profile: MachineProfile) -> MachineProfileFile {
    MachineProfileFile {
        format: MACHINE_PROFILE_FILE_FORMAT.to_string(),
        format_version: MACHINE_PROFILE_FILE_FORMAT_VERSION.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        created_at: Utc::now().to_rfc3339(),
        profile: portable_profile(profile),
    }
}

/// Read and validate an exported profile without installing it in app settings.
pub fn read_portable_machine_profile(path: &Path) -> ServiceResult<MachineProfileFile> {
    let data = fs::read_to_string(path).map_err(|e| {
        ServiceError::persistence(format!("Failed to read machine profile file: {e}"))
    })?;
    let mut payload: MachineProfileFile = serde_json::from_str(&data).map_err(|e| {
        ServiceError::invalid_input(format!("Failed to parse machine profile file: {e}"))
    })?;
    if payload.format != MACHINE_PROFILE_FILE_FORMAT {
        return Err(ServiceError::invalid_input(format!(
            "Unsupported machine profile format '{}'",
            payload.format
        )));
    }
    if payload.format_version != MACHINE_PROFILE_FILE_FORMAT_VERSION {
        return Err(ServiceError::invalid_input(format!(
            "Unsupported machine profile version '{}'",
            payload.format_version
        )));
    }
    payload.profile = portable_profile(payload.profile);
    payload.profile.upgrade_nano_duo_header();
    validate_profile(&payload.profile)?;
    Ok(payload)
}

fn write_machine_profile_payload(path: &Path, payload: &MachineProfileFile) -> ServiceResult<()> {
    let json = serde_json::to_string_pretty(payload)
        .map_err(|e| ServiceError::internal(format!("Failed to serialize machine profile: {e}")))?;
    crate::persist::write_json_atomic(path, &json).map_err(|e| {
        ServiceError::persistence(format!("Failed to write machine profile file: {e}"))
    })
}

fn unique_imported_profile_name(name: &str, existing: &[MachineProfile]) -> String {
    let base = name.trim();
    if !existing.iter().any(|profile| profile.name == base) {
        return base.to_string();
    }
    unique_labeled_name(base, "Imported", existing)
}

fn unique_labeled_name(base: &str, label: &str, existing: &[MachineProfile]) -> String {
    let labeled = format!("{base} ({label})");
    if !existing.iter().any(|profile| profile.name == labeled) {
        return labeled;
    }

    let mut suffix = 2;
    loop {
        let candidate = format!("{base} ({label} {suffix})");
        if !existing.iter().any(|profile| profile.name == candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

pub(crate) fn fresh_profile_id(existing: &[MachineProfile]) -> MachineProfileId {
    loop {
        let id = MachineProfileId::new();
        if !existing.iter().any(|profile| profile.id == id) {
            return id;
        }
    }
}

// Common starting defaults only. Model scope and sources:
// docs/machines/common-grbl-usb-presets.md.
pub(crate) fn flux_bridge(id: &str) -> bool {
    matches!(
        id,
        "flux_beambox" | "flux_beambox_pro" | "flux_beamo" | "flux_hexa"
    )
}

fn flux_usb(id: &'static str, name: &'static str, width: f64, height: f64) -> StaticProfilePreset {
    let second = id == "flux_beambox_ii";
    StaticProfilePreset {
        default_baud_rate: 230_400,
        max_speed_mm_min: 18_000.,
        origin: WorkspaceOrigin::TopLeft,
        preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        version: if id == "flux_beambox" { 2 } else { 1 },
        homing_enabled: true,
        description: "Experimental FLUX USB. Verify travel, position reporting and framing.",
        job_header_gcode: if second {
            "M136P173\nM136P5Q1000\nM136P1\nM136P3\nM171"
        } else {
            "M171\nB1\nB5"
        },
        job_footer_gcode: if second {
            "M172\nM137P34\nM136P6\nM136P2\nM136P4"
        } else {
            "M172\nB34\nB2\nB6"
        },
        transfer_mode: TransferMode::Synchronous,
        ..documented_grbl_usb_preset(
            id,
            name,
            width,
            height,
            if second {
                "Beambox II only. Use the USB-B port with current firmware. Verify rear-left zero, Z clearance and Absolute Coordinates. No automatic homing."
            } else {
                "Use the FLUX bridge cable and firmware 4.2.1 or later. Verify the USB icon on the panel. Home the machine, check rear-left work zero and use Absolute Coordinates. No automatic homing."
            },
        )
    }
}

fn cr_falcon(id: &'static str, name: &'static str) -> StaticProfilePreset {
    StaticProfilePreset {
        version: 2,
        description: "Beta. Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
        ..documented_grbl_usb_preset(
            id,
            name,
            400.,
            415.,
            "400 x 415 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        )
    }
}

fn documented_grbl_usb_preset(
    id: &'static str,
    name: &'static str,
    bed_width_mm: f64,
    bed_height_mm: f64,
    advisory: &'static str,
) -> StaticProfilePreset {
    StaticProfilePreset {
        id,
        version: 1,
        name,
        description: "Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
        guidance_key: None,
        advisory_text: Some(advisory),
        firmware_type: "grbl",
        default_baud_rate: 115_200,
        bed_width_mm,
        bed_height_mm,
        max_speed_mm_min: 6000.0,
        max_power_percent: 100.0,
        s_value_max: 1000,
        homing_enabled: false,
        origin: WorkspaceOrigin::BottomLeft,
        use_constant_power: false,
        emit_s_every_g1: false,
        use_g0_for_overscan: false,
        air_assist_on_gcode: "",
        air_assist_off_gcode: "",
        air_assist_on_delay_ms: 0,
        job_header_gcode: "",
        job_footer_gcode: "",
        transfer_mode: TransferMode::Buffered,
        preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
    }
}

/// Vendor setting that puts a Longer Nano head into engraving mode. The
/// manufacturer's own device settings send it before every engraving session.
const LONGER_NANO_ENGRAVING_MODE_GCODE: &str = "$nano/work/mode=1";

// The Nano 6W and Nano Pro 12W share one manufacturer device configuration.
// Scope and sources: docs/machines/longer-nano.md.
fn longer_nano_preset(id: &'static str, name: &'static str) -> StaticProfilePreset {
    StaticProfilePreset {
        id,
        version: 1,
        name,
        description: "USB preset based on the manufacturer's published settings. Physical testing pending.",
        guidance_key: None,
        advisory_text: Some(
            "100 x 100 mm, front-left origin, S1000, 921600 baud, Constant Power (M3). Every job first sends $nano/work/mode=1 to select engraving mode. Use a line interval of 0.06 or 0.09 mm and keep overscan inside the work area. Homing and automatic air assist are off. Slide and rotary accessories need separate setup.",
        ),
        firmware_type: "grbl",
        default_baud_rate: 921_600,
        bed_width_mm: 100.0,
        bed_height_mm: 100.0,
        max_speed_mm_min: 300_000.0,
        max_power_percent: 100.0,
        s_value_max: 1000,
        homing_enabled: false,
        origin: WorkspaceOrigin::BottomLeft,
        use_constant_power: true,
        emit_s_every_g1: false,
        use_g0_for_overscan: false,
        air_assist_on_gcode: "",
        air_assist_off_gcode: "",
        air_assist_on_delay_ms: 0,
        job_header_gcode: LONGER_NANO_ENGRAVING_MODE_GCODE,
        job_footer_gcode: "",
        transfer_mode: TransferMode::Buffered,
        preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
    }
}

// One preset per laser source. Scope and sources: docs/machines/longer-nano.md.
fn longer_nano_duo_preset(
    id: &'static str,
    name: &'static str,
    advisory_text: &'static str,
    job_header_gcode: &'static str,
) -> StaticProfilePreset {
    StaticProfilePreset {
        id,
        name,
        description: "Experimental. USB preset based on the manufacturer's published settings. Physical testing pending.",
        guidance_key: None,
        advisory_text: Some(advisory_text),
        bed_width_mm: 160.0,
        bed_height_mm: 140.0,
        max_speed_mm_min: 600_000.0,
        job_header_gcode,
        version: 2,
        ..longer_nano_preset(id, name)
    }
}

/// A machine with two laser sources that takes a command to choose between
/// them. There is one preset per source, and each sends its own selection at
/// the start of every job, so a job never relies on what was selected before.
struct SelectableSource {
    id: &'static str,
    name: &'static str,
    advisory: &'static str,
    /// Sent after the standard preamble and before any laser output.
    job_header_gcode: &'static str,
}

/// Scope and sources: docs/machines/creality-falcon-t1c.md. The manufacturer
/// labels the infrared source "RED".
const FALCON_T1C_BLUE_HEADER: &str = "M500 D12";
const FALCON_T1C_INFRARED_HEADER: &str = "M500 D11";

fn creality_falcon_t1c_preset(source: SelectableSource) -> StaticProfilePreset {
    StaticProfilePreset {
        id: source.id,
        version: 1,
        name: source.name,
        description: "USB preset based on the manufacturer's published settings. Physical testing pending.",
        guidance_key: None,
        advisory_text: Some(source.advisory),
        firmware_type: "grbl",
        default_baud_rate: 115_200,
        bed_width_mm: 120.0,
        bed_height_mm: 120.0,
        // The manufacturer's rated maximum, 6500 mm/s. An upper limit only.
        max_speed_mm_min: 390_000.0,
        max_power_percent: 100.0,
        s_value_max: 1000,
        homing_enabled: false,
        origin: WorkspaceOrigin::BottomLeft,
        use_constant_power: false,
        emit_s_every_g1: false,
        use_g0_for_overscan: false,
        air_assist_on_gcode: "",
        air_assist_off_gcode: "",
        air_assist_on_delay_ms: 0,
        job_header_gcode: source.job_header_gcode,
        job_footer_gcode: "",
        transfer_mode: TransferMode::Buffered,
        preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
    }
}

/// Scope and sources: docs/machines/wecreat-lumos.md. The manufacturer's own
/// start commands come first, then the laser selection.
const WECREAT_LUMOS_COMMON_HEADER: &str = "M15S1\nM16\nM57A130B120\nM107X-60Y-60\nM19S0";
const WECREAT_LUMOS_BLUE_HEADER: &str = "M15S1\nM16\nM57A130B120\nM107X-60Y-60\nM19S0\nM18S1";
const WECREAT_LUMOS_INFRARED_HEADER: &str = "M15S1\nM16\nM57A130B120\nM107X-60Y-60\nM19S0\nM18S0";

/// The Lumos Flex and the Lumos Fiber 50W have start commands of their own.
/// The fiber's also selects the laser and its only published frequency. The
/// manufacturer's full-power `M3S1000` is left out: every job sets its own power.
const WECREAT_LUMOS_FLEX_HEADER: &str = "M15S1\nM57A130B120\nM107X-58Y-58\nM57A450B30\nM19S0\nM11S0.025\nG4P1\nM46A1B0\nG0X58Y58\nM59A300B150C230\nM25S1\nM26S1\nM24S15";
pub(super) const WECREAT_LUMOS_DIODE_HEADER: &str = "M15S1\nM107X-58Y-58\nM57A450B30\nM19S0\nM18S1\nG90\nM11S0.025\nG4P1\nM46A1B0\nG0X58Y58\nM59A0B0C230\nM25S1\nM26S1\nM24S15\nM1S1";
pub(super) const WECREAT_LUMOS_FIBER_HEADER: &str = "M15S1\nM107X-58Y-58\nM57A450B30\nM19S0\nM18S0\nG90\nM11S0.025\nG4P1\nM46A1B0\nG0X58Y58\nM59A180B56C230\nM25S1\nM26S1\nM24S15\nM1S1\nM38F48";

/// Scope and sources: docs/machines/wecreat-vision-vista.md. Head and exhaust
/// fans on before the job, off after it, as the manufacturer's profile does.
const WECREAT_VISION_HEADER: &str = "M14S1\nM15S1\nM16";
const WECREAT_VISION_FOOTER: &str = "M6";

fn wecreat_lumos_preset(source: SelectableSource) -> StaticProfilePreset {
    StaticProfilePreset {
        description: "Experimental. USB preset based on the manufacturer's published settings. Physical testing pending.",
        default_baud_rate: 1_000_000,
        bed_width_mm: 116.0,
        bed_height_mm: 116.0,
        max_speed_mm_min: 240_000.0,
        origin: WorkspaceOrigin::TopLeft,
        preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        // This controller does not keep to the usual receive window, so each
        // line waits for its acknowledgement.
        transfer_mode: TransferMode::Synchronous,
        ..creality_falcon_t1c_preset(source)
    }
}

fn wecreat_vision_preset(preset: StaticProfilePreset) -> StaticProfilePreset {
    StaticProfilePreset {
        default_baud_rate: 500_000,
        job_header_gcode: WECREAT_VISION_HEADER,
        job_footer_gcode: WECREAT_VISION_FOOTER,
        transfer_mode: TransferMode::Synchronous,
        ..preset
    }
}

/// Scope and sources: docs/machines/xtool-f1.md. These machines take G-code
/// over the network link their USB cable provides, on older firmware only.
/// The manufacturer's start and end commands are sent as published. Speeds
/// are the rated maximums, 4000 mm/s and 10000 mm/s: upper limits only.
const XTOOL_F1_BLUE_HEADER: &str = "M114S1\n$L\nG90\nG0 F240000";
const XTOOL_F1_INFRARED_HEADER: &str = "M114S2\n$L\nG90\nG0 F240000";
const XTOOL_F1_ULTRA_BLUE_HEADER: &str = "$L\nG90\nG0 F180000\nG21";
const XTOOL_F1_ULTRA_INFRARED_HEADER: &str = "$L\nG90\nG0 F180000\nG4M1000\nG22";
const XTOOL_F1_FOOTER: &str = "M116A127B127\nG90\nM6\n$P";

fn xtool_f1_preset(
    source: SelectableSource,
    field_mm: f64,
    max_speed_mm_min: f64,
) -> StaticProfilePreset {
    StaticProfilePreset {
        description: "Experimental. USB preset based on the manufacturer's published settings. Physical testing pending.",
        bed_width_mm: field_mm,
        bed_height_mm: field_mm,
        max_speed_mm_min,
        origin: WorkspaceOrigin::TopLeft,
        preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        job_footer_gcode: XTOOL_F1_FOOTER,
        ..creality_falcon_t1c_preset(source)
    }
}

// Keep the static advisory in sync with the actual workspace. Only models
// with an explicit pump command in their setup guide use the M7 variant.
macro_rules! usb_flatbed {
    ($id:literal, $name:literal, $x:literal, $y:literal, $speed:literal) => {
        usb_flatbed!($id, $name, $x, $y, $speed, baud = 115200, scale = 1000)
    };
    ($id:literal, $name:literal, $x:literal, $y:literal, $speed:literal, baud = $baud:literal, scale = $scale:literal) => {
        StaticProfilePreset {
            guidance_key: Some("usb_flatbed"),
            default_baud_rate: $baud,
            s_value_max: $scale,
            max_speed_mm_min: $speed as f64,
            ..documented_grbl_usb_preset(
                $id, $name, $x as f64, $y as f64,
                concat!($x, " x ", $y, " mm, front-left origin, S", $scale, ". USB ", $baud, " baud. Verify $30 and laser mode $32=1. Homing and automatic air assist are off."),
            )
        }
    };
    ($id:literal, $name:literal, neje_master_2, baud = $baud:literal) => {
        StaticProfilePreset {
            guidance_key: Some("neje_master_2_usb"),
            advisory_text: Some(concat!("170 x 170 mm, front-left origin, S1000. USB ", $baud, " baud. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. The acceleration sensor is inactive in GRBL mode.")),
            ..usb_flatbed!($id, $name, 170, 170, 6000, baud = $baud, scale = 1000)
        }
    };
    ($id:literal, $name:literal, $x:literal, $y:literal, $speed:literal, synchronous) => {
        StaticProfilePreset {
            transfer_mode: TransferMode::Synchronous,
            ..usb_flatbed!($id, $name, $x, $y, $speed)
        }
    };
    ($id:literal, $name:literal, $x:literal, $y:literal, $speed:literal, rear_left) => {
        StaticProfilePreset {
            origin: WorkspaceOrigin::TopLeft,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
            guidance_key: Some("usb_flatbed_rear"),
            advisory_text: Some(concat!($x, " x ", $y, " mm, rear-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off.")),
            ..usb_flatbed!($id, $name, $x, $y, $speed)
        }
    };
    // Owners report that opening the lid does not stop a job sent this way.
    ($id:literal, $name:literal, $x:literal, $y:literal, $speed:literal, rear_left_lid) => {
        StaticProfilePreset {
            guidance_key: Some("usb_flatbed_rear_lid"),
            advisory_text: Some(concat!("Opening the lid may not stop the laser. Keep it closed and stay with the machine. Use USB at 500000 baud. If the position is missing, check the connection before framing. ", $x, " x ", $y, " mm, rear-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off.")),
            ..usb_flatbed!($id, $name, $x, $y, $speed, rear_left)
        }
    };
    ($id:literal, $name:literal, $x:literal, $y:literal, $speed:literal, M7) => {
        StaticProfilePreset {
            air_assist_on_gcode: "M7",
            air_assist_off_gcode: "M9",
            guidance_key: Some("usb_flatbed_m7"),
            advisory_text: Some(concat!($x, " x ", $y, " mm, front-left origin, S1000, M7/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.")),
            ..usb_flatbed!($id, $name, $x, $y, $speed)
        }
    };
}

// The Nano uses EGV packets and panel power. The required serial and
// G-code defaults are inactive for this driver.
fn k40_nano_preset(id: &'static str, name: &'static str) -> StaticProfilePreset {
    StaticProfilePreset {
        id,
        version: 1,
        name,
        description: "Lihuiyu Direct USB preset. Physical testing pending.",
        guidance_key: Some("k40_nano"),
        advisory_text: Some(
            "300 x 200 mm, rear-left origin. Set power on the machine panel. Beam Bench sends on/off only. Check cooling and frame with the laser off.",
        ),
        firmware_type: "lihuiyu",
        default_baud_rate: 115_200,
        bed_width_mm: 300.0,
        bed_height_mm: 200.0,
        max_speed_mm_min: 6000.0,
        max_power_percent: 100.0,
        s_value_max: 1000,
        homing_enabled: false,
        origin: WorkspaceOrigin::TopLeft,
        use_constant_power: false,
        emit_s_every_g1: false,
        use_g0_for_overscan: false,
        air_assist_on_gcode: "",
        air_assist_off_gcode: "",
        air_assist_on_delay_ms: 0,
        job_header_gcode: "",
        job_footer_gcode: "",
        transfer_mode: TransferMode::Buffered,
        preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
    }
}

// Smoothieware reads its actual laser scale from the connected board. The
// nominal profile scale is also used for offline previews.
fn k40_smoothie_preset(
    id: &'static str,
    name: &'static str,
    origin: WorkspaceOrigin,
) -> StaticProfilePreset {
    let rear = origin == WorkspaceOrigin::TopLeft;
    StaticProfilePreset {
        id,
        version: 1,
        name,
        description: "Smoothieware USB preset. Physical testing pending.",
        guidance_key: Some(if rear {
            "k40_smoothie_rear"
        } else {
            "k40_smoothie_front"
        }),
        advisory_text: Some(if rear {
            "300 x 200 mm, rear-left origin. Verify Smoothieware, cooling and work zero. Frame with the laser off."
        } else {
            "300 x 200 mm, front-left origin. Verify Smoothieware, cooling and work zero. Frame with the laser off."
        }),
        firmware_type: "smoothieware",
        default_baud_rate: 115_200,
        bed_width_mm: 300.0,
        bed_height_mm: 200.0,
        max_speed_mm_min: 6000.0,
        max_power_percent: 100.0,
        s_value_max: 1000,
        homing_enabled: false,
        origin,
        use_constant_power: false,
        emit_s_every_g1: true,
        use_g0_for_overscan: false,
        air_assist_on_gcode: "",
        air_assist_off_gcode: "",
        air_assist_on_delay_ms: 0,
        job_header_gcode: "",
        job_footer_gcode: "",
        transfer_mode: TransferMode::Buffered,
        preferred_default_origin: Some(origin),
    }
}

// Mode selection must precede the source command. The regular presets
// explicitly select M3030 when the slide is removed.
fn laserpecker_slide_preset(
    id: &'static str,
    name: &'static str,
    header: &'static str,
) -> StaticProfilePreset {
    StaticProfilePreset {
        id,
        version: 1,
        name,
        description: "LaserPecker Slide Extension preset. Physical testing pending.",
        guidance_key: Some("laserpecker_slide"),
        advisory_text: Some(
            "160 x 300 mm. Attach the slide and verify the laser source. USB 460800 baud, S255. Each job selects slide mode (M3031).",
        ),
        firmware_type: "laser_pecker",
        default_baud_rate: 460_800,
        bed_width_mm: 160.0,
        bed_height_mm: 300.0,
        max_speed_mm_min: 4200.0,
        max_power_percent: 100.0,
        s_value_max: 255,
        homing_enabled: false,
        origin: WorkspaceOrigin::TopLeft,
        use_constant_power: false,
        emit_s_every_g1: false,
        use_g0_for_overscan: false,
        air_assist_on_gcode: "",
        air_assist_off_gcode: "",
        air_assist_on_delay_ms: 0,
        job_header_gcode: header,
        job_footer_gcode: "",
        transfer_mode: TransferMode::Buffered,
        preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
    }
}

// Stock laser modules and serial settings are documented in docs/machines/snapmaker-2.md.
fn snapmaker_2_preset(
    id: &'static str,
    name: &'static str,
    width: f64,
    height: f64,
) -> StaticProfilePreset {
    StaticProfilePreset {
        id,
        name,
        version: 1,
        description: "Snapmaker 2.0 USB serial preset. Physical testing pending.",
        guidance_key: Some("snapmaker_2_usb"),
        advisory_text: Some(
            "Requires Snapmaker 2.0 firmware. Use the laser spot to set work zero at the front left. Crosshair offsets are not applied. Set focus and air on the machine. Check the frame with the laser off. Cancel requires reconnecting.",
        ),
        firmware_type: "snapmaker",
        default_baud_rate: 115_200,
        bed_width_mm: width,
        bed_height_mm: height,
        max_speed_mm_min: 6000.,
        max_power_percent: 100.,
        s_value_max: 255,
        homing_enabled: false,
        origin: WorkspaceOrigin::BottomLeft,
        use_constant_power: false,
        emit_s_every_g1: true,
        use_g0_for_overscan: false,
        air_assist_on_gcode: "",
        air_assist_off_gcode: "",
        air_assist_on_delay_ms: 0,
        job_header_gcode: "",
        job_footer_gcode: "",
        transfer_mode: TransferMode::Synchronous,
        preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
    }
}

fn mega_preset(id: &'static str, name: &'static str) -> StaticProfilePreset {
    StaticProfilePreset {
        default_baud_rate: 230_400,
        max_speed_mm_min: 30_000.,
        origin: WorkspaceOrigin::TopLeft,
        preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        version: 2,
        description: "Beta. Monport GRBL USB with manual focus. Physical testing pending.",
        transfer_mode: TransferMode::Synchronous,
        ..documented_grbl_usb_preset(
            id,
            name,
            690.,
            350.,
            "Verify the 690 × 350 mm usable field and rear-left work zero. Set focus at the machine before each job and after changing material thickness. No automatic Z movement or thickness measurement.",
        )
    }
}

fn reno_pro(id: &'static str, name: &'static str, width: f64, height: f64) -> StaticProfilePreset {
    StaticProfilePreset {
        firmware_type: "topwisdom",
        max_speed_mm_min: 36_000.,
        origin: WorkspaceOrigin::TopRight,
        preferred_default_origin: Some(WorkspaceOrigin::TopRight),
        description: "Beta. TopWisdom USB file transfer with panel start and .out export. Physical testing pending.",
        ..documented_grbl_usb_preset(
            id,
            name,
            width,
            height,
            "Pro and Pro Vision with TopWisdom only. Verify rear-right zero. USB uses absolute placement. A saved .out job uses the panel origin. Check the file and start at the panel.",
        )
    }
}

fn aliencell_wifi(
    id: &'static str,
    name: &'static str,
    width: f64,
    height: f64,
    description: &'static str,
) -> StaticProfilePreset {
    StaticProfilePreset {
        version: 2,
        firmware_type: "aliencell_wifi",
        description,
        ..aliencell_defaults(
            id,
            name,
            width,
            height,
            "Verify the module and platform before framing. Jobs use X1-format files and wait for the physical button. Software Stop, Pause, and Jog are NOT supported over Wi-Fi. Use the controls on the machine.",
        )
    }
}

fn aliencell_defaults(
    id: &'static str,
    name: &'static str,
    width: f64,
    height: f64,
    advisory: &'static str,
) -> StaticProfilePreset {
    StaticProfilePreset {
        max_speed_mm_min: 24000.,
        origin: WorkspaceOrigin::TopLeft,
        preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        use_g0_for_overscan: true,
        ..documented_grbl_usb_preset(id, name, width, height, advisory)
    }
}

fn aliencell_legacy(
    id: &'static str,
    name: &'static str,
    width: f64,
    height: f64,
) -> StaticProfilePreset {
    StaticProfilePreset {
        version: 2,
        description: "X1 USB before firmware 1.0.74. Physical testing pending.",
        job_footer_gcode: "G90\nG28 Z0\nG0 Z1\nG28\nM84",
        ..aliencell_defaults(
            id,
            name,
            width,
            height,
            "Legacy firmware only. Check rear-left zero and travel with the platform installed. The job ends with Z motion, homing and motors off. For 1.0.74 or later choose the newer USB preset.",
        )
    }
}

fn aliencell_usb(
    id: &'static str,
    name: &'static str,
    width: f64,
    height: f64,
    lite: bool,
) -> StaticProfilePreset {
    StaticProfilePreset {
        version: 2,
        description: if lite {
            "Experimental. X1 Lite USB firmware requirements are unconfirmed. Check the commands against the factory profile for your head."
        } else {
            "Beta. X1 USB, firmware 1.0.74 or later. Physical testing pending."
        },
        use_g0_for_overscan: false,
        job_header_gcode: "JOB_START\nSET_PIN PIN=cross_laser VALUE=0",
        job_footer_gcode: if lite {
            "M5\nM400\nM9\nM107T30\nM109T30\nSET_PIN PIN=cross_laser VALUE=1\nG90"
        } else {
            "M5\nM400\nM9\nM107T30\nM109T30\nSET_PIN PIN=cross_laser VALUE=1\nG90\nG0Z0F1800"
        },
        ..aliencell_defaults(
            id,
            name,
            width,
            height,
            if lite {
                "Based on the X1 job commands with manual focus and no automatic Z return. Verify the module, base plate dimensions and rear-left origin. Home and focus at the machine. Check the job origin before repeating a frame or job."
            } else {
                "Uses the factory base plate dimensions and rear-left origin. Home and focus at the machine before starting. Jobs return Z to zero. Check clearance first."
            },
        )
    }
}

fn builtin_profile_presets() -> Vec<StaticProfilePreset> {
    vec![
        mega_preset("monport_mega_s", "Monport Mega S"),
        mega_preset("monport_mega", "Monport Mega"),
        mega_preset("monport_mega_lite", "Monport Mega Lite"),
        reno_pro(
            "monport_reno45_pro",
            "Monport Reno45 Pro / Pro Vision",
            400.,
            300.,
        ),
        reno_pro(
            "monport_reno65_pro",
            "Monport Reno65 Pro / Pro Vision",
            600.,
            400.,
        ),
        StaticProfilePreset {
            description: "Experimental custom GRBL template. Replace example travel before use.",
            ..documented_grbl_usb_preset(
                "mks_ls_esp32_pro_v22",
                "Makerbase MKS LS ESP32 PRO V2.2 (custom GRBL)",
                395.,
                440.,
                "For GRBL firmware only. Replace the example travel with your measured limits. Confirm origin, axis directions, baud, $30, $32, $130 and $131 before motion. Automatic homing is off.",
            )
        },
        flux_usb("flux_beambox", "FLUX Beambox (40W)", 400., 375.),
        flux_usb("flux_beambox_pro", "FLUX Beambox Pro", 600., 375.),
        flux_usb("flux_beamo", "FLUX beamo", 300., 210.),
        flux_usb("flux_hexa", "FLUX HEXA", 730., 410.),
        flux_usb("flux_beambox_ii", "FLUX Beambox II (USB-B)", 600., 375.),
        StaticProfilePreset {
            version: 2,
            description: "Experimental USB and Wi-Fi job transfer. Verify the fitted 10 W diode. Physical testing pending.",
            ..wecreat_lumos_preset(SelectableSource {
                id: "wecreat_lumos_diode_10w",
                name: "WeCreat Lumos 10W diode head",
                advisory: "Only for the 10W blue head fitted instead of the fiber module. Verify the installed source. No accessories or automatic homing.",
                job_header_gcode: WECREAT_LUMOS_DIODE_HEADER,
            })
        },
        snapmaker_2_preset(
            "snapmaker_2_a250_20w",
            "Snapmaker 2.0 A250 / A250T / F250 (20W)",
            230.,
            250.,
        ),
        snapmaker_2_preset(
            "snapmaker_2_a250_40w",
            "Snapmaker 2.0 A250 / A250T / F250 (40W)",
            230.,
            250.,
        ),
        snapmaker_2_preset(
            "snapmaker_2_a350_20w",
            "Snapmaker 2.0 A350 / A350T / F350 (20W)",
            320.,
            350.,
        ),
        snapmaker_2_preset(
            "snapmaker_2_a350_40w",
            "Snapmaker 2.0 A350 / A350T / F350 (40W)",
            320.,
            350.,
        ),
        // Stock USB frames and limits are documented in docs/machines/laser-tree-k1.md.
        usb_flatbed!(
            "lasertree_k1_mini_10w",
            "Laser Tree K1 Mini 10W",
            300,
            300,
            6000
        ),
        usb_flatbed!(
            "lasertree_k1_mini_plus_20w",
            "Laser Tree K1 Mini Plus 20W",
            400,
            800,
            6000
        ),
        usb_flatbed!(
            "lasertree_k1_pro_30w",
            "Laser Tree K1 Pro 30W",
            400,
            400,
            6000
        ),
        usb_flatbed!(
            "lasertree_k1_pro_40w",
            "Laser Tree K1 Pro 40W",
            400,
            400,
            6000
        ),
        // Exact models and control sources: docs/machines/acmer-usb-presets.md.
        documented_grbl_usb_preset(
            "acmer_p1_s_pro_6w",
            "ACMER P1 S Pro 6W",
            380.0,
            370.0,
            "380 x 370 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "acmer_p1_s_pro_10w",
            "ACMER P1 S Pro 10W",
            380.0,
            370.0,
            "380 x 370 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "acmer_p2_10w",
            "ACMER P2 10W",
            420.0,
            400.0,
            "420 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "acmer_p2_20w",
            "ACMER P2 20W",
            420.0,
            400.0,
            "420 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "acmer_p2_33w",
            "ACMER P2 33W",
            420.0,
            400.0,
            "420 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "acmer_s2_pro_36w",
            "ACMER S2 Pro 36W",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "acmer_s2_pro_48w",
            "ACMER S2 Pro 48W",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        // Two sources in one head, chosen with a switch on the head.
        documented_grbl_usb_preset(
            "acmer_p3_ir_diode",
            "ACMER P3 IR & Diode (10W + 2W IR)",
            400.0,
            390.0,
            "400 x 390 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Choose the diode or the infrared laser with the switch on the laser head before each job. Beam Bench does not switch it. The infrared beam is invisible. Wear eye protection rated for both lasers.",
        ),
        // Scope and settings: docs/machines/acmer-usb-expansion.md.
        usb_flatbed!("acmer_s1_2_5w", "ACMER S1 2.5W", 130, 130, 10000),
        usb_flatbed!("acmer_s1_3_5w", "ACMER S1 3.5W", 130, 130, 10000),
        usb_flatbed!("acmer_s1_6w", "ACMER S1 6W", 130, 130, 10000),
        usb_flatbed!("acmer_k1_2_5w", "ACMER K1 2.5W", 150, 150, 10000),
        usb_flatbed!("acmer_k1_3_5w", "ACMER K1 3.5W", 150, 150, 10000),
        usb_flatbed!("acmer_k1_7w", "ACMER K1 7W", 150, 150, 10000),
        usb_flatbed!("acmer_k1_12w", "ACMER K1 12W", 150, 150, 10000),
        usb_flatbed!("acmer_p1_10w", "ACMER P1 10W", 400, 410, 10000, rear_left),
        usb_flatbed!("acmer_p1_20w", "ACMER P1 20W", 390, 385, 10000, rear_left),
        usb_flatbed!(
            "acmer_p1_10w_l60_extended",
            "ACMER P1 10W L60 Extended (400 x 800 mm)",
            400,
            800,
            10000,
            rear_left
        ),
        usb_flatbed!(
            "acmer_p1_20w_l60_extended",
            "ACMER P1 20W L60 Extended (390 x 775 mm)",
            390,
            775,
            10000,
            rear_left
        ),
        usb_flatbed!("acmer_p1_s_pro_20w", "ACMER P1 S Pro 20W", 380, 350, 10000),
        usb_flatbed!("acmer_p3_24w", "ACMER P3 24W", 400, 400, 6000),
        usb_flatbed!("acmer_p3_48w", "ACMER P3 48W", 400, 390, 6000),
        usb_flatbed!("acmer_p3_ir_2w", "ACMER P3 IR 2W (1064 nm)", 400, 400, 6000),
        usb_flatbed!("acmer_x1_120w", "ACMER X1 120W", 800, 800, 6000),
        usb_flatbed!("acmer_x1_plus_120w", "ACMER X1 Plus 120W", 1250, 1250, 6000),
        usb_flatbed!(
            "acmer_x1_ultra_120w",
            "ACMER X1 Ultra 120W",
            1250,
            2450,
            6000
        ),
        // Scope and settings: docs/machines/elidor-usb-presets.md.
        usb_flatbed!("elidor_z6_6w", "ELIDOR Z6 6W", 300, 300, 10000),
        usb_flatbed!("elidor_z6_12w", "ELIDOR Z6 12W", 300, 300, 10000),
        StaticProfilePreset {
            description: "USB GRBL preset for the X2 with a replacement 12W module. Physical testing pending.",
            ..usb_flatbed!(
                "wainlux_x2_12w",
                "Wainlux X2 (12W module)",
                200,
                150,
                6000,
                synchronous
            )
        },
        // USB settings and axis order: docs/machines/carverall-usb-presets.md.
        usb_flatbed!(
            "carverall_k15_pro_5w",
            "Carverall K15 Pro 5W",
            200,
            300,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_k15_pro_7w",
            "Carverall K15 Pro 7W",
            200,
            300,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_k15_pro_10w",
            "Carverall K15 Pro 10W",
            200,
            300,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_k15_pro_12w",
            "Carverall K15 Pro 12W",
            200,
            300,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_k15_pro_1w_ir",
            "Carverall K15 Pro 1W IR",
            200,
            300,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_a1_pro_5w",
            "Carverall A1 Pro 5W",
            100,
            100,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_a1_pro_7w",
            "Carverall A1 Pro 7W",
            100,
            100,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_a1_pro_10w",
            "Carverall A1 Pro 10W",
            100,
            100,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_a1_pro_12w",
            "Carverall A1 Pro 12W",
            100,
            100,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_a1_pro_1w_ir",
            "Carverall A1 Pro 1W IR",
            100,
            95,
            6000,
            synchronous
        ),
        usb_flatbed!(
            "carverall_x1_pro_jl9_20w",
            "Carverall X1 Pro (JL9) 20W",
            300,
            300,
            6000,
            synchronous
        ),
        // Manufacturer job file and scale: docs/machines/genmitsu-usb-presets.md.
        usb_flatbed!(
            "genmitsu_jinsoku_le_1620_5_5w",
            "Genmitsu Jinsoku LE-1620 5.5W",
            160,
            200,
            4000
        ),
        // Scope and settings: docs/machines/genmitsu-laser-modules.md.
        usb_flatbed!(
            "genmitsu_kiosk_1w_ir",
            "Genmitsu Kiosk 1W IR",
            100,
            100,
            7000
        ),
        usb_flatbed!(
            "genmitsu_kortek_1w_ir",
            "Genmitsu Kortek 1W IR",
            150,
            150,
            7000
        ),
        usb_flatbed!(
            "genmitsu_jinsoku_lc_60a_10w",
            "Genmitsu Jinsoku LC-60A 10W",
            600,
            600,
            10000,
            baud = 115200,
            scale = 10000
        ),
        usb_flatbed!(
            "genmitsu_3018_pro_5_5w",
            "Genmitsu 3018-PRO (5.5W laser)",
            300,
            180,
            1000
        ),
        usb_flatbed!(
            "genmitsu_3018_prover_v1_5_5w",
            "Genmitsu 3018-PROVer V1 (5.5W laser)",
            260,
            155,
            1000
        ),
        usb_flatbed!(
            "genmitsu_3018_prover_v2_5_5w",
            "Genmitsu 3018-PROVer V2 (5.5W laser)",
            290,
            180,
            1000
        ),
        usb_flatbed!(
            "genmitsu_cubiko_5_5w",
            "Genmitsu Cubiko (5.5W laser)",
            145,
            110,
            1000
        ),
        usb_flatbed!(
            "genmitsu_3020_pro_max_5_5w",
            "Genmitsu 3020-PRO MAX (5.5W laser)",
            300,
            200,
            1000
        ),
        usb_flatbed!(
            "genmitsu_3020_pro_max_v2_5_5w",
            "Genmitsu 3020-PRO MAX V2 (5.5W laser)",
            300,
            205,
            1000
        ),
        usb_flatbed!(
            "genmitsu_3020_pro_max_v2_10w",
            "Genmitsu 3020-PRO MAX V2 (10W laser)",
            300,
            205,
            1000
        ),
        usb_flatbed!(
            "genmitsu_3030_prover_max_5_5w",
            "Genmitsu 3030-PROVer MAX (5.5W laser)",
            300,
            300,
            1000
        ),
        usb_flatbed!(
            "genmitsu_3030_prover_max_10w",
            "Genmitsu 3030-PROVer MAX (10W laser)",
            300,
            300,
            1000
        ),
        usb_flatbed!(
            "genmitsu_proverxl_4030_v1_5_5w",
            "Genmitsu PROVerXL 4030 V1 (5.5W laser)",
            400,
            300,
            1000
        ),
        usb_flatbed!(
            "genmitsu_proverxl_4030_v2_5_5w",
            "Genmitsu PROVerXL 4030 V2 (5.5W laser)",
            400,
            300,
            1000
        ),
        usb_flatbed!(
            "genmitsu_proverxl_4030_v2_10w",
            "Genmitsu PROVerXL 4030 V2 (10W laser)",
            400,
            300,
            1000
        ),
        usb_flatbed!(
            "genmitsu_proverxl_6050_plus_5_5w",
            "Genmitsu PROVerXL 6050 Plus (5.5W laser)",
            600,
            500,
            1000
        ),
        usb_flatbed!(
            "genmitsu_proverxl_6050_plus_10w",
            "Genmitsu PROVerXL 6050 Plus (10W laser)",
            600,
            500,
            1000
        ),
        usb_flatbed!(
            "genmitsu_4040_pro_5_5w",
            "Genmitsu 4040-PRO (5.5W laser)",
            400,
            400,
            1000
        ),
        usb_flatbed!(
            "genmitsu_4040_pro_10w",
            "Genmitsu 4040-PRO (10W laser)",
            400,
            400,
            1000
        ),
        usb_flatbed!(
            "genmitsu_4040_reno_5_5w",
            "Genmitsu 4040-RENO (5.5W laser)",
            400,
            380,
            1000
        ),
        usb_flatbed!(
            "genmitsu_4040_pro_max_10w",
            "Genmitsu 4040-PRO MAX (10W laser)",
            400,
            400,
            1000
        ),
        // Scope and settings: docs/machines/genmitsu-usb-presets.md.
        usb_flatbed!(
            "genmitsu_kiosk_2_5w",
            "Genmitsu Kiosk 2.5W",
            100,
            100,
            12000
        ),
        usb_flatbed!("genmitsu_kiosk_5w", "Genmitsu Kiosk 5W", 100, 100, 12000),
        usb_flatbed!("genmitsu_kiosk_10w", "Genmitsu Kiosk 10W", 100, 100, 12000),
        usb_flatbed!(
            "genmitsu_kortek_2_5w",
            "Genmitsu Kortek 2.5W (150 x 150 mm)",
            150,
            150,
            7000
        ),
        usb_flatbed!(
            "genmitsu_kortek_5w",
            "Genmitsu Kortek 5W (150 x 150 mm)",
            150,
            150,
            7000
        ),
        usb_flatbed!(
            "genmitsu_kortek_10w",
            "Genmitsu Kortek 10W (150 x 150 mm)",
            150,
            150,
            7000
        ),
        usb_flatbed!("genmitsu_kintix_5w", "Genmitsu Kintix 5W", 200, 100, 90000),
        usb_flatbed!(
            "genmitsu_kintix_10w",
            "Genmitsu Kintix 10W",
            200,
            100,
            90000
        ),
        usb_flatbed!("genmitsu_l8_20w", "Genmitsu L8 20W", 400, 400, 40000),
        usb_flatbed!("genmitsu_l8_40w", "Genmitsu L8 40W", 390, 390, 40000),
        usb_flatbed!(
            "genmitsu_le5040_5_5w",
            "Genmitsu LE5040 5.5W",
            500,
            400,
            6000
        ),
        usb_flatbed!(
            "genmitsu_jinsoku_lc_40_5_5w",
            "Genmitsu Jinsoku LC-40 5.5W (GRBL)",
            395,
            365,
            6000,
            baud = 115200,
            scale = 10000
        ),
        usb_flatbed!(
            "genmitsu_jinsoku_lc_40_10w",
            "Genmitsu Jinsoku LC-40 10W (GRBL)",
            395,
            365,
            6000,
            baud = 115200,
            scale = 10000
        ),
        usb_flatbed!(
            "genmitsu_jinsoku_lc_50_plus_10w",
            "Genmitsu Jinsoku LC-50 Plus 10W",
            500,
            400,
            20000,
            baud = 115200,
            scale = 10000
        ),
        usb_flatbed!(
            "genmitsu_jinsoku_lc_60a_5_5w",
            "Genmitsu Jinsoku LC-60A 5.5W",
            600,
            600,
            10000,
            baud = 115200,
            scale = 10000
        ),
        // Scope and settings: docs/machines/neje-usb-presets.md.
        usb_flatbed!(
            "neje_master_2",
            "NEJE Master 2 (170 x 170 mm)",
            neje_master_2,
            baud = 38400
        ),
        usb_flatbed!(
            "neje_master_2_plus",
            "NEJE Master 2 Plus",
            255,
            420,
            6000,
            baud = 38400,
            scale = 1000
        ),
        usb_flatbed!(
            "neje_master_2_max",
            "NEJE Master 2 Max",
            810,
            460,
            6000,
            baud = 38400,
            scale = 1000
        ),
        usb_flatbed!(
            "neje_master_2s",
            "NEJE Master 2S (170 x 170 mm)",
            neje_master_2,
            baud = 115200
        ),
        usb_flatbed!("neje_master_2s_plus", "NEJE Master 2S Plus", 255, 420, 6000),
        usb_flatbed!("neje_master_2s_max", "NEJE Master 2S Max", 810, 460, 6000),
        usb_flatbed!("neje_3", "NEJE 3", 170, 170, 6000),
        usb_flatbed!("neje_3_plus", "NEJE 3 Plus", 255, 420, 6000),
        usb_flatbed!("neje_3_pro", "NEJE 3 Pro", 400, 410, 6000),
        usb_flatbed!("neje_3_max", "NEJE 3 Max", 810, 460, 6000),
        usb_flatbed!("neje_max_4", "NEJE Max 4", 750, 460, 6000),
        StaticProfilePreset {
            description: "Beta. USB in GRBL mode. Physical testing pending.",
            guidance_key: Some("neje_max_4_v2"),
            advisory_text: Some(
                "Switch the laser to GRBL mode first. 720 × 450 mm, front-left origin, S1000. USB 115200 baud. Verify $30 and $32=1. Homing and automatic air assist are off.",
            ),
            ..usb_flatbed!("neje_max_4_v2", "NEJE Max 4 V2", 720, 450, 6000)
        },
        usb_flatbed!(
            "neje_max_4_v2_plus_extended",
            "NEJE Max 4 V2+ Extended (720 x 1030 mm)",
            720,
            1030,
            6000
        ),
        usb_flatbed!("neje_5", "NEJE 5", 170, 170, 6000),
        usb_flatbed!("neje_5_plus", "NEJE 5 Plus", 260, 400, 6000),
        usb_flatbed!("neje_5_pro", "NEJE 5 Pro", 360, 360, 6000),
        // Exact models, USB settings and sources: docs/machines/ortur-usb-presets.md.
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "ortur_lm1",
                "Ortur Laser Master 1 (original)",
                150.0,
                160.0,
                "150 x 160 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "ortur_lm2",
                "Ortur Laser Master 2 (original)",
                400.0,
                430.0,
                "400 x 430 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 5000.0,
            ..documented_grbl_usb_preset(
                "ortur_lm2_s2",
                "Ortur Laser Master 2 S2 (LU2-2 / LU2-4)",
                390.0,
                410.0,
                "390 x 410 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 5000.0,
            ..documented_grbl_usb_preset(
                "ortur_lm2_s2_10w",
                "Ortur Laser Master 2 S2 10W (LU2-10A)",
                390.0,
                400.0,
                "390 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 5000.0,
            ..documented_grbl_usb_preset(
                "ortur_lm2_s2_ir_1_3w",
                "Ortur Laser Master 2 S2 1.3W IR (LR4-1A)",
                390.0,
                400.0,
                "390 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 5000.0,
            ..documented_grbl_usb_preset(
                "ortur_lm2_s2_etk1",
                "Ortur Laser Master 2 S2 + ETK1.0 extension (LU2-2 / LU2-4)",
                390.0,
                800.0,
                "390 x 800 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Use only with the factory extension kit installed. Check $130 and $131 against the extended travel before framing.",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 5000.0,
            ..documented_grbl_usb_preset(
                "ortur_lm2_s2_10w_etk1",
                "Ortur Laser Master 2 S2 10W + ETK1.0 extension (LU2-10A)",
                390.0,
                790.0,
                "390 x 790 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Use only with the factory extension kit installed. Check $130 and $131 against the extended travel before framing.",
            )
        },
        documented_grbl_usb_preset(
            "ortur_lm2_pro_s2_etk1",
            "Ortur Laser Master 2 Pro S2 + ETK1.0 extension",
            400.0,
            800.0,
            "400 x 800 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Use only with the factory extension kit installed. Check $130 and $131 against the extended travel before framing.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_5_5w",
            "Ortur Laser Master 3 5.5W (LU2-4 SF / LF)",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_10w_etk2",
            "Ortur Laser Master 3 10W + ETK2.0 extension (LU2-10A)",
            400.0,
            850.0,
            "400 x 850 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Use only with the factory extension kit installed. Check $130 and $131 against the extended travel before framing.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_20w_etk2",
            "Ortur Laser Master 3 20W + ETK2.0 extension (LU3-20A / B)",
            400.0,
            830.0,
            "400 x 830 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Use only with the factory extension kit installed. Check $130 and $131 against the extended travel before framing.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_le_2_1w",
            "Ortur Laser Master 3 LE 2.1W (LU2-2)",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_le_20w",
            "Ortur Laser Master 3 LE 20W (LU3-20A / B)",
            400.0,
            380.0,
            "400 x 380 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "aufero_laser_2_10w",
            "Aufero Laser 2 10W (LU2-10A)",
            390.0,
            390.0,
            "390 x 390 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "aufero_laser_2_extended",
            "Aufero Laser 2 + Y-axis extension (LU2-2 / LU2-4 / LU2-10A)",
            390.0,
            600.0,
            "390 x 600 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Use only with the factory extension kit installed. Check $130 and $131 against the extended travel before framing.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm2_pro_s1",
            "Ortur Laser Master 2 Pro S1",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm2_pro_s2_10w",
            "Ortur Laser Master 2 Pro S2 10W (LU2-10A)",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_le_5w",
            "Ortur Laser Master 3 LE 5W / 5.5W (LU3-5 / LU2-4 SF / LF)",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm_h10",
            "Ortur Laser Master H10 (LU2-4 / LU2-10A / LU3-20A/B)",
            300.0,
            300.0,
            "300 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_h20_10w",
            "Ortur H20 10W",
            420.0,
            300.0,
            "420 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_h20_20w",
            "Ortur H20 20W",
            420.0,
            300.0,
            "420 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_h20_40w",
            "Ortur H20 40W",
            410.0,
            275.0,
            "410 x 275 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_h20_ir_2w",
            "Ortur H20 2W IR (LR4-2A)",
            420.0,
            275.0,
            "420 x 275 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "ortur_r1_5w",
                "Ortur R1 5W (LU3-5B)",
                100.0,
                100.0,
                "100 x 100 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "ortur_r1_ir_1_3w",
                "Ortur R1 1.3W IR (LR4-1A)",
                100.0,
                80.0,
                "100 x 80 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        documented_grbl_usb_preset(
            "ortur_r2_10w",
            "Ortur R2 10W",
            300.0,
            210.0,
            "300 x 210 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_r2_20w",
            "Ortur R2 20W",
            300.0,
            190.0,
            "300 x 190 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_r2_ir_1_3w",
            "Ortur R2 1.3W IR (LR4-1A)",
            300.0,
            210.0,
            "300 x 210 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_f20",
            "Ortur F20",
            150.0,
            150.0,
            "150 x 150 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_f20_pro",
            "Ortur F20 Pro",
            150.0,
            150.0,
            "150 x 150 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "aufero_laser_3",
            "Aufero Laser 3 (LU3-5 / LU2-10B)",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        // Documentation-based model entries: docs/machines/common-grbl-usb-presets.md.
        documented_grbl_usb_preset(
            "ortur_lm2_pro_s2",
            "Ortur Laser Master 2 Pro S2 (LU2-2 / LU2-4)",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_10w",
            "Ortur Laser Master 3 10W (LU2-10A)",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_20w",
            "Ortur Laser Master 3 20W (LU3-20A / B)",
            400.0,
            380.0,
            "400 x 380 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_40w",
            "Ortur Laser Master 3 40W (LU3-40A)",
            400.0,
            380.0,
            "400 x 380 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "ortur_lm3_le_10w",
            "Ortur Laser Master 3 LE 10W (LU2-10A)",
            400.0,
            400.0,
            "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "aufero_laser_1",
                "Aufero Laser 1 (LU2-2 / LU2-4)",
                180.0,
                180.0,
                "180 x 180 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        documented_grbl_usb_preset(
            "aufero_laser_2",
            "Aufero Laser 2 (LU2-2 / LU2-4)",
            390.0,
            390.0,
            "390 x 390 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        // Stock 20W frame: docs/machines/algolaser-alpha-mk2-20w.md.
        StaticProfilePreset {
            max_speed_mm_min: 30000.0,
            homing_enabled: true,
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "algolaser_alpha_mk2_20w",
                "AlgoLaser Alpha MK2 20W",
                400.0,
                410.0,
                "Stock 20W frame, front-left origin. Check $30=1000 and $32=1. Air assist uses M8/M9.",
            )
        },
        // Stock and extended frames: docs/machines/algolaser-usb-presets.md.
        usb_flatbed!(
            "algolaser_alpha_22w",
            "AlgoLaser Alpha 22W",
            400,
            400,
            20000
        ),
        usb_flatbed!(
            "algolaser_alpha_22w_extended",
            "AlgoLaser Alpha 22W Extended (400 x 850 mm)",
            400,
            850,
            20000
        ),
        usb_flatbed!(
            "algolaser_alpha_mk2_10w",
            "AlgoLaser Alpha MK2 10W",
            400,
            400,
            20000
        ),
        usb_flatbed!(
            "algolaser_alpha_mk2_20w_extended",
            "AlgoLaser Alpha MK2 20W Extended (400 x 850 mm)",
            400,
            850,
            20000
        ),
        usb_flatbed!(
            "algolaser_alpha_mk2_40w",
            "AlgoLaser Alpha MK2 40W",
            400,
            386,
            20000
        ),
        usb_flatbed!(
            "algolaser_delta_22w",
            "AlgoLaser Delta 22W",
            440,
            415,
            30000
        ),
        usb_flatbed!(
            "algolaser_delta_40w",
            "AlgoLaser Delta 40W",
            425,
            415,
            30000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_2w",
            "AlgoLaser DIY KIT 2W",
            400,
            400,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_5w",
            "AlgoLaser DIY KIT 5W",
            400,
            400,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_10w",
            "AlgoLaser DIY KIT 10W",
            400,
            400,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_2w_extended",
            "AlgoLaser DIY KIT 2W Extended (400 x 850 mm)",
            400,
            850,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_5w_extended",
            "AlgoLaser DIY KIT 5W Extended (400 x 850 mm)",
            400,
            850,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_10w_extended",
            "AlgoLaser DIY KIT 10W Extended (400 x 850 mm)",
            400,
            850,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mini_2w",
            "AlgoLaser DIY KIT MINI 2W",
            300,
            300,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mini_5w",
            "AlgoLaser DIY KIT MINI 5W",
            300,
            300,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mini_10w",
            "AlgoLaser DIY KIT MINI 10W",
            300,
            300,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mk2_5w",
            "AlgoLaser DIY KIT MK2 5W",
            400,
            435,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mk2_10w",
            "AlgoLaser DIY KIT MK2 10W",
            400,
            435,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mk2_20w",
            "AlgoLaser DIY KIT MK2 20W",
            400,
            435,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mk2_5w_extended",
            "AlgoLaser DIY KIT MK2 5W Extended (400 x 880 mm)",
            400,
            880,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mk2_10w_extended",
            "AlgoLaser DIY KIT MK2 10W Extended (400 x 880 mm)",
            400,
            880,
            12000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mk3_8w",
            "AlgoLaser DIY KIT MK3 8W",
            400,
            400,
            15000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mk3_15w",
            "AlgoLaser DIY KIT MK3 15W",
            400,
            400,
            15000
        ),
        usb_flatbed!(
            "algolaser_diy_kit_mk3_20w",
            "AlgoLaser DIY KIT MK3 20W",
            400,
            400,
            15000
        ),
        usb_flatbed!("algolaser_pixi_3w", "AlgoLaser Pixi 3W", 100, 100, 6000),
        usb_flatbed!("algolaser_pixi_5w", "AlgoLaser Pixi 5W", 100, 100, 6000),
        usb_flatbed!("algolaser_pixi_10w", "AlgoLaser Pixi 10W", 100, 100, 6000),
        usb_flatbed!(
            "algolaser_pixi_ir_1_5w",
            "AlgoLaser Pixi IR 1.5W",
            80,
            80,
            6000
        ),
        usb_flatbed!(
            "algolaser_t150_pro_3w",
            "AlgoLaser T150 Pro 3W",
            150,
            150,
            8000
        ),
        usb_flatbed!(
            "algolaser_t150_pro_6w",
            "AlgoLaser T150 Pro 6W",
            150,
            150,
            8000
        ),
        usb_flatbed!(
            "algolaser_t150_pro_10w",
            "AlgoLaser T150 Pro 10W",
            150,
            150,
            8000
        ),
        // Stock and extended frames: docs/machines/mecpow-usb-presets.md.
        usb_flatbed!("mecpow_m1_3_5w", "Mecpow M1 3.5W", 100, 100, 10000),
        usb_flatbed!("mecpow_m1_5w", "Mecpow M1 5W", 100, 100, 10000),
        usb_flatbed!("mecpow_x3_5w", "Mecpow X3 5W", 400, 410, 10000),
        usb_flatbed!(
            "mecpow_x3_5w_ex3_extended",
            "Mecpow X3 5W EX3 Extended (400 x 750 mm)",
            400,
            750,
            10000
        ),
        usb_flatbed!("mecpow_x3_pro_10w", "Mecpow X3 Pro 10W", 400, 410, 10000),
        usb_flatbed!(
            "mecpow_x3_pro_10w_ex3_extended",
            "Mecpow X3 Pro 10W EX3 Extended (400 x 750 mm)",
            400,
            750,
            10000
        ),
        usb_flatbed!("mecpow_x3s_7w", "Mecpow X3S 7W", 360, 360, 10000),
        usb_flatbed!("mecpow_x3s_12w", "Mecpow X3S 12W", 360, 360, 10000),
        usb_flatbed!(
            "mecpow_x3s_7w_extended",
            "Mecpow X3S 7W Extended (360 x 730 mm)",
            360,
            730,
            10000
        ),
        usb_flatbed!(
            "mecpow_x3s_12w_extended",
            "Mecpow X3S 12W Extended (360 x 730 mm)",
            360,
            730,
            10000
        ),
        usb_flatbed!("mecpow_x4_22w", "Mecpow X4 22W", 410, 400, 22000, M7),
        usb_flatbed!(
            "mecpow_x4_pro_22w",
            "Mecpow X4 Pro 22W",
            410,
            400,
            22000,
            M7
        ),
        usb_flatbed!("mecpow_x4_pro_40w", "Mecpow X4 Pro 40W", 400, 398, 30000),
        usb_flatbed!("mecpow_x5_22w", "Mecpow X5 22W", 600, 600, 28000, M7),
        usb_flatbed!(
            "mecpow_x5_pro_33w",
            "Mecpow X5 Pro 33W",
            600,
            600,
            28000,
            M7
        ),
        // Reported laser conversion with limit switches: docs/machines/cnc-3018-pro.md.
        StaticProfilePreset {
            max_speed_mm_min: 2000.0,
            homing_enabled: true,
            origin: WorkspaceOrigin::TopLeft,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
            ..documented_grbl_usb_preset(
                "cnc_3018_pro_awoopecker_v3_1",
                "CNC 3018 Pro (Awoopecker V3.1, laser)",
                300.0,
                180.0,
                "Verify the rear-left work origin and frame with the laser off. Machine coordinates can be negative after homing. Check $22=1, $30=1000 and $32=1.",
            )
        },
        // Scope and settings: docs/machines/k40-controller-presets.md.
        k40_smoothie_preset(
            "k40_omtech_plus_smoothie",
            "K40 CO2 40W (OMTech K40+ Control Card, Smoothieware)",
            WorkspaceOrigin::TopLeft,
        ),
        k40_smoothie_preset(
            "k40_cohesion3d_laserboard",
            "K40 CO2 40W (Cohesion3D LaserBoard, Smoothieware)",
            WorkspaceOrigin::BottomLeft,
        ),
        k40_smoothie_preset(
            "k40_cohesion3d_mini",
            "K40 CO2 40W (Cohesion3D Mini, Smoothieware)",
            WorkspaceOrigin::BottomLeft,
        ),
        k40_smoothie_preset(
            "k40_smoothieboard_4xc",
            "K40 CO2 40W (Smoothieboard 4XC, Smoothieware)",
            WorkspaceOrigin::TopLeft,
        ),
        k40_nano_preset("k40_lihuiyu_m2_nano", "K40 CO2 40W (Lihuiyu M2 Nano)"),
        k40_nano_preset("k40_lihuiyu_m3_nano", "K40 CO2 40W (Lihuiyu M3 Nano)"),
        usb_flatbed!(
            "k40_co2_40w_vms_tech_lx2b",
            "K40 CO2 40W (VMS Tech LX2b)",
            300,
            200,
            6000,
            baud = 921600,
            scale = 1000
        ),
        usb_flatbed!(
            "k40_co2_40w_vms_tech_lx4s",
            "K40 CO2 40W (VMS Tech LX4s)",
            300,
            200,
            6000,
            baud = 921600,
            scale = 1000
        ),
        usb_flatbed!(
            "k40_co2_40w_awesome_tech_mini_gerbil_2_mg2",
            "K40 CO2 40W (Awesome Tech Mini Gerbil 2, MG2)",
            300,
            200,
            5000,
            rear_left
        ),
        usb_flatbed!(
            "k40_co2_40w_awesome_tech_mini_gerbil_3_mg3",
            "K40 CO2 40W (Awesome Tech Mini Gerbil 3, MG3)",
            300,
            200,
            8000,
            rear_left
        ),
        // Stock K40 XY setup only; retrofit wiring must be checked separately.
        // Sources and exclusions: docs/machines/monport-usb-presets.md.
        StaticProfilePreset {
            homing_enabled: true,
            origin: WorkspaceOrigin::TopLeft,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
            ..documented_grbl_usb_preset(
                "monport_k40_grbl_2_0",
                "Monport K40 (GRBL 2.0 controller)",
                300.0,
                200.0,
                "GRBL USB only: 115200 baud, X 300 x Y 200 mm, rear-left origin, S1000/M4. Verify $30, $32=1 and both axis directions. Home only after checking switches and $22=1. Keep water cooling running; frame with the laser off and use low-power tests. Manual air and focus. Nano, Ruida and modified wiring need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            origin: WorkspaceOrigin::TopLeft,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
            ..documented_grbl_usb_preset(
                "monport_k40_pro",
                "Monport K40 Pro 40W (GRBL / G320)",
                300.0,
                200.0,
                "GRBL USB only: 115200 baud, X 300 x Y 200 mm, rear-left origin, S1000/M4. Verify $30, $32=1 and both axis directions. Home only after checking switches and $22=1. Keep water cooling running; frame with the laser off and use low-power tests. Manual air and focus. Nano, Ruida and modified wiring need separate setup.",
            )
        },
        // Exact modules, axis ordering and control sources: docs/machines/artilume-usb-presets.md.
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_2_5w",
                "Artilume T1 2.5W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_3w",
                "Artilume T1 3W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_6w",
                "Artilume T1 6W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_7w",
                "Artilume T1 7W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_10w",
                "Artilume T1 10W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_12w",
                "Artilume T1 12W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_ir_1w",
                "Artilume T1 1W IR (1064nm)",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_p_3w",
                "Artilume T1-P 3W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_p_7w",
                "Artilume T1-P 7W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_p_12w",
                "Artilume T1-P 12W",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_t1_p_ir_1w",
                "Artilume T1-P 1W IR (1064nm)",
                150.0,
                200.0,
                "USB: 115200 baud. X 150 x Y 200 mm, front-left origin, S1000. Verify $30 and $32=1. Secure the unfolded machine and remove limit-switch shipping tape. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        documented_grbl_usb_preset(
            "artilume_u1_3w",
            "Artilume U1 3W",
            200.0,
            150.0,
            "USB: 115200 baud. X 200 x Y 150 mm, front-left origin, S1000. Verify $30 and $32=1. Homing and automatic air assist are off. Wi-Fi and accessories need separate setup.",
        ),
        documented_grbl_usb_preset(
            "artilume_u1_7w",
            "Artilume U1 7W",
            200.0,
            150.0,
            "USB: 115200 baud. X 200 x Y 150 mm, front-left origin, S1000. Verify $30 and $32=1. Homing and automatic air assist are off. Wi-Fi and accessories need separate setup.",
        ),
        documented_grbl_usb_preset(
            "artilume_u1_12w",
            "Artilume U1 12W",
            200.0,
            150.0,
            "USB: 115200 baud. X 200 x Y 150 mm, front-left origin, S1000. Verify $30 and $32=1. Homing and automatic air assist are off. Wi-Fi and accessories need separate setup.",
        ),
        documented_grbl_usb_preset(
            "artilume_u1_ir_1w",
            "Artilume U1 1W IR (1064nm)",
            200.0,
            150.0,
            "USB: 115200 baud. X 200 x Y 150 mm, front-left origin, S1000. Verify $30 and $32=1. Homing and automatic air assist are off. Wi-Fi and accessories need separate setup.",
        ),
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_a4_7w",
                "Artilume A4 7W",
                400.0,
                400.0,
                "USB: 115200 baud. X 400 x Y 400 mm, front-left origin, S1000. Verify $30 and $32=1. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_a4_12w",
                "Artilume A4 12W",
                400.0,
                400.0,
                "USB: 115200 baud. X 400 x Y 400 mm, front-left origin, S1000. Verify $30 and $32=1. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        StaticProfilePreset {
            homing_enabled: true,
            ..documented_grbl_usb_preset(
                "artilume_a4_22w",
                "Artilume A4 22W",
                400.0,
                400.0,
                "USB: 115200 baud. X 400 x Y 400 mm, front-left origin, S1000. Verify $30 and $32=1. Home only after checking the switches and $22=1. Automatic air assist is off. Wi-Fi and accessories need separate setup.",
            )
        },
        // Exact AtomStack revisions and control sources: docs/machines/atomstack-usb-presets.md.
        StaticProfilePreset {
            default_baud_rate: 460_800,
            ..documented_grbl_usb_preset(
                "atomstack_swift_7w",
                "AtomStack Swift 7W",
                300.0,
                300.0,
                "USB: 460800 baud. 300 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            default_baud_rate: 460_800,
            ..documented_grbl_usb_preset(
                "atomstack_swift_12w",
                "AtomStack Swift 12W",
                300.0,
                300.0,
                "USB: 460800 baud. 300 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_10w",
                "AtomStack A5 10W (original, input rating)",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_15w",
                "AtomStack A5 15W (original, input rating)",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_20w",
                "AtomStack A5 20W (original, input rating)",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_30w",
                "AtomStack A5 30W (original, input rating)",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_pro",
                "AtomStack A5 Pro (original)",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_pro_plus",
                "AtomStack A5 Pro+",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_m30",
                "AtomStack A5 M30",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_m40",
                "AtomStack A5 M40",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_m50",
                "AtomStack A5 M50",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            max_speed_mm_min: 3000.0,
            ..documented_grbl_usb_preset(
                "atomstack_a5_m50_pro",
                "AtomStack A5 M50 Pro",
                410.0,
                400.0,
                "410 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        documented_grbl_usb_preset(
            "atomstack_a5_pro_v2",
            "AtomStack A5 Pro V2",
            400.0,
            365.0,
            "400 x 365 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "atomstack_a6_pro",
            "AtomStack A6 Pro",
            365.0,
            305.0,
            "365 x 305 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "atomstack_a12_pro",
            "AtomStack A12 Pro",
            365.0,
            305.0,
            "365 x 305 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "atomstack_a24_pro",
            "AtomStack A24 Pro",
            360.0,
            280.0,
            "360 x 280 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "atomstack_x12_pro",
            "AtomStack X12 Pro",
            365.0,
            305.0,
            "365 x 305 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "atomstack_a20_pro",
                "AtomStack A20 Pro (original)",
                400.0,
                400.0,
                "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "atomstack_a30_pro",
                "AtomStack A30 Pro",
                400.0,
                400.0,
                "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M7",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "atomstack_a40_pro",
                "AtomStack A40 Pro (original)",
                400.0,
                400.0,
                "400 x 400 mm, front-left origin, S1000, M7/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M7",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "atomstack_a40_max",
                "AtomStack A40 Max",
                800.0,
                400.0,
                "800 x 400 mm, front-left origin, S1000, M7/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M7",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "atomstack_x40_pro",
                "AtomStack X40 Pro (original)",
                400.0,
                400.0,
                "400 x 400 mm, front-left origin, S1000, M7/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M7",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "atomstack_x40_max",
                "AtomStack X40 Max",
                800.0,
                400.0,
                "800 x 400 mm, front-left origin, S1000, M7/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M7",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "atomstack_s40_pro",
                "AtomStack S40 Pro (original)",
                400.0,
                400.0,
                "400 x 400 mm, front-left origin, S1000, M7/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M7",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "atomstack_s40_max",
                "AtomStack S40 Max",
                800.0,
                400.0,
                "800 x 400 mm, front-left origin, S1000, M7/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "atomstack_a70_pro",
                "AtomStack A70 Pro",
                500.0,
                400.0,
                "500 x 400 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup. Focus using the machine controls before framing. Camera, rotary and conveyor workflows need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "atomstack_a70_max",
                "AtomStack A70 Max",
                850.0,
                800.0,
                "850 x 800 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup. Focus using the machine controls before framing. Camera, rotary and conveyor workflows need separate setup.",
            )
        },
        documented_grbl_usb_preset(
            "atomstack_x70_max",
            "AtomStack X70 Max",
            850.0,
            800.0,
            "850 x 800 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Focus using the machine controls before framing. Camera, rotary and conveyor workflows need separate setup.",
        ),
        StaticProfilePreset {
            default_baud_rate: 460_800,
            ..documented_grbl_usb_preset(
                "atomstack_p1_5w",
                "AtomStack P1 5W diode",
                110.0,
                110.0,
                "USB: 460800 baud. 110 x 110 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            )
        },
        StaticProfilePreset {
            default_baud_rate: 460_800,
            ..documented_grbl_usb_preset(
                "atomstack_kraft_lite_40w",
                "AtomStack Kraft Lite 40W",
                500.0,
                320.0,
                "USB: 460800 baud. 500 x 320 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Focus using the machine controls before framing. Camera, rotary and conveyor workflows need separate setup.",
            )
        },
        // Two sources in one beam, chosen with a button on the machine.
        StaticProfilePreset {
            default_baud_rate: 460_800,
            ..documented_grbl_usb_preset(
                "atomstack_kraft_dual_20w_ir",
                "AtomStack Kraft Dual Laser (20W + IR)",
                500.0,
                320.0,
                "USB: 460800 baud. 500 x 320 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Focus using the machine controls before framing. Camera, rotary and conveyor workflows need separate setup. Choose blue, infrared or both with the Laser mode button on the machine before each job. Beam Bench does not switch it. The infrared beam is invisible. Wear eye protection rated for both lasers.",
            )
        },
        StaticProfilePreset {
            default_baud_rate: 460_800,
            ..documented_grbl_usb_preset(
                "atomstack_hurricane_55w",
                "AtomStack Hurricane 55W CO2",
                500.0,
                300.0,
                "USB: 460800 baud. 500 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Focus using the machine controls before framing. Camera, rotary and conveyor workflows need separate setup.",
            )
        },
        StaticProfilePreset {
            default_baud_rate: 460_800,
            ..documented_grbl_usb_preset(
                "atomstack_glacier_90w",
                "AtomStack Glacier 90W",
                800.0,
                800.0,
                "USB: 460800 baud. 800 x 800 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Focus using the machine controls before framing. Camera, rotary and conveyor workflows need separate setup. Select the power mode in the software that came with the laser and close it before connecting Beam Bench.",
            )
        },
        StaticProfilePreset {
            default_baud_rate: 460_800,
            ..documented_grbl_usb_preset(
                "atomstack_glacier_120w",
                "AtomStack Glacier 120W",
                800.0,
                800.0,
                "USB: 460800 baud. 800 x 800 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Focus using the machine controls before framing. Camera, rotary and conveyor workflows need separate setup. Select the power mode in the software that came with the laser and close it before connecting Beam Bench.",
            )
        },
        documented_grbl_usb_preset(
            "atomstack_a10_pro_v2",
            "AtomStack A10 Pro V2",
            400.0,
            365.0,
            "400 x 365 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Use laser-spot positioning. Crosshair positioning and autofocus need separate setup.",
        ),
        documented_grbl_usb_preset(
            "atomstack_a20_pro_v2",
            "AtomStack A20 Pro V2",
            400.0,
            365.0,
            "400 x 365 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Use laser-spot positioning. Crosshair positioning and autofocus need separate setup.",
        ),
        documented_grbl_usb_preset(
            "atomstack_a40_pro_v2",
            "AtomStack A40 Pro V2",
            385.0,
            400.0,
            "385 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Use laser-spot positioning. Crosshair positioning and autofocus need separate setup.",
        ),
        // Sources and stock hardware scope: docs/machines/creality-cr-laser-falcon.md.
        cr_falcon("creality_cr_laser_falcon_5w", "Creality CR-Laser Falcon 5W"),
        cr_falcon(
            "creality_cr_laser_falcon_7_5w",
            "Creality CR-Laser Falcon 7.5W",
        ),
        cr_falcon(
            "creality_cr_laser_falcon_10w",
            "Creality CR-Laser Falcon 10W",
        ),
        documented_grbl_usb_preset(
            "creality_falcon2_12w",
            "Creality Falcon2 12W",
            400.0,
            415.0,
            "400 x 415 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "creality_falcon2_22w",
            "Creality Falcon2 22W",
            400.0,
            415.0,
            "400 x 415 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "creality_falcon2_40w",
            "Creality Falcon2 40W",
            400.0,
            415.0,
            "400 x 415 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        // Sources and stock hardware scope: docs/machines/creality-falcon-pro-a1c-a1-pro.md.
        documented_grbl_usb_preset(
            "creality_falcon_pro_10w",
            "Creality Falcon Pro 10W",
            400.0,
            415.0,
            "400 x 415 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "creality_falcon_a1c_5w",
            "Creality Falcon A1C 5W",
            150.0,
            150.0,
            "150 x 150 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "creality_falcon_a1c_10w",
            "Creality Falcon A1C 10W",
            150.0,
            150.0,
            "150 x 150 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        documented_grbl_usb_preset(
            "creality_falcon_a1_pro_20w",
            "Creality Falcon A1 Pro 20W",
            358.0,
            268.0,
            "358 x 268 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
        ),
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "sculpfun_s10",
                "Sculpfun S10 10W",
                385.0,
                385.0,
                "385 x 385 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "sculpfun_s30_5w",
                "Sculpfun S30 5W",
                380.0,
                385.0,
                "380 x 385 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "sculpfun_s30_ultra_11w",
                "Sculpfun S30 Ultra 11W",
                590.0,
                595.0,
                "590 x 595 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "sculpfun_s30_ultra_22w",
                "Sculpfun S30 Ultra 22W",
                590.0,
                595.0,
                "590 x 595 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            ..documented_grbl_usb_preset(
                "sculpfun_s30_ultra_33w",
                "Sculpfun S30 Ultra 33W",
                590.0,
                595.0,
                "590 x 595 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tt_2_5",
                "Two Trees TT-2.5",
                390.0,
                320.0,
                "390 x 320 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tt_5_5",
                "Two Trees TT-5.5",
                390.0,
                320.0,
                "390 x 320 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tt_50",
                "Two Trees TT-50",
                380.0,
                380.0,
                "380 x 380 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tts_25",
                "Two Trees TTS-25 (original)",
                300.0,
                300.0,
                "300 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tts_55",
                "Two Trees TTS-55 (original)",
                300.0,
                300.0,
                "300 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tts_10",
                "Two Trees TTS-10 (original)",
                300.0,
                300.0,
                "300 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tts_55_pro",
                "Two Trees TTS-55 Pro (5.5W)",
                300.0,
                300.0,
                "300 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3). Use Current Position or User Origin on a machine without homing switches.",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tts_10_pro",
                "Two Trees TTS-10 Pro",
                300.0,
                300.0,
                "300 x 300 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_tts_20_pro",
                "Two Trees TTS-20 Pro",
                418.0,
                418.0,
                "418 x 418 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            max_speed_mm_min: 3000.0,
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_ts1_mini",
                "Two Trees TS1 Mini",
                80.0,
                80.0,
                "80 x 80 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_ts2_10w",
                "Two Trees TS2 10W",
                450.0,
                450.0,
                "450 x 450 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_ts2_20w",
                "Two Trees TS2 20W",
                410.0,
                410.0,
                "410 x 410 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_ts2_40w",
                "Two Trees TS2 40W",
                450.0,
                410.0,
                "450 x 410 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_ts2_20w_max",
                "Two Trees TS2 20W Max",
                450.0,
                900.0,
                "450 x 900 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_ts2_40w_max",
                "Two Trees TS2 40W Max",
                450.0,
                900.0,
                "450 x 900 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        StaticProfilePreset {
            use_constant_power: true,
            ..documented_grbl_usb_preset(
                "twotrees_ts3_10w",
                "Two Trees TS3 10W (front-left flatbed)",
                300.0,
                200.0,
                "300 x 200 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            )
        },
        // Sources and stock hardware scope: docs/machines/creality-falcon-a1-10w.md.
        StaticProfilePreset {
            id: "creality_falcon_a1_10w",
            version: 2,
            name: "Creality Falcon A1 10W",
            description: "Beta. Documentation-based USB preset for stock hardware. Check travel and S-value max. Physical testing pending.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 381.0,
            bed_height_mm: 305.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: None,
        },
        // Sources and stock hardware scope: docs/machines/creality-falcon2-pro-22w.md.
        StaticProfilePreset {
            id: "creality_falcon2_pro_22w",
            version: 1,
            name: "Creality Falcon2 Pro 22W",
            description: "Documentation-based USB preset for stock hardware. Check travel and S-value max. Physical testing pending.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 400.0,
            bed_height_mm: 415.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: None,
        },
        // Sources and stock hardware scope: docs/machines/creality-falcon2-pro-40w.md.
        StaticProfilePreset {
            id: FALCON2_PRO_40W_PRESET,
            version: 1,
            name: "Creality Falcon2 Pro 40W",
            description: "Documentation-based USB preset for stock hardware. Check travel and S-value max. Physical testing pending.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 400.0,
            bed_height_mm: 415.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: None,
        },
        // Sources and stock hardware scope: docs/machines/creality-falcon2-pro-60w.md.
        StaticProfilePreset {
            id: "creality_falcon2_pro_60w",
            version: 2,
            name: "Creality Falcon2 Pro 60W",
            description: "Beta. Documentation-based USB preset for stock hardware. Check travel and S-value max. Physical testing pending.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: None,
        },
        // GRBL 1.1 USB scope and sources: docs/machines/longer-ray5-10w.md.
        StaticProfilePreset {
            id: "longer_ray5_10w",
            version: 1,
            name: "Longer RAY5 10W",
            description: "Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // GRBL 1.1 USB scope and sources: docs/machines/longer-usb-presets.md.
        StaticProfilePreset {
            id: "longer_ray5_5w",
            version: 1,
            name: "Longer RAY5 5W",
            description: "Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "400 x 400 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // GRBL 1.1 USB scope and sources: docs/machines/longer-usb-presets.md.
        StaticProfilePreset {
            id: "longer_ray5_20w",
            version: 1,
            name: "Longer RAY5 20W",
            description: "Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "375 x 365 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 375.0,
            bed_height_mm: 365.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // GRBL 1.1 USB scope and sources: docs/machines/longer-usb-presets.md.
        StaticProfilePreset {
            id: "longer_ray5_40w",
            version: 1,
            name: "Longer RAY5 40W",
            description: "Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "385 x 385 mm, front-left origin, S1000. Verify $30 and laser mode $32=1. Homing and automatic air assist are off. Other firmware and extensions need separate setup. Constant Power (M3).",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 385.0,
            bed_height_mm: 385.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: true,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // GRBL 1.1 USB scope and sources: docs/machines/longer-usb-presets.md.
        StaticProfilePreset {
            id: "longer_b1_20w",
            version: 1,
            name: "Longer Laser B1 20W",
            description: "Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "450 x 440 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 450.0,
            bed_height_mm: 440.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: true,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // GRBL 1.1 USB scope and sources: docs/machines/longer-usb-presets.md.
        StaticProfilePreset {
            id: "longer_b1_30w",
            version: 1,
            name: "Longer Laser B1 30W",
            description: "Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "450 x 440 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 450.0,
            bed_height_mm: 440.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: true,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // GRBL 1.1 USB scope and sources: docs/machines/longer-usb-presets.md.
        StaticProfilePreset {
            id: "longer_b1_40w",
            version: 1,
            name: "Longer Laser B1 40W",
            description: "Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "450 x 440 mm, front-left origin, S1000, M8/M9 air assist. Verify $30, $32=1, limit switches and pump. Automatic homing is off by default. Modified machines need separate setup.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 450.0,
            bed_height_mm: 440.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: true,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // Scope and sources: docs/machines/longer-nano.md.
        longer_nano_preset("longer_nano_6w", "Longer Nano 6W"),
        longer_nano_preset("longer_nano_pro_12w", "Longer Nano Pro 12W"),
        longer_nano_duo_preset(
            "longer_nano_duo_450nm",
            "Longer Nano Duo - 450 nm",
            "160 x 140 mm, front-left origin, S1000, 921600 baud, Constant Power (M3). Every job first sends $nano/work/mode=1, M98 and T0M6 to select engraving mode and the 450 nm blue laser. The laser selection has not been confirmed on a machine: wear eye protection rated for both 450 nm and 1064 nm. Homing and automatic air assist are off. Accessories need separate setup.",
            beambench_core::machine_profile::LONGER_NANO_DUO_BLUE_HEADER,
        ),
        longer_nano_duo_preset(
            "longer_nano_duo_1064nm",
            "Longer Nano Duo - 1064 nm",
            "160 x 140 mm, front-left origin, S1000, 921600 baud, Constant Power (M3). Every job first sends $nano/work/mode=1, M98 and T1M6 to select engraving mode and the 1064 nm infrared laser. The infrared beam is invisible. The laser selection has not been confirmed on a machine: wear eye protection rated for both 450 nm and 1064 nm. Homing and automatic air assist are off. Accessories need separate setup.",
            beambench_core::machine_profile::LONGER_NANO_DUO_INFRARED_HEADER,
        ),
        // Unified dual-source preset (keeps legacy single-source presets untouched).
        creality_falcon_t1c_preset(SelectableSource {
            id: "creality_falcon_t1c",
            name: "Creality Falcon T1C (Dual-Source)",
            advisory: "120 x 120 mm, front-left origin, S1000, 115200 baud. Unified dual-source profile: each layer selects 450 nm blue (M500 D12) or 1030 nm infrared (M500 D11) after M5. Framing uses the visible 450 nm blue source by default. The infrared beam is invisible and laser selection has not been confirmed on a machine: wear eye protection rated for both 450 nm and 1030 nm. Focus with the machine's own controls before a job. Homing and automatic air assist are off.",
            job_header_gcode: "",
        }),
        // Experimental, one preset per laser source.
        creality_falcon_t1c_preset(SelectableSource {
            id: "creality_falcon_t1c_450nm",
            name: "Creality Falcon T1C - 450 nm",
            advisory: "120 x 120 mm, front-left origin, S1000, 115200 baud. Every job first sends M500 D12 to select the 450 nm blue laser. The laser selection has not been confirmed on a machine: wear eye protection rated for both 450 nm and 1030 nm. Focus with the machine's own controls before a job. Homing and automatic air assist are off. Accessories need separate setup.",
            job_header_gcode: FALCON_T1C_BLUE_HEADER,
        }),
        creality_falcon_t1c_preset(SelectableSource {
            id: "creality_falcon_t1c_1030nm",
            name: "Creality Falcon T1C - 1030 nm",
            advisory: "120 x 120 mm, front-left origin, S1000, 115200 baud. Every job first sends M500 D11 to select the 1030 nm infrared laser. The infrared beam is invisible. The laser selection has not been confirmed on a machine: wear eye protection rated for both 450 nm and 1030 nm. Focus with the machine's own controls before a job. Homing and automatic air assist are off. Accessories need separate setup.",
            job_header_gcode: FALCON_T1C_INFRARED_HEADER,
        }),
        // Unified dual-source preset (Experimental; keeps legacy single-source presets untouched).
        wecreat_lumos_preset(SelectableSource {
            id: "wecreat_lumos",
            name: "WeCreat Lumos (455 nm Blue + 1064 nm IR)",
            advisory: "116 x 116 mm, rear-left origin, S1000, 1000000 baud. Unified dual-source profile (Experimental): every job sends the manufacturer's start commands (M15S1, M16, M57A130B120, M107X-60Y-60, M19S0), then each layer selects 455 nm blue (M18S1) or 1064 nm infrared (M18S0) after M5. Framing uses the visible 455 nm blue source by default. The infrared beam is invisible and laser selection has not been confirmed on a machine: wear eye protection rated for both 455 nm and 1064 nm. Jobs are sent one line at a time, and Lumos firmware may report Idle while motion is still finishing. Homing and automatic air assist are off. Accessories need separate setup.",
            job_header_gcode: WECREAT_LUMOS_COMMON_HEADER,
        }),
        wecreat_lumos_preset(SelectableSource {
            id: "wecreat_lumos_455nm",
            name: "WeCreat Lumos - 455 nm",
            advisory: "116 x 116 mm, rear-left origin, S1000, 1000000 baud. Every job first sends the manufacturer's start commands and then M18S1 to select the 455 nm blue laser. The laser selection has not been confirmed on a machine: wear eye protection rated for both 455 nm and 1064 nm. Jobs are sent one line at a time. Homing and automatic air assist are off. Accessories need separate setup.",
            job_header_gcode: WECREAT_LUMOS_BLUE_HEADER,
        }),
        wecreat_lumos_preset(SelectableSource {
            id: "wecreat_lumos_1064nm",
            name: "WeCreat Lumos - 1064 nm",
            advisory: "116 x 116 mm, rear-left origin, S1000, 1000000 baud. Every job first sends the manufacturer's start commands and then M18S0 to select the 1064 nm infrared laser. The infrared beam is invisible. The laser selection has not been confirmed on a machine: wear eye protection rated for both 455 nm and 1064 nm. Jobs are sent one line at a time. Homing and automatic air assist are off. Accessories need separate setup.",
            job_header_gcode: WECREAT_LUMOS_INFRARED_HEADER,
        }),
        StaticProfilePreset {
            max_speed_mm_min: 600_000.0,
            ..wecreat_lumos_preset(SelectableSource {
                id: "wecreat_lumos_flex",
                name: "WeCreat Lumos Flex (455 nm Blue + 1064 nm Fiber)",
                advisory: "116 x 116 mm, rear-left origin, S1000, 1000000 baud. Unified dual-source profile (Experimental): every job sends the manufacturer's start commands, then each layer selects 455 nm blue (M18S1) or 1064 nm infrared (M18S0) after M5. Framing uses the visible 455 nm blue source by default. The infrared beam is invisible and laser selection has not been confirmed on a machine: wear eye protection rated for both 455 nm and 1064 nm. Jobs are sent one line at a time, and Lumos firmware may report Idle while motion is still finishing. Homing and automatic air assist are off. Accessories need separate setup.",
                job_header_gcode: WECREAT_LUMOS_FLEX_HEADER,
            })
        },
        StaticProfilePreset {
            max_speed_mm_min: 900_000.0,
            version: 2,
            description: "Experimental USB. Beta Wi-Fi job transfer with physical start. Wi-Fi framing and controls are Experimental. Physical testing pending.",
            guidance_key: None,
            ..wecreat_lumos_preset(SelectableSource {
                id: "wecreat_lumos_fiber_50w",
                name: "WeCreat Lumos Fiber 50W",
                advisory: "Verify the 50 W fiber head. The 1064 nm beam is invisible. Wear rated eye protection. Check the 116 × 116 mm field and rear-left zero. Use the Lumos Wi-Fi panel while disconnected for file transfer. USB uses 1000000 baud, S1000 and one line at a time. Homing and automatic air assist are off.",
                job_header_gcode: WECREAT_LUMOS_FIBER_HEADER,
            })
        },
        wecreat_vision_preset(usb_flatbed!(
            "wecreat_vision",
            "WeCreat Vision (20W / 40W)",
            420,
            290,
            36000,
            rear_left_lid
        )),
        StaticProfilePreset {
            description: "Experimental. Documentation-based GRBL 1.1 USB preset. Physical testing pending.",
            guidance_key: Some("wecreat_vision_pro"),
            version: 2,
            ..wecreat_vision_preset(usb_flatbed!(
                "wecreat_vision_pro",
                "WeCreat Vision Pro 45W",
                500,
                320,
                36000,
                rear_left_lid
            ))
        },
        wecreat_vision_preset(usb_flatbed!(
            "wecreat_vista",
            "WeCreat Vista (10W / 20W)",
            415,
            295,
            36000,
            rear_left_lid
        )),
        xtool_f1_preset(
            SelectableSource {
                id: "xtool_f1_455nm",
                name: "xTool F1 - 455 nm (legacy USB, port 8780)",
                advisory: "115 x 115 mm, rear-left origin, S1000. Connect with the USB cable. The machine appears as a network device at 201.234.3.1, port 8780. Machines with newer firmware refuse this connection. Every job first sends M114S1 to select the 455 nm blue laser. The laser selection has not been confirmed on a machine: wear eye protection rated for both 455 nm and 1064 nm. Focus with the machine's own controls before a job. Homing and automatic air assist are off. Accessories need separate setup.",
                job_header_gcode: XTOOL_F1_BLUE_HEADER,
            },
            115.0,
            240_000.0,
        ),
        xtool_f1_preset(
            SelectableSource {
                id: "xtool_f1_1064nm",
                name: "xTool F1 - 1064 nm (legacy USB, port 8780)",
                advisory: "115 x 115 mm, rear-left origin, S1000. Connect with the USB cable. The machine appears as a network device at 201.234.3.1, port 8780. Machines with newer firmware refuse this connection. Every job first sends M114S2 to select the 1064 nm infrared laser. The infrared beam is invisible. The laser selection has not been confirmed on a machine: wear eye protection rated for both 455 nm and 1064 nm. Focus with the machine's own controls before a job. Homing and automatic air assist are off. Accessories need separate setup.",
                job_header_gcode: XTOOL_F1_INFRARED_HEADER,
            },
            115.0,
            240_000.0,
        ),
        xtool_f1_preset(
            SelectableSource {
                id: "xtool_f1_ultra_455nm",
                name: "xTool F1 Ultra - 455 nm (legacy USB, port 8780)",
                advisory: "220 x 220 mm, rear-left origin, S1000. Connect with the USB cable. The machine appears as a network device at 201.234.3.1, port 8780. Machines with newer firmware refuse this connection. Every job first sends the manufacturer's start commands and then G21 to select the 455 nm blue laser. The laser selection has not been confirmed on a machine: wear eye protection rated for both 455 nm and 1064 nm. Focus with the machine's own controls before a job. Homing and automatic air assist are off. Accessories need separate setup.",
                job_header_gcode: XTOOL_F1_ULTRA_BLUE_HEADER,
            },
            220.0,
            600_000.0,
        ),
        xtool_f1_preset(
            SelectableSource {
                id: "xtool_f1_ultra_1064nm",
                name: "xTool F1 Ultra - 1064 nm (legacy USB, port 8780)",
                advisory: "220 x 220 mm, rear-left origin, S1000. Connect with the USB cable. The machine appears as a network device at 201.234.3.1, port 8780. Machines with newer firmware refuse this connection. Every job first sends the manufacturer's start commands and then G22 to select the 1064 nm infrared laser. The infrared beam is invisible. The laser selection has not been confirmed on a machine: wear eye protection rated for both 455 nm and 1064 nm. Focus with the machine's own controls before a job. Homing and automatic air assist are off. Accessories need separate setup.",
                job_header_gcode: XTOOL_F1_ULTRA_INFRARED_HEADER,
            },
            220.0,
            600_000.0,
        ),
        // Stock TT-5.5S is an 8-bit USB machine, not the Wi-Fi TTS-55.
        // Sources and scope: docs/machines/twotrees-tt-5-5s.md.
        StaticProfilePreset {
            id: "twotrees_tt_5_5s",
            version: 1,
            name: "Two Trees TT-5.5S",
            description: "Documentation-based USB preset for stock hardware. Check travel and S-value max. Physical testing pending.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            max_speed_mm_min: 3000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: true,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: None,
        },
        // Sources and stock hardware scope: docs/machines/sculpfun-s30-pro-10w.md.
        StaticProfilePreset {
            id: "sculpfun_s30_pro_10w",
            version: 1,
            name: "Sculpfun S30 Pro 10W",
            description: "Documentation-based preset for the Sculpfun S30 Pro 10W with GRBL 1.1f or newer. Hardware testing is pending.",
            guidance_key: None,
            advisory_text: Some(
                "380 x 385 mm workspace, S1000, M8/M9 air assist. Check travel and S-value max against your machine. Enable homing only after installing the supplied switches and configuring firmware. Extension frames need separate dimensions.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115200,
            bed_width_mm: 380.0,
            bed_height_mm: 385.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        StaticProfilePreset {
            id: "sculpfun_s30_pro_max_20w",
            version: 1,
            name: "Sculpfun S30 Pro Max 20W",
            description: "Sculpfun S30 Pro Max 20W diode GRBL profile with M8 air assist.",
            guidance_key: None,
            advisory_text: Some(
                "Sculpfun S30 air assist uses M8. If M8 causes the controller to reset or disconnect, plug the laser directly into a wall outlet and avoid weak power strips or UPS units.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115200,
            bed_width_mm: 370.0,
            bed_height_mm: 360.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: true,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "M8",
            air_assist_off_gcode: "M9",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // Sources, conflicting travel specifications, and test scope:
        // docs/machines/sculpfun-s9.md. Keep upgrades separate from stock defaults.
        StaticProfilePreset {
            id: "sculpfun_s9",
            version: 1,
            name: "Sculpfun S9 (5.5W)",
            description: "Documentation-based preset for the original Sculpfun S9 with GRBL 1.1f or newer. Hardware testing is pending.",
            guidance_key: None,
            advisory_text: Some(
                "Uses a conservative 410 x 415 mm workspace. Check travel and S-value max against your machine. Homing and automatic air assist are off; enable them only for configured upgrades. Use Current Position or User Origin on a machine without homing switches.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115200,
            bed_width_mm: 410.0,
            bed_height_mm: 415.0,
            max_speed_mm_min: 3000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        // Scope and settings: docs/machines/blazex-usb-presets.md.
        usb_flatbed!("blazex_m3_3w", "BlazeX M3 (3W)", 200, 150, 7000),
        usb_flatbed!("blazex_m3_5w", "BlazeX M3 (5W)", 200, 150, 7000),
        usb_flatbed!("blazex_m3_1w_ir", "BlazeX M3 (1W IR)", 200, 150, 7000),
        usb_flatbed!("blazex_m3_pro_5w", "BlazeX M3 Pro (5W)", 200, 150, 7000),
        usb_flatbed!("blazex_m3_pro_10w", "BlazeX M3 Pro (10W)", 200, 150, 7000),
        usb_flatbed!(
            "blazex_m3_pro_1w_ir",
            "BlazeX M3 Pro (1W IR)",
            200,
            150,
            7000
        ),
        usb_flatbed!("blazex_m2_pro_5w", "BlazeX M2 Pro (5W)", 300, 300, 6000),
        usb_flatbed!("blazex_m2_pro_10w", "BlazeX M2 Pro (10W)", 300, 300, 6000),
        usb_flatbed!("blazex_m2_pro_20w", "BlazeX M2 Pro (20W)", 300, 300, 6000),
        usb_flatbed!(
            "blazex_m2_pro_1w_ir",
            "BlazeX M2 Pro (1W IR)",
            300,
            300,
            6000
        ),
        // Manufacturer manual and owner configuration: docs/machines/blazex-m3.md.
        StaticProfilePreset {
            id: "blazex_m3_10w",
            version: 1,
            name: "BlazeX M3 (10W)",
            description: "BlazeX M3 10W GRBL preset based on manufacturer documentation and an owner configuration.",
            guidance_key: None,
            advisory_text: Some(
                "200 x 150 mm workspace, S1000. Connect by USB at 115200 baud or Network on port 8080. Use Home after connecting, or enable Home on connect in Device Settings. Configure controller homing in the GRBL tab if disabled. The Z socket is for a rotary accessory.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115200,
            bed_width_mm: 200.0,
            bed_height_mm: 150.0,
            max_speed_mm_min: 7000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: true,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_5w_10w_wifi",
            version: 1,
            name: "xTool D1 5W / 10W (Wi-Fi)",
            description: "Native Wi-Fi profile for stock xTool D1 blue-diode modules. Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Network, port 8080; status also needs port 8081. Use Current Position at the laser spot or enable Laser Pointer Offset for the red crosshair (-16 mm X for 5W/10W/20W, -21 mm Y for Pro 40W). Frame and Start each upload a file, then wait for the physical button. Complete a laser-off Frame before Start. For USB, use the separate USB preset. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 432.0,
            bed_height_mm: 406.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_pro_5w_10w_wifi",
            version: 1,
            name: "xTool D1 Pro 5W / 10W (Wi-Fi)",
            description: "Native Wi-Fi profile for stock xTool D1 blue-diode modules. Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Network, port 8080; status also needs port 8081. Use Current Position at the laser spot or enable Laser Pointer Offset for the red crosshair (-16 mm X for 5W/10W/20W, -21 mm Y for Pro 40W). Frame and Start each upload a file, then wait for the physical button. Complete a laser-off Frame before Start. For USB, use the separate USB preset. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 430.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_pro_20w_wifi",
            version: 1,
            name: "xTool D1 Pro 20W (Wi-Fi)",
            description: "Native Wi-Fi profile for stock xTool D1 blue-diode modules. Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Network, port 8080; status also needs port 8081. Use Current Position at the laser spot or enable Laser Pointer Offset for the red crosshair (-16 mm X for 5W/10W/20W, -21 mm Y for Pro 40W). Frame and Start each upload a file, then wait for the physical button. Complete a laser-off Frame before Start. For USB, use the separate USB preset. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 430.0,
            bed_height_mm: 390.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_pro_40w_wifi",
            version: 1,
            name: "xTool D1 Pro 40W (Wi-Fi)",
            description: "Native Wi-Fi profile for stock xTool D1 blue-diode modules. Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Network, port 8080; status also needs port 8081. Use Current Position at the laser spot or enable Laser Pointer Offset for the red crosshair (-16 mm X for 5W/10W/20W, -21 mm Y for Pro 40W). Frame and Start each upload a file, then wait for the physical button. Complete a laser-off Frame before Start. For USB, use the separate USB preset. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 430.0,
            bed_height_mm: 348.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_pro_ir_wifi",
            version: 1,
            name: "xTool D1 Pro 1064nm IR (Wi-Fi)",
            description: "Native Wi-Fi profile for the stock xTool D1 Pro 1064 nm infrared module (430 × 400 mm). Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Network, port 8080; status also needs port 8081. The 1064 nm infrared beam is invisible — wear eye protection rated for 1064 nm. Use Current Position with Laser Spot (0, 0); pointer and scanning offsets stay disabled and Constant Power (M3) is enabled by default. Frame and Start each upload a file, then wait for the physical button. Complete a laser-off Frame before Start. For USB, use the separate USB preset. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 430.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: true,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_5w_10w_usb",
            version: 1,
            name: "xTool D1 5W / 10W (USB)",
            description: "Native USB profile for stock xTool D1 blue-diode modules. Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Serial at 230400 baud. Use Current Position at the laser spot or enable Laser Pointer Offset for the red crosshair (-16 mm X for 5W/10W/20W, -21 mm Y for Pro 40W). Frame and Start wait for the physical button before streaming. Resume also uses the physical button. Complete a laser-off Frame before Start. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 432.0,
            bed_height_mm: 406.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_pro_5w_10w_usb",
            version: 1,
            name: "xTool D1 Pro 5W / 10W (USB)",
            description: "Native USB profile for stock xTool D1 blue-diode modules. Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Serial at 230400 baud. Use Current Position at the laser spot or enable Laser Pointer Offset for the red crosshair (-16 mm X for 5W/10W/20W, -21 mm Y for Pro 40W). Frame and Start wait for the physical button before streaming. Resume also uses the physical button. Complete a laser-off Frame before Start. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 430.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_pro_20w_usb",
            version: 1,
            name: "xTool D1 Pro 20W (USB)",
            description: "Native USB profile for stock xTool D1 blue-diode modules. Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Serial at 230400 baud. Use Current Position at the laser spot or enable Laser Pointer Offset for the red crosshair (-16 mm X for 5W/10W/20W, -21 mm Y for Pro 40W). Frame and Start wait for the physical button before streaming. Resume also uses the physical button. Complete a laser-off Frame before Start. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 430.0,
            bed_height_mm: 390.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_pro_40w_usb",
            version: 1,
            name: "xTool D1 Pro 40W (USB)",
            description: "Native USB profile for stock xTool D1 blue-diode modules. Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Serial at 230400 baud. Use Current Position at the laser spot or enable Laser Pointer Offset for the red crosshair (-16 mm X for 5W/10W/20W, -21 mm Y for Pro 40W). Frame and Start wait for the physical button before streaming. Resume also uses the physical button. Complete a laser-off Frame before Start. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 430.0,
            bed_height_mm: 348.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_d1_pro_ir_usb",
            version: 1,
            name: "xTool D1 Pro 1064nm IR (USB)",
            description: "Native USB profile for the stock xTool D1 Pro 1064 nm infrared module (430 × 400 mm). Physical validation pending.",
            guidance_key: None,
            advisory_text: Some(
                "Select xTool D1 / D1 Pro under Serial at 230400 baud. The 1064 nm infrared beam is invisible — wear eye protection rated for 1064 nm. Use Current Position with Laser Spot (0, 0); pointer and scanning offsets stay disabled and Constant Power (M3) is enabled by default. Frame and Start wait for the physical button before streaming. Resume also uses the physical button. Complete a laser-off Frame before Start. Rotary and extension frames are not supported.",
            ),
            firmware_type: "xtool_d1",
            default_baud_rate: 230400,
            bed_width_mm: 430.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 6000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: true,
            emit_s_every_g1: true,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        // Scope and sources: docs/machines/xtool-s1.md. GRBL USB presets for
        // the stock xTool S1 blue-diode (10W / 20W / 40W) and 2W 1064 nm IR
        // modules; the infrared one is Experimental. Uses synchronous
        // one-line-at-a-time streaming.
        // Max speed reflects the manufacturer's 600 mm/s (36000 mm/min) rating
        // as an upper limit only.
        StaticProfilePreset {
            id: "xtool_s1_10w",
            version: 2,
            name: "xTool S1 (10W, USB)",
            description: "GRBL USB profile for the stock xTool S1 10W blue-diode module (498 × 319 mm). Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical testing is pending; try a low-power test first. 498 × 319 mm, rear-left origin, S1000, USB 115200 baud. Jobs are sent one line at a time (synchronous mode). Verify $30 and laser mode ($32=1) if your firmware responds to settings queries. Homing, automatic air assist, Wi-Fi, rotary and conveyor are not configured.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 498.0,
            bed_height_mm: 319.0,
            max_speed_mm_min: 36_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: beambench_core::machine_profile::XTOOL_S1_START_HEADER,
            job_footer_gcode: "",
            transfer_mode: TransferMode::Synchronous,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_s1_20w",
            version: 2,
            name: "xTool S1 (20W, USB)",
            description: "GRBL USB profile for the stock xTool S1 20W blue-diode module (498 × 319 mm). Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical testing is pending; try a low-power test first. 498 × 319 mm, rear-left origin, S1000, USB 115200 baud. Jobs are sent one line at a time (synchronous mode). Verify $30 and laser mode ($32=1) if your firmware responds to settings queries. Homing, automatic air assist, Wi-Fi, rotary and conveyor are not configured.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 498.0,
            bed_height_mm: 319.0,
            max_speed_mm_min: 36_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: beambench_core::machine_profile::XTOOL_S1_START_HEADER,
            job_footer_gcode: "",
            transfer_mode: TransferMode::Synchronous,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_s1_40w",
            version: 2,
            name: "xTool S1 (40W, USB)",
            description: "GRBL USB profile for the stock xTool S1 40W blue-diode module (498 × 319 mm). Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical testing is pending; try a low-power test first. 498 × 319 mm, rear-left origin, S1000, USB 115200 baud. Jobs are sent one line at a time (synchronous mode). Verify $30 and laser mode ($32=1) if your firmware responds to settings queries. Homing, automatic air assist, Wi-Fi, rotary and conveyor are not configured.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 498.0,
            bed_height_mm: 319.0,
            max_speed_mm_min: 36_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: beambench_core::machine_profile::XTOOL_S1_START_HEADER,
            job_footer_gcode: "",
            transfer_mode: TransferMode::Synchronous,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_s1_2w_ir",
            version: 1,
            name: "xTool S1 (2W 1064nm IR, USB)",
            description: "Experimental GRBL USB profile for the xTool S1 2W 1064 nm infrared module (470 × 305 mm). Physical testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Experimental: USB support is experimental and physical testing is pending; try a low-power test first. The 1064 nm infrared beam is invisible — wear eye protection rated for 1064 nm. 470 × 305 mm, rear-left origin, S1000, USB 115200 baud, Constant Power (M3). Jobs are sent one line at a time (synchronous mode). Verify $30 and laser mode ($32=1) if your firmware responds to settings queries. If your firmware requires explicit job-mode startup commands, you can optionally test the documented S1 startup header ($L, M109 S1, M96 S0, M110 X1Y1Z1, M7 S1) in Custom G-code Header — left blank by default until confirmed on physical hardware. Homing, automatic air assist, Wi-Fi, rotary and conveyor are not configured.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115_200,
            bed_width_mm: 470.0,
            bed_height_mm: 305.0,
            max_speed_mm_min: 36_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: true,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Synchronous,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_m1_original",
            version: 1,
            name: "xTool M1 (Original)",
            description: "Original xTool M1 HTTP profile for the 385 × 300 mm workspace.",
            guidance_key: None,
            advisory_text: Some(
                "Connect through Network on port 8080. Set Material Thickness before each job. Beam Bench uploads the job, then the M1 waits for its physical start button.",
            ),
            firmware_type: "xtool_m1",
            default_baud_rate: 115200,
            bed_width_mm: 385.0,
            bed_height_mm: 300.0,
            max_speed_mm_min: 9600.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: true,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_v2_f1",
            version: 1,
            name: "xTool F1 (V2, current firmware)",
            description: "xTool V2 TLS-WebSocket profile (115 × 115 mm). Physical Beam Bench testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical Beam Bench testing pending. Connect over Network (USB-NIC 201.234.3.1 or LAN IP, port 28900) and pair with the physical button. Rotary and untested galvo Z-stepping are disabled.",
            ),
            firmware_type: "xtool_v2",
            default_baud_rate: 115200,
            bed_width_mm: 115.0,
            bed_height_mm: 115.0,
            max_speed_mm_min: 240_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_v2_f1_ultra",
            version: 1,
            name: "xTool F1 Ultra (V2, current firmware)",
            description: "xTool V2 TLS-WebSocket profile (220 × 220 mm). Physical Beam Bench testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical Beam Bench testing pending. Connect over Network (USB-NIC 201.234.3.1 or LAN IP, port 28900) and pair with the physical button. Rotary and untested galvo Z-stepping are disabled.",
            ),
            firmware_type: "xtool_v2",
            default_baud_rate: 115200,
            bed_width_mm: 220.0,
            bed_height_mm: 220.0,
            max_speed_mm_min: 600_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_v2_f2_ultra",
            version: 1,
            name: "xTool F2 Ultra (MOPA + Diode)",
            description: "xTool V2 TLS-WebSocket profile (220 × 220 mm). Physical Beam Bench testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical Beam Bench testing pending. Connect over Network (USB-NIC 201.234.3.1 or LAN IP, port 28900) and pair with the physical button. Rotary and untested F2U Z-stepping are disabled.",
            ),
            firmware_type: "xtool_v2",
            default_baud_rate: 115200,
            bed_width_mm: 220.0,
            bed_height_mm: 220.0,
            max_speed_mm_min: 900_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_v2_f2_ultra_uv",
            version: 1,
            name: "xTool F2 Ultra UV",
            description: "xTool V2 TLS-WebSocket UV galvo profile (200 × 200 mm). Physical Beam Bench testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical Beam Bench testing pending. Connect over Network (USB-NIC 201.234.3.1 or LAN IP, port 28900). Physical framing, rotary and galvo Z-stepping are disabled. Use the on-screen preview for placement.",
            ),
            firmware_type: "xtool_v2",
            default_baud_rate: 115200,
            bed_width_mm: 200.0,
            bed_height_mm: 200.0,
            max_speed_mm_min: 900_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_v2_p2",
            version: 1,
            name: "xTool P2",
            description: "xTool V2 TLS-WebSocket CO2 profile (600 × 305 mm). Physical Beam Bench testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical Beam Bench testing pending. Connect over Network (USB-NIC 201.234.3.1 or LAN IP, port 28900) and pair with the physical button. Close the lid before starting jobs. Rotary is disabled.",
            ),
            firmware_type: "xtool_v2",
            default_baud_rate: 115200,
            bed_width_mm: 600.0,
            bed_height_mm: 305.0,
            max_speed_mm_min: 36_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_v2_p2s",
            version: 1,
            name: "xTool P2S",
            description: "xTool V2 TLS-WebSocket CO2 profile (600 × 305 mm). Physical Beam Bench testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical Beam Bench testing pending. Connect over Network (USB-NIC 201.234.3.1 or LAN IP, port 28900) and pair with the physical button. Close the lid before starting jobs. Rotary is disabled.",
            ),
            firmware_type: "xtool_v2",
            default_baud_rate: 115200,
            bed_width_mm: 600.0,
            bed_height_mm: 305.0,
            max_speed_mm_min: 36_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_v2_p3",
            version: 1,
            name: "xTool P3",
            description: "xTool V2 TLS-WebSocket CO2 profile (915 × 458 mm). Physical Beam Bench testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical Beam Bench testing pending. Connect over Network (USB-NIC 201.234.3.1 or LAN IP, port 28900) and pair with the physical button. Measure thickness before jobs. Rotary is disabled.",
            ),
            firmware_type: "xtool_v2",
            default_baud_rate: 115200,
            bed_width_mm: 915.0,
            bed_height_mm: 458.0,
            max_speed_mm_min: 72_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "xtool_v2_x1",
            version: 1,
            name: "xTool X1",
            description: "xTool V2 TLS-WebSocket CO2 profile (615 × 320 mm). Physical Beam Bench testing pending.",
            guidance_key: None,
            advisory_text: Some(
                "Physical Beam Bench testing pending. Connect over Network (USB-NIC 201.234.3.1 or LAN IP, port 28900) and pair with the physical button. Measure thickness before jobs. Rotary is disabled.",
            ),
            firmware_type: "xtool_v2",
            default_baud_rate: 115200,
            bed_width_mm: 615.0,
            bed_height_mm: 320.0,
            max_speed_mm_min: 36_000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lx1",
            version: 1,
            name: "LaserPecker LX1",
            description: "Official-profile GRBL defaults for the LaserPecker LX1.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 400.0,
            bed_height_mm: 420.0,
            max_speed_mm_min: 12000.0,
            max_power_percent: 100.0,
            s_value_max: 255,
            homing_enabled: true,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lx1_max",
            version: 1,
            name: "LaserPecker LX1 Max",
            description: "Official-profile GRBL defaults for the extended LaserPecker LX1 Max.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 400.0,
            bed_height_mm: 800.0,
            max_speed_mm_min: 12000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: true,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lx2",
            version: 1,
            name: "LaserPecker LX2",
            description: "Official-profile GRBL/TCP defaults for the LaserPecker LX2.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 115200,
            bed_width_mm: 500.0,
            bed_height_mm: 305.0,
            max_speed_mm_min: 36000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: true,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "START_PRINT",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        // Accessory mode and sources: docs/machines/laserpecker-slide.md.
        laserpecker_slide_preset(
            "laserpecker_lp2_plus_slide",
            "LaserPecker LP2 Plus (Slide Extension)",
            "M3031",
        ),
        laserpecker_slide_preset(
            "laserpecker_lp4_slide_450nm",
            "LaserPecker LP4 - 450 nm (Slide Extension)",
            "M3031\nM3010",
        ),
        laserpecker_slide_preset(
            "laserpecker_lp4_slide_1064nm",
            "LaserPecker LP4 - 1064 nm (Slide Extension)",
            "M3031\nM3011",
        ),
        laserpecker_slide_preset(
            "laserpecker_lp5_slide_450nm",
            "LaserPecker LP5 - 450 nm (Slide Extension)",
            "M3031\nM3010",
        ),
        laserpecker_slide_preset(
            "laserpecker_lp5_slide_1064nm",
            "LaserPecker LP5 - 1064 nm (Slide Extension)",
            "M3031\nM3011",
        ),
        StaticProfilePreset {
            id: "laserpecker_lp2_plus",
            version: 1,
            name: "LaserPecker LP2 Plus",
            description: "Official-profile GRBL defaults for LaserPecker LP2 Plus regular mode.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 100.0,
            bed_height_mm: 100.0,
            max_speed_mm_min: 24000.0,
            max_power_percent: 100.0,
            s_value_max: 255,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "M3030",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lp4",
            version: 1,
            name: "LaserPecker LP4 / LP4 Safeguard (Dual-Source)",
            description: "Official-profile GRBL defaults for LP4 regular mode with selectable 450 nm diode and 1064 nm infrared sources.",
            guidance_key: None,
            advisory_text: Some(
                "160 x 120 mm, rear-left origin, S255, 460800 baud. Unified dual-source profile: each job selects regular mode (M3030), then each layer selects 450 nm blue (M3010) or 1064 nm infrared (M3011) after M5. Framing uses the visible 450 nm blue source by default. The infrared beam is invisible: wear eye protection rated for both 450 nm and 1064 nm.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 160.0,
            bed_height_mm: 120.0,
            max_speed_mm_min: 50000.0,
            max_power_percent: 100.0,
            s_value_max: 255,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "M3030",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lp4_450nm",
            version: 1,
            name: "LaserPecker LP4 / LP4 Safeguard - 450 nm",
            description: "Official-profile GRBL defaults for LP4 regular mode with the blue diode laser.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 160.0,
            bed_height_mm: 120.0,
            max_speed_mm_min: 50000.0,
            max_power_percent: 100.0,
            s_value_max: 255,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "M3030\nM3010",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lp4_1064nm",
            version: 1,
            name: "LaserPecker LP4 / LP4 Safeguard - 1064 nm",
            description: "Official-profile GRBL defaults for LP4 regular mode with the infrared laser.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 160.0,
            bed_height_mm: 120.0,
            max_speed_mm_min: 50000.0,
            max_power_percent: 100.0,
            s_value_max: 255,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "M3030\nM3011",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lp5",
            version: 1,
            name: "LaserPecker LP5 (Dual-Source)",
            description: "Official-profile GRBL defaults for LP5 regular mode with selectable 450 nm diode and 1064 nm infrared sources.",
            guidance_key: None,
            advisory_text: Some(
                "120 x 160 mm, rear-left origin, S255, 460800 baud. Unified dual-source profile: each job selects regular mode (M3030), then each layer selects 450 nm blue (M3010) or 1064 nm infrared (M3011) after M5. Framing uses the visible 450 nm blue source by default. The infrared beam is invisible: wear eye protection rated for both 450 nm and 1064 nm.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 120.0,
            bed_height_mm: 160.0,
            max_speed_mm_min: 600000.0,
            max_power_percent: 100.0,
            s_value_max: 255,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "M3030",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lp5_450nm",
            version: 1,
            name: "LaserPecker LP5 - 450 nm",
            description: "Official-profile GRBL defaults for LP5 regular mode with the blue diode laser.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 120.0,
            bed_height_mm: 160.0,
            max_speed_mm_min: 600000.0,
            max_power_percent: 100.0,
            s_value_max: 255,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "M3030\nM3010",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "laserpecker_lp5_1064nm",
            version: 1,
            name: "LaserPecker LP5 - 1064 nm",
            description: "Official-profile GRBL defaults for LP5 regular mode with the fiber laser.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 460800,
            bed_width_mm: 120.0,
            bed_height_mm: 160.0,
            max_speed_mm_min: 600000.0,
            max_power_percent: 100.0,
            s_value_max: 255,
            homing_enabled: false,
            origin: WorkspaceOrigin::TopLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: false,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "M3030\nM3011",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::TopLeft),
        },
        StaticProfilePreset {
            id: "acmer_s2",
            version: 1,
            name: "ACMER S2 (4W / 7W / 12W / 20W)",
            description: "Official ACMER S2 workspace and GRBL defaults.",
            guidance_key: None,
            advisory_text: Some(
                "ACMER specifies a 300 × 300 mm engraving area. Beam Bench will recheck compatible GRBL controller settings when the machine connects.",
            ),
            firmware_type: "grbl",
            default_baud_rate: 115200,
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            max_speed_mm_min: 10000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "",
            air_assist_off_gcode: "",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: Some(WorkspaceOrigin::BottomLeft),
        },
        StaticProfilePreset {
            id: "generic_grbl_diode",
            version: 1,
            name: "Generic GRBL Diode",
            description: "Current-compatible generic GRBL diode defaults.",
            guidance_key: None,
            advisory_text: None,
            firmware_type: "grbl",
            default_baud_rate: 115200,
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 3000.0,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            origin: WorkspaceOrigin::BottomLeft,
            use_constant_power: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "M7",
            air_assist_off_gcode: "M9",
            air_assist_on_delay_ms: 0,
            job_header_gcode: "",
            job_footer_gcode: "",
            transfer_mode: TransferMode::Buffered,
            preferred_default_origin: None,
        },
        aliencell_wifi(
            "aliencell_x1_wifi",
            "Aliencell X1 20W / 40W (Wi-Fi, slats or honeycomb)",
            610.,
            465.,
            "Beta. X1 Wi-Fi job transfer and framing. Physical testing pending.",
        ),
        aliencell_wifi(
            "aliencell_x1_lite_wifi",
            "Aliencell X1 Lite 20W / 40W (Wi-Fi, slats or honeycomb)",
            610.,
            465.,
            "Beta. X1-compatible Wi-Fi job transfer and framing. Physical testing pending.",
        ),
        aliencell_wifi(
            "aliencell_e1_wifi",
            "Aliencell E1 10W / 20W (Wi-Fi)",
            305.,
            305.,
            "Experimental. E1 blue diode only. Check the connection and frame separately. X1-format job acceptance is unconfirmed. Do not use with the IR module.",
        ),
        aliencell_legacy(
            "aliencell_x1_usb",
            "Aliencell X1 20W / 40W (legacy USB)",
            610.,
            465.,
        ),
        aliencell_legacy(
            "aliencell_x1_60w_usb",
            "Aliencell X1 60W (legacy USB)",
            595.,
            455.,
        ),
        aliencell_usb(
            "aliencell_x1_20_40w_usb_1074",
            "Aliencell X1 20W / 40W (USB 1.0.74+)",
            593.,
            465.,
            false,
        ),
        aliencell_usb(
            "aliencell_x1_60w_usb_1074",
            "Aliencell X1 60W (USB 1.0.74+)",
            581.,
            455.,
            false,
        ),
        aliencell_usb(
            "aliencell_x1_lite_usb",
            "Aliencell X1 Lite 20W / 40W (USB)",
            593.,
            465.,
            true,
        ),
        aliencell_usb(
            "aliencell_x1_lite_60w_usb",
            "Aliencell X1 Lite 60W (USB)",
            581.,
            455.,
            true,
        ),
        StaticProfilePreset {
            version: 2,
            description: "Experimental E1 USB. A compatible GRBL job protocol is unconfirmed.",
            ..aliencell_defaults(
                "aliencell_e1_usb",
                "Aliencell E1 10W / 20W (USB)",
                305.,
                305.,
                "Blue diode only. Verify GRBL support and rear-left origin before use. No automatic Z or parking commands. Use the manufacturer software for setup and calibration.",
            )
        },
    ]
}

fn parse_declarative_origin(origin: &str) -> Option<WorkspaceOrigin> {
    match origin {
        "bottom_left" | "front_left" => Some(WorkspaceOrigin::BottomLeft),
        "top_left" | "rear_left" => Some(WorkspaceOrigin::TopLeft),
        "top_right" | "rear_right" => Some(WorkspaceOrigin::TopRight),
        _ => None,
    }
}

fn parse_declarative_transfer_mode(mode: Option<&str>) -> Option<TransferMode> {
    match mode {
        None | Some("buffered") => Some(TransferMode::Buffered),
        Some("synchronous") => Some(TransferMode::Synchronous),
        Some(_) => None,
    }
}

fn declarative_profile_to_preset(
    profile: DeclarativeMachineProfile,
) -> Option<MachineProfilePreset> {
    beambench_common::laser_catalog::check_declarative_profile(&profile).ok()?;
    let origin = parse_declarative_origin(&profile.origin)?;
    let preferred_default_origin = match profile.preferred_default_origin.as_deref() {
        Some(raw) => Some(parse_declarative_origin(raw)?),
        None => None,
    };
    let transfer_mode = parse_declarative_transfer_mode(profile.transfer_mode.as_deref())?;
    let description = profile.description.get("en")?.trim().to_string();
    let advisory_text = profile
        .advisory
        .get("en")
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .map(|text| Cow::Owned(text.to_string()));
    // Network and USB-native controllers may specify 0 baud or S-value scale in
    // declarative profiles; normalize to positive nominal defaults for validation.
    let default_baud_rate = if profile.default_baud_rate == 0 {
        115_200
    } else {
        profile.default_baud_rate
    };
    let s_value_max = if profile.s_value_max == 0 {
        1000
    } else {
        profile.s_value_max
    };
    Some(MachineProfilePreset {
        id: Cow::Owned(profile.id),
        version: profile.version,
        name: Cow::Owned(profile.name),
        description: Cow::Owned(description),
        guidance_key: None,
        advisory_text,
        firmware_type: Cow::Owned(profile.controller_family),
        default_baud_rate,
        bed_width_mm: profile.bed_width_mm,
        bed_height_mm: profile.bed_height_mm,
        max_speed_mm_min: profile.max_speed_mm_min,
        max_power_percent: profile.max_power_percent,
        s_value_max,
        homing_enabled: profile.homing_enabled,
        origin,
        use_constant_power: profile.use_constant_power,
        emit_s_every_g1: profile.emit_s_every_g1,
        use_g0_for_overscan: profile.use_g0_for_overscan,
        air_assist_on_gcode: Cow::Owned(profile.gcode.air_assist_on),
        air_assist_off_gcode: Cow::Owned(profile.gcode.air_assist_off),
        air_assist_on_delay_ms: profile.gcode.air_assist_on_delay_ms,
        job_header_gcode: Cow::Owned(profile.gcode.job_header),
        job_footer_gcode: Cow::Owned(profile.gcode.job_footer),
        transfer_mode,
        preferred_default_origin,
        source_capabilities: profile.source_capabilities,
        gcode_sources: Vec::new(),
    })
}

fn merge_profile_presets(
    builtins: Vec<StaticProfilePreset>,
    declarative: Vec<DeclarativeMachineProfile>,
) -> Vec<MachineProfilePreset> {
    let mut seen_ids = HashSet::with_capacity(builtins.len() + declarative.len());
    let mut merged: Vec<MachineProfilePreset> = builtins
        .into_iter()
        .map(MachineProfilePreset::from)
        .collect();
    for preset in &merged {
        seen_ids.insert(preset.id.as_ref().to_string());
    }
    for profile in declarative {
        if seen_ids.contains(&profile.id) {
            continue;
        }
        if let Some(preset) = declarative_profile_to_preset(profile) {
            seen_ids.insert(preset.id.as_ref().to_string());
            merged.push(preset);
        }
    }
    if !seen_ids.contains("commarker_omni_1_70mm")
        && let Some(mut short) = merged
            .iter()
            .find(|p| p.id == "commarker_omni_1" && p.firmware_type == "jcz")
            .cloned()
    {
        short.id = "commarker_omni_1_70mm".into();
        short.name = "ComMarker Omni 1 UV (70 mm lens)".into();
        short.description =
            "Beta. JCZ LMC UV galvo with the 70 mm lens. Physical testing pending.".into();
        short.advisory_text = Some(
            "Import the factory correction file for the installed 70 mm lens. Verify scale and orientation using the manufacturer’s procedure. Avoid physical framing as it may activate the UV beam.".into(),
        );
        short.bed_width_mm = 70.;
        short.bed_height_mm = 70.;
        merged.push(short);
    }
    merged
}

#[cfg(any(test, feature = "test-center"))]
pub(super) fn release_presets() -> Vec<MachineProfilePreset> {
    merge_profile_presets(
        builtin_profile_presets(),
        super::laser_catalog::embedded_catalog().declarative_profiles,
    )
}

/// The BSL lasers of this list whose source takes a pulse signal: UV and CO₂.
fn pulse_bsl_ids(profiles: Vec<DeclarativeMachineProfile>) -> HashSet<String> {
    profiles
        .into_iter()
        .filter(|p| {
            p.controller_family == "bsl"
                && p.source_capabilities
                    .as_ref()
                    .is_some_and(|s| matches!(s.source_kind.as_str(), "uv" | "co2"))
        })
        .map(|p| p.id)
        .collect()
}

/// Keep recognizing a saved UV preset if it leaves the online catalog.
pub(super) fn uv_galvo_preset(id: &str) -> bool {
    fn uv_ids(profiles: Vec<DeclarativeMachineProfile>) -> HashSet<String> {
        profiles
            .into_iter()
            .filter(|p| {
                matches!(p.controller_family.as_str(), "jcz" | "bsl")
                    && p.source_capabilities
                        .as_ref()
                        .is_some_and(|s| s.source_kind == "uv")
            })
            .map(|p| p.id)
            .collect()
    }
    static IDS: std::sync::LazyLock<HashSet<String>> = std::sync::LazyLock::new(|| {
        uv_ids(super::laser_catalog::embedded_catalog().declarative_profiles)
    });
    matches!(id, "commarker_omni_1_70mm" | "xtool_v2_f2_ultra_uv")
        || IDS.contains(id)
        || (crate::persist::laser_catalog_cache_path().is_some_and(|path| path.is_file())
            && uv_ids(super::laser_catalog::catalog_declarative_profiles()).contains(id))
}

/// The bundled models are known even if a newer catalog drops one.
fn bundled_bsl_pulse_preset(id: &str) -> bool {
    static IDS: std::sync::LazyLock<HashSet<String>> = std::sync::LazyLock::new(|| {
        pulse_bsl_ids(super::laser_catalog::embedded_catalog().declarative_profiles)
    });
    IDS.contains(id)
}

/// Whether this preset is a UV or CO₂ laser with a BSL board. Settings read
/// from such a laser can describe its source as a fiber.
pub(crate) fn bsl_pulse_preset(id: &str) -> bool {
    bundled_bsl_pulse_preset(id)
        || (crate::persist::laser_catalog_cache_path().is_some_and(|path| path.is_file())
            && pulse_bsl_ids(super::laser_catalog::catalog_declarative_profiles()).contains(id))
}

/// The source of a UV or CO₂ laser with a BSL board, as its preset describes
/// it, or `None` for any other preset.
pub(super) fn bsl_pulse_source(preset_id: &str) -> Option<beambench_core::galvo::GalvoSource> {
    if !bsl_pulse_preset(preset_id) {
        return None;
    }
    let preset = find_preset_in(profile_presets(), preset_id).ok()?;
    catalog_galvo(&preset)?.sources.into_iter().next()
}

/// Lasers whose preset exchanges the two axes in the machine profile.
fn preset_swaps_axes(id: &str) -> bool {
    matches!(
        id,
        "bwm_60f"
            | "commarker_b4"
            | "commarker_b4_mopa"
            | "commarker_b6"
            | "commarker_b6_mopa"
            | "commarker_omni_1"
            | "commarker_omni_1_70mm"
            | "commarker_omni_x"
            | "commarker_omni_xe"
            | "commarker_omni_xe_150mm"
            | "commarker_titan_1"
            | "monport_gq20"
            | "monport_gq30"
            | "monport_gq50"
            | "sculpfun_v12"
            | "sculpfun_v5"
    )
}

/// How the mirrors of a BSL laser sit, for use until its own settings have
/// been read, and whether its preset already exchanges the axes. A laser's
/// own settings say all of this themselves.
pub(crate) fn standard_mirrors(
    preset_id: &str,
) -> (beambench_galvo::bsl::standard_lens::MirrorLayout, bool) {
    let mut mirrors = beambench_galvo::bsl::standard_lens::MirrorLayout::default();
    match preset_id {
        "commarker_cox"
        | "commarker_omni_x"
        | "commarker_omni_xe"
        | "commarker_omni_xe_150mm"
        | "sculpfun_v12" => {
            mirrors.crossed = true;
        }
        "sculpfun_v5" => {
            mirrors.crossed = true;
            mirrors.scale_percent = 91.0;
        }
        "hansmaker_f1_pro_110mm" | "hansmaker_f1_pro_175mm" => {
            mirrors.crossed = true;
            mirrors.reverse_first = true;
            mirrors.reverse_second = true;
        }
        "sculpfun_g20" | "sculpfun_g60_mopa" => mirrors.reverse_second = true,
        _ => {}
    }
    (mirrors, preset_swaps_axes(preset_id))
}

pub fn profile_presets() -> Vec<MachineProfilePreset> {
    merge_profile_presets(
        builtin_profile_presets(),
        super::laser_catalog::catalog_declarative_profiles(),
    )
}

fn find_preset_in(
    presets: Vec<MachineProfilePreset>,
    preset_id: &str,
) -> ServiceResult<MachineProfilePreset> {
    presets
        .into_iter()
        .find(|preset| preset.id.as_ref() == preset_id)
        .ok_or_else(|| ServiceError::not_found("Preset not found"))
}

#[cfg(test)]
fn find_preset(preset_id: &str) -> ServiceResult<MachineProfilePreset> {
    find_preset_in(profile_presets(), preset_id)
}

fn push_diff<T: Serialize + PartialEq>(
    diff: &mut Vec<ProfileFieldDiff>,
    field: &'static str,
    old: &T,
    new: &T,
) {
    if old != new {
        diff.push(ProfileFieldDiff {
            field,
            old: serde_json::to_value(old).unwrap_or(serde_json::Value::Null),
            new: serde_json::to_value(new).unwrap_or(serde_json::Value::Null),
        });
    }
}

fn is_stock_k1(preset: &MachineProfilePreset) -> bool {
    preset.firmware_type == "grbl"
        && (preset.id.starts_with("lasertree_k1_mini_")
            || preset.id.starts_with("lasertree_k1_pro_"))
}

fn is_stock_snapmaker(preset: &MachineProfilePreset) -> bool {
    preset.firmware_type == "snapmaker" && preset.id.starts_with("snapmaker_2_")
}

pub(super) fn is_aliencell_usb(profile: &MachineProfile) -> bool {
    profile.preset_id.as_deref().is_some_and(aliencell_usb_id)
        || profile
            .job_header_gcode
            .lines()
            .chain(profile.job_footer_gcode.lines())
            .any(|line| {
                matches!(
                    line.trim(),
                    "JOB_START"
                        | "SET_PIN PIN=cross_laser VALUE=0"
                        | "SET_PIN PIN=cross_laser VALUE=1"
                )
            })
        || profile
            .job_footer_gcode
            .trim()
            .lines()
            .map(str::trim)
            .eq(["G90", "G28 Z0", "G0 Z1", "G28", "M84"])
}

pub(super) fn aliencell_usb_id(id: &str) -> bool {
    matches!(
        id,
        "aliencell_x1_usb"
            | "aliencell_x1_60w_usb"
            | "aliencell_x1_lite_usb"
            | "aliencell_e1_usb"
            | "aliencell_x1_20_40w_usb_1074"
            | "aliencell_x1_60w_usb_1074"
            | "aliencell_x1_lite_60w_usb"
    )
}

fn safe_frame_defaults(preset: &MachineProfilePreset) -> bool {
    aliencell_usb_id(&preset.id)
        || matches!(
            preset.id.as_ref(),
            "nortd_lasersaur_grbl"
                | "loklik_iengrave_10w"
                | "monport_mega"
                | "monport_mega_s"
                | "monport_mega_lite"
                | "flux_beambox"
                | "flux_beambox_pro"
                | "flux_beamo"
                | "flux_hexa"
                | "flux_beambox_ii"
                | "mks_ls_esp32_pro_v22"
                | "wecreat_vision_pro"
                | "creality_cr_laser_falcon_5w"
                | "creality_cr_laser_falcon_7_5w"
                | "creality_cr_laser_falcon_10w"
                | "wecreat_lumos_fiber_50w"
                | "wecreat_lumos_diode_10w"
        )
}

fn resets_accessories(preset: &MachineProfilePreset) -> bool {
    matches!(
        preset.firmware_type.as_ref(),
        "xtool_d1" | "xtool_v2" | "lihuiyu" | "smoothieware" | "laser_pecker" | "aliencell_wifi"
    ) || safe_frame_defaults(preset)
        || matches!(
            preset.id.as_ref(),
            "monport_reno45_pro" | "monport_reno65_pro"
        )
        || is_stock_k1(preset)
        || is_stock_snapmaker(preset)
}

/// Catalog limits are independent of machine-specific calibration and wiring.
fn catalog_galvo(
    preset: &MachineProfilePreset,
) -> Option<beambench_core::galvo::GalvoProfileSettings> {
    use beambench_core::galvo::{GalvoProfileSettings, GalvoSource, GalvoSourceKind};
    if !matches!(preset.firmware_type.as_ref(), "jcz" | "bsl") {
        return None;
    }
    let caps = preset.source_capabilities.as_ref()?;
    let kind = match caps.source_kind.as_str() {
        "mopa" | "fiber" => GalvoSourceKind::Fiber,
        "uv" => GalvoSourceKind::Uv,
        "co2" => GalvoSourceKind::Co2,
        _ => return None,
    };
    let min = caps.frequency_min_khz?;
    let max = caps.frequency_max_khz?;
    if !(min > 0. && min <= max && max.is_finite()) {
        return None;
    }
    let mut source = GalvoSource {
        id: caps.source_kind.clone(),
        name: caps.source_kind.to_uppercase(),
        kind,
        frequency_khz_min: min,
        frequency_khz_max: max,
        default_frequency_khz: 30_f64.clamp(min, max),
        max_power_percent: preset.max_power_percent,
        adjustable_pulse_width: caps.source_kind == "mopa",
        ..Default::default()
    };
    if preset.firmware_type == "bsl" && preset.id != beambench_core::galvo::TWO_SOURCE_BSL_PRESET {
        source.fill_standard_bsl_values();
    }
    Some(GalvoProfileSettings {
        field_width_mm: preset.bed_width_mm,
        field_height_mm: preset.bed_height_mm,
        other_bsl_machine: preset.firmware_type == "bsl",
        relative_lift_blocked: preset.id == beambench_core::galvo::TWO_SOURCE_BSL_PRESET,
        io: if preset.firmware_type == "bsl"
            && preset.id == beambench_core::galvo::TWO_SOURCE_BSL_PRESET
        {
            beambench_core::galvo::GalvoIoConfig::mecpow_x1()
        } else {
            Default::default()
        },
        swap_xy: preset_swaps_axes(&preset.id),
        sources: vec![source],
        ..Default::default()
    })
}

#[cfg(test)]
pub(crate) fn profile_from_preset_for_test(id: &str) -> MachineProfile {
    let presets = release_presets();
    let mut profile = MachineProfile::default();
    apply_preset_fields(&mut profile, presets.iter().find(|p| p.id == id).unwrap());
    profile
}

fn preset_uses_galvo(preset: &MachineProfilePreset) -> bool {
    match preset.firmware_type.as_ref() {
        "jcz" | "bsl" => true,
        "xtool_v2" => preset
            .id
            .strip_prefix("xtool_v2_")
            .and_then(crate::xtool_v2_runtime::parse_v2_model)
            .is_some_and(|model| model.is_galvo()),
        _ => false,
    }
}

/// A stored driver also selects the offline emitter. Never let a previous
/// controller's driver override the preset's power scale.
fn incompatible_saved_driver(profile: &MachineProfile, preset: &MachineProfilePreset) -> bool {
    use beambench_common::{ControllerDriverId as Driver, ControllerSelection};
    let Some(saved) = &profile.connection_preference else {
        return false;
    };
    if preset.firmware_type == "topwisdom" {
        return true;
    }
    let expected = if is_stock_snapmaker(preset) {
        Driver::Snapmaker
    } else if is_stock_k1(preset) || (preset.firmware_type == "grbl" && resets_accessories(preset))
    {
        Driver::Grbl
    } else {
        return profile.uses_snapmaker_2_preset()
            && preset.firmware_type != "snapmaker"
            && matches!(
                saved,
                MachineConnectionPreference::Serial {
                    controller_selection: ControllerSelection::KnownDriver {
                        driver: Driver::Snapmaker
                    },
                    ..
                }
            );
    };
    match saved {
        MachineConnectionPreference::Serial {
            controller_selection,
            ..
        } => match controller_selection {
            ControllerSelection::AutoDetect => false,
            ControllerSelection::KnownDriver { driver } => *driver != expected,
            ControllerSelection::GenericGrblCompatible => expected != Driver::Grbl,
            ControllerSelection::Unknown => true,
        },
        _ => true,
    }
}

fn preset_acceleration(profile: &MachineProfile, preset: &MachineProfilePreset) -> Option<f64> {
    if preset.id == "nortd_lasersaur_grbl" {
        Some(150.)
    } else if profile.preset_id.as_deref() == Some("nortd_lasersaur_grbl")
        && profile.acceleration_mm_s2 == 150.
    {
        Some(0.)
    } else {
        None
    }
}

fn diff_for_profile(
    profile: &MachineProfile,
    preset: &MachineProfilePreset,
) -> Vec<ProfileFieldDiff> {
    let mut diff = Vec::new();
    push_diff(
        &mut diff,
        "grbl_use_controller_bed",
        &profile.grbl_use_controller_bed,
        &(matches!(
            preset.id.as_ref(),
            "generic_grbl_diode" | "nortd_lasersaur_grbl" | "mks_ls_esp32_pro_v22"
        )),
    );
    if let Some(acceleration) = preset_acceleration(profile, preset) {
        push_diff(
            &mut diff,
            "acceleration_mm_s2",
            &profile.acceleration_mm_s2,
            &acceleration,
        );
    }
    if let Some(galvo) = catalog_galvo(preset) {
        push_diff(
            &mut diff,
            "galvo_sources",
            &profile.galvo.as_ref().map(|g| &g.sources),
            &Some(&galvo.sources),
        );
        push_diff(&mut diff, "swap_xy", &profile.swap_xy, &galvo.swap_xy);
    } else if profile.galvo.is_some() && !preset_uses_galvo(preset) {
        push_diff(
            &mut diff,
            "galvo_sources",
            &profile.galvo.as_ref().map(|g| &g.sources),
            &None,
        );
        push_diff(&mut diff, "swap_xy", &profile.swap_xy, &false);
    }
    push_diff(
        &mut diff,
        "preset_id",
        &profile.preset_id,
        &Some(preset.id.to_string()),
    );
    push_diff(
        &mut diff,
        "preset_version",
        &profile.preset_version,
        &Some(preset.version),
    );
    push_diff(
        &mut diff,
        "bed_width_mm",
        &profile.bed_width_mm,
        &preset.bed_width_mm,
    );
    push_diff(
        &mut diff,
        "bed_height_mm",
        &profile.bed_height_mm,
        &preset.bed_height_mm,
    );
    push_diff(
        &mut diff,
        "max_speed_mm_min",
        &profile.max_speed_mm_min,
        &preset.max_speed_mm_min,
    );
    push_diff(
        &mut diff,
        "max_power_percent",
        &profile.max_power_percent,
        &preset.max_power_percent,
    );
    push_diff(
        &mut diff,
        "s_value_max",
        &profile.s_value_max,
        &preset.s_value_max,
    );
    push_diff(
        &mut diff,
        "homing_enabled",
        &profile.homing_enabled,
        &preset.homing_enabled,
    );
    push_diff(
        &mut diff,
        "default_baud_rate",
        &profile.default_baud_rate,
        &preset.default_baud_rate,
    );
    if incompatible_saved_driver(profile, preset) {
        push_diff(
            &mut diff,
            "connection_preference",
            &profile.connection_preference,
            &None,
        );
    } else if preset.firmware_type != "lihuiyu"
        && let Some(MachineConnectionPreference::Serial { baud_rate, .. }) =
            &profile.connection_preference
    {
        push_diff(
            &mut diff,
            "connection_preference.baud_rate",
            baud_rate,
            &preset.default_baud_rate,
        );
    }
    push_diff(&mut diff, "origin", &profile.origin, &preset.origin);
    push_diff(
        &mut diff,
        "firmware_type",
        &profile.firmware_type,
        &preset.firmware_type.to_string(),
    );
    push_diff(
        &mut diff,
        "use_constant_power",
        &profile.use_constant_power,
        &preset.use_constant_power,
    );
    push_diff(
        &mut diff,
        "emit_s_every_g1",
        &profile.emit_s_every_g1,
        &preset.emit_s_every_g1,
    );
    push_diff(
        &mut diff,
        "use_g0_for_overscan",
        &profile.use_g0_for_overscan,
        &preset.use_g0_for_overscan,
    );
    push_diff(
        &mut diff,
        "air_assist_on_gcode",
        &profile.air_assist_on_gcode,
        &preset.air_assist_on_gcode.to_string(),
    );
    push_diff(
        &mut diff,
        "air_assist_off_gcode",
        &profile.air_assist_off_gcode,
        &preset.air_assist_off_gcode.to_string(),
    );
    push_diff(
        &mut diff,
        "air_assist_on_delay_ms",
        &profile.air_assist_on_delay_ms,
        &preset.air_assist_on_delay_ms,
    );
    push_diff(
        &mut diff,
        "job_header_gcode",
        &profile.job_header_gcode,
        &preset.job_header_gcode.to_string(),
    );
    push_diff(
        &mut diff,
        "job_footer_gcode",
        &profile.job_footer_gcode,
        &preset.job_footer_gcode.to_string(),
    );
    push_diff(
        &mut diff,
        "transfer_mode",
        &profile.transfer_mode,
        &preset.transfer_mode,
    );
    push_diff(
        &mut diff,
        "preferred_default_origin",
        &profile.preferred_default_origin,
        &preset.preferred_default_origin,
    );
    push_diff(
        &mut diff,
        "gcode_sources",
        &profile.gcode_sources,
        &preset.gcode_sources,
    );
    if safe_frame_defaults(preset) {
        push_diff(
            &mut diff,
            "laser_on_when_framing",
            &profile.laser_on_when_framing,
            &false,
        );
        push_diff(
            &mut diff,
            "frame_continuously",
            &profile.frame_continuously,
            &false,
        );
    }
    if resets_accessories(preset) {
        push_diff(
            &mut diff,
            "enable_laser_offset",
            &profile.enable_laser_offset,
            &false,
        );
        push_diff(
            &mut diff,
            "enable_scanning_offset",
            &profile.enable_scanning_offset,
            &false,
        );
        push_diff(&mut diff, "rotary_enabled", &profile.rotary_enabled, &false);
        push_diff(
            &mut diff,
            "supports_z_moves",
            &profile.supports_z_moves,
            &false,
        );
        push_diff(
            &mut diff,
            "home_on_connect",
            &profile.home_on_connect,
            &false,
        );
    }
    diff
}

pub(super) fn apply_preset_fields(profile: &mut MachineProfile, preset: &MachineProfilePreset) {
    profile.grbl_acceleration_xy = None;
    if let Some(galvo) = catalog_galvo(preset)
        && profile.galvo.is_none()
    {
        profile.swap_xy = galvo.swap_xy;
        profile.galvo = Some(galvo);
    } else if !preset_uses_galvo(preset) && profile.galvo.take().is_some() {
        profile.swap_xy = false;
    }
    if safe_frame_defaults(preset) {
        profile.laser_on_when_framing = false;
        profile.frame_continuously = false;
    }
    if resets_accessories(preset) {
        profile.enable_laser_offset = false;
        profile.enable_scanning_offset = false;
        profile.rotary_enabled = false;
        profile.supports_z_moves = false;
        profile.home_on_connect = false;
    }
    if incompatible_saved_driver(profile, preset) {
        profile.connection_preference = None;
    }
    if let Some(acceleration) = preset_acceleration(profile, preset) {
        profile.acceleration_mm_s2 = acceleration;
    }
    profile.preset_id = Some(preset.id.to_string());
    profile.preset_version = Some(preset.version);
    profile.grbl_use_controller_bed = matches!(
        preset.id.as_ref(),
        "generic_grbl_diode" | "nortd_lasersaur_grbl" | "mks_ls_esp32_pro_v22"
    );
    profile.bed_width_mm = preset.bed_width_mm;
    profile.bed_height_mm = preset.bed_height_mm;
    profile.max_speed_mm_min = preset.max_speed_mm_min;
    profile.max_power_percent = preset.max_power_percent;
    profile.s_value_max = preset.s_value_max;
    profile.homing_enabled = preset.homing_enabled;
    profile.default_baud_rate = preset.default_baud_rate;
    // Connection settings restore this saved rate when the dialog reopens.
    // Keep the selected port and controller while applying the reviewed baud change.
    if preset.firmware_type != "lihuiyu"
        && let Some(MachineConnectionPreference::Serial { baud_rate, .. }) =
            &mut profile.connection_preference
    {
        *baud_rate = preset.default_baud_rate;
    }
    profile.origin = preset.origin;
    profile.firmware_type = preset.firmware_type.to_string();
    profile.use_constant_power = preset.use_constant_power;
    profile.emit_s_every_g1 = preset.emit_s_every_g1;
    profile.grbl_raster_clustering = false;
    profile.use_g0_for_overscan = preset.use_g0_for_overscan;
    profile.air_assist_on_gcode = preset.air_assist_on_gcode.to_string();
    profile.air_assist_off_gcode = preset.air_assist_off_gcode.to_string();
    profile.air_assist_on_delay_ms = preset.air_assist_on_delay_ms;
    profile.job_header_gcode = preset.job_header_gcode.to_string();
    profile.job_footer_gcode = preset.job_footer_gcode.to_string();
    profile.transfer_mode = preset.transfer_mode;
    profile.preferred_default_origin = preset.preferred_default_origin;
    profile.gcode_sources = preset.gcode_sources.clone();
    if preset.firmware_type == "xtool_v2" {
        let model_key = preset.id.strip_prefix("xtool_v2_").map(str::to_string);
        let model_changed = profile.xtool_v2_model != model_key;
        if model_changed {
            profile.xtool_v2_model = model_key.clone();
            profile.xtool_v2_focus_v_mm = None;
        }
        let default_galvo = model_key
            .as_deref()
            .and_then(crate::xtool_v2_runtime::parse_v2_model)
            .and_then(crate::xtool_v2_runtime::default_v2_galvo_profile);
        if let Some(galvo) = default_galvo
            && (model_changed || profile.galvo.is_none())
        {
            profile.galvo = Some(galvo);
        }
    } else {
        profile.xtool_v2_model = None;
        profile.xtool_v2_focus_v_mm = None;
    }
}

pub fn profile_preset_diff(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    preset_id: &str,
) -> ServiceResult<Vec<ProfileFieldDiff>> {
    profile_preset_diff_with(ctx, profile_id, preset_id, profile_presets())
}

fn check_galvo_preset(
    profile: &MachineProfile,
    preset: &MachineProfilePreset,
) -> ServiceResult<()> {
    if matches!(preset.firmware_type.as_ref(), "bsl" | "jcz") {
        let candidate = catalog_galvo(preset).ok_or_else(|| {
            ServiceError::invalid_input(
                "This preset needs galvo setup to define the laser source and operating range.",
            )
        })?;
        candidate
            .validate()
            .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
        if let Some(existing) = &profile.galvo
            && (profile.preset_id.as_deref() != Some(preset.id.as_ref())
                || existing.sources != candidate.sources
                || existing.field_width_mm != candidate.field_width_mm
                || existing.field_height_mm != candidate.field_height_mm
                || existing.swap_xy != candidate.swap_xy)
        {
            return Err(ServiceError::invalid_state(
                "Use a new profile for this galvo preset to preserve the existing source, lens and calibration.",
            ));
        }
    }
    Ok(())
}

fn profile_preset_diff_with(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    preset_id: &str,
    presets: Vec<MachineProfilePreset>,
) -> ServiceResult<Vec<ProfileFieldDiff>> {
    let profile = get_profile(ctx, ProfileLookup::Id(profile_id))?;
    let preset = preset_for_profile_with(ctx, profile_id, preset_id, presets)?;
    check_galvo_preset(&profile, &preset)?;
    Ok(diff_for_profile(&profile, &preset))
}

fn preset_for_profile_with(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    preset_id: &str,
    presets: Vec<MachineProfilePreset>,
) -> ServiceResult<MachineProfilePreset> {
    let mut preset = find_preset_in(presets, preset_id)?;
    let is_active = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .active_profile_id
        == Some(profile_id);
    if is_active && preset.firmware_type == "grbl" {
        let session = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        if let Some(crate::runtime::MachineSessionHandle::Grbl(grbl)) = session.as_ref()
            && !grbl.experimental_mode()
            && grbl.session_state() != beambench_common::machine::SessionState::Disconnected
            && let Some(value) = grbl
                .settings()
                .max_spindle_speed()
                .filter(|value| value.is_finite() && *value >= 1.0 && *value <= u32::MAX as f64)
        {
            // Connecting already reads $30. A model's starting default
            // must not undo that power mapping when applied afterwards.
            preset.s_value_max = value.round() as u32;
        }
    }
    Ok(preset)
}

pub fn apply_profile_preset(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    preset_id: &str,
) -> ServiceResult<ApplyPresetResult> {
    apply_profile_preset_with(ctx, profile_id, preset_id, profile_presets())
}

fn apply_profile_preset_with(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    preset_id: &str,
    presets: Vec<MachineProfilePreset>,
) -> ServiceResult<ApplyPresetResult> {
    let preset = preset_for_profile_with(ctx, profile_id, preset_id, presets)?;
    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let editing_active = settings.active_profile_id == Some(profile_id);
    let profile = settings
        .machine_profiles
        .iter_mut()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    check_galvo_preset(profile, &preset)?;
    let _connection = if editing_active
        && profile.galvo.is_some()
        && profile.firmware_type != preset.firmware_type
    {
        let gate = ctx
            .controller_connection_gate
            .try_lock()
            .map_err(|_| ServiceError::busy("Wait for the connection change to finish."))?;
        if matches!(
            ctx.session
                .try_lock()
                .map_err(|_| ServiceError::busy("Wait for the controller to become idle."))?
                .as_ref(),
            Some(
                crate::runtime::MachineSessionHandle::Jcz(_)
                    | crate::runtime::MachineSessionHandle::Bsl(_)
            )
        ) {
            return Err(ServiceError::invalid_state(
                "Disconnect before replacing the connected galvo profile.",
            ));
        }
        Some(gate)
    } else {
        None
    };
    let diff = diff_for_profile(profile, &preset);
    apply_preset_fields(profile, &preset);
    drop(_connection);
    let result = profile.clone();
    let should_invalidate = settings.active_profile_id == Some(result.id);
    drop(settings);
    drop(settings_edit);
    if should_invalidate && result.firmware_type == "bsl" {
        super::machine::refresh_bsl_session(ctx);
    }
    let project_workspace_synced = if should_invalidate {
        super::machine::sync_open_project_workspace_from_profile(ctx, &result, "profile_preset")?
    } else {
        false
    };
    if should_invalidate && !project_workspace_synced {
        super::planning::invalidate_plan_cache(ctx)?;
    }
    if should_invalidate {
        super::machine::sync_live_grbl_jog_mode(ctx, result.grbl_jog_mode);
    }
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.preset_applied",
        json!({
            "profile": events::profile_summary(&result),
            "preset_id": preset.id,
            "preset_version": preset.version,
            "diff": diff,
            "project_workspace_synced": project_workspace_synced,
        }),
    );
    Ok(ApplyPresetResult {
        applied: true,
        profile: result,
        diff,
    })
}

pub fn suggest_profile_preset(ctx: &ServiceContext) -> ServiceResult<PresetSuggestion> {
    let runtime = super::machine::runtime_state(ctx)?;
    if runtime.session_state == beambench_common::machine::SessionState::Disconnected {
        return Ok(PresetSuggestion {
            suggestion: None,
            reason: "not_connected",
        });
    }
    if runtime.controller_model == Some(beambench_common::machine::ControllerModel::XToolM1) {
        return Ok(PresetSuggestion {
            suggestion: Some("xtool_m1_original"),
            reason: "matched",
        });
    }
    let Some(info) = runtime.controller_info else {
        return Ok(PresetSuggestion {
            suggestion: None,
            reason: "unknown_firmware",
        });
    };
    let haystack = info
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if haystack.trim().is_empty() {
        return Ok(PresetSuggestion {
            suggestion: None,
            reason: "unknown_firmware",
        });
    }
    // S30 models have different travel. A generic family name is insufficient.
    let normalized = haystack
        .replace("s 30", "s30")
        .replace("falcon 2", "falcon2")
        .replace("two trees", "twotrees")
        .replace("tt5.5s", "tt 5.5s");
    let words: Vec<_> = normalized
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let suggestion = if words
        .windows(5)
        .any(|model| model == ["sculpfun", "s30", "pro", "max", "20w"])
    {
        Some("sculpfun_s30_pro_max_20w")
    } else if words
        .windows(4)
        .any(|model| model == ["sculpfun", "s30", "pro", "10w"])
    {
        Some("sculpfun_s30_pro_10w")
    } else if words.contains(&"creality") {
        // Require one exact stock model; mixed model identities are ambiguous.
        let matches: Vec<_> = [
            (["falcon2", "pro", "22w"], "creality_falcon2_pro_22w"),
            (["falcon2", "pro", "40w"], "creality_falcon2_pro_40w"),
            (["falcon2", "pro", "60w"], "creality_falcon2_pro_60w"),
        ]
        .into_iter()
        .filter_map(|(model, preset_id)| {
            words
                .windows(3)
                .any(|tokens| tokens == model)
                .then_some(preset_id)
        })
        .collect();
        match matches.as_slice() {
            [preset_id] => Some(*preset_id),
            _ => None,
        }
    } else if words.contains(&"twotrees")
        && words.windows(3).any(|model| model == ["tt", "5", "5s"])
    {
        Some("twotrees_tt_5_5s")
    } else {
        None
    };
    Ok(PresetSuggestion {
        suggestion,
        reason: if suggestion.is_some() {
            "matched"
        } else {
            "no_match"
        },
    })
}

pub fn list_profiles(ctx: &ServiceContext) -> ServiceResult<Vec<MachineProfile>> {
    let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    Ok(settings.machine_profiles.clone())
}

pub fn get_active_profile_id(ctx: &ServiceContext) -> ServiceResult<Option<MachineProfileId>> {
    let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    Ok(settings.active_profile_id)
}

pub fn get_profile(ctx: &ServiceContext, lookup: ProfileLookup) -> ServiceResult<MachineProfile> {
    let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let profile = match lookup {
        ProfileLookup::Id(id) => settings.machine_profiles.iter().find(|p| p.id == id),
        ProfileLookup::Name(name) => settings.machine_profiles.iter().find(|p| p.name == name),
    };
    profile
        .cloned()
        .ok_or_else(|| ServiceError::not_found("Profile not found"))
}

pub fn export_machine_profile_to_path(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    path: &Path,
) -> ServiceResult<()> {
    let profile = get_profile(ctx, ProfileLookup::Id(profile_id))?;
    let payload = machine_profile_payload(profile);
    write_machine_profile_payload(path, &payload)?;
    ctx.emit_event(
        "profile.exported",
        json!({
            "profile_id": profile_id,
            "path": path.to_string_lossy().to_string(),
            "format_version": MACHINE_PROFILE_FILE_FORMAT_VERSION,
        }),
    );
    Ok(())
}

pub fn import_machine_profile_from_path(
    ctx: &ServiceContext,
    path: &Path,
) -> ServiceResult<MachineProfile> {
    // Parse and validate the complete untrusted payload before taking the
    // settings lock or changing application state.
    let payload = read_portable_machine_profile(path)?;
    let imported = insert_new_profile(ctx, payload.profile, unique_imported_profile_name)?;

    ctx.emit_event(
        "profile.imported",
        json!({
            "profile": events::profile_summary(&imported),
            "path": path.to_string_lossy().to_string(),
            "source_app_version": payload.app_version,
            "format_version": payload.format_version,
        }),
    );
    Ok(imported)
}

/// Read and parse a `.lbdev`, `.lbzip`, or `.lbvendor` device file into a
/// pre-import review report without modifying any application state.
pub fn preview_device_file_import(path: &Path) -> ServiceResult<DeviceFileImportReport> {
    let file = fs::File::open(path)
        .map_err(|e| ServiceError::persistence(format!("Failed to read device file: {e}")))?;
    let mut bytes = Vec::new();
    file.take(MAX_DEVICE_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ServiceError::persistence(format!("Failed to read device file: {e}")))?;

    let file_name = path.file_name().and_then(|name| name.to_str());
    parse_device_file_bytes(&bytes, file_name).map_err(ServiceError::invalid_input)
}

/// Atomically validate and save reviewed device profiles selected by the user.
/// Imported profiles receive fresh IDs, unique names, stripped local bindings,
/// and are never automatically activated.
pub fn apply_device_file_import(
    ctx: &ServiceContext,
    profiles: Vec<MachineProfile>,
) -> ServiceResult<Vec<MachineProfile>> {
    if profiles.is_empty() {
        return Err(ServiceError::invalid_input(
            "Select at least one device profile to import",
        ));
    }
    if profiles.len() > MAX_DEVICES_PER_IMPORT {
        return Err(ServiceError::invalid_input(format!(
            "Cannot import more than {MAX_DEVICES_PER_IMPORT} device profiles at once"
        )));
    }

    let mut sanitized = Vec::with_capacity(profiles.len());
    for profile in profiles {
        let mut clean = portable_profile(profile);
        super::output::normalize_scanning_offsets(&mut clean.scanning_offsets);
        validate_profile(&clean)?;
        sanitized.push(clean);
    }

    let imported = {
        let _settings_edit = ctx.lock_settings_edits();
        let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        let mut candidate = settings.clone();
        let mut added = Vec::with_capacity(sanitized.len());

        for mut profile in sanitized {
            profile.id = fresh_profile_id(&candidate.machine_profiles);
            profile.name = unique_imported_profile_name(&profile.name, &candidate.machine_profiles);
            candidate.machine_profiles.push(profile.clone());
            added.push(profile);
        }

        crate::persist::save_settings(&candidate).map_err(|e| {
            ServiceError::persistence(format!("Failed to persist imported device profiles: {e}"))
        })?;
        *settings = candidate;
        added
    };

    for profile in &imported {
        ctx.emit_event(
            "profile.imported",
            json!({
                "profile": events::profile_summary(profile),
                "source": "device_file",
            }),
        );
    }

    Ok(imported)
}

pub(super) fn insert_draft_profile(
    ctx: &ServiceContext,
    profile: MachineProfile,
) -> ServiceResult<MachineProfile> {
    validate_profile(&profile)?;
    let draft = insert_new_profile(ctx, profile, |model, existing| {
        unique_labeled_name(model, "draft", existing)
    })?;
    ctx.emit_event(
        "profile.saved",
        json!({ "profile": events::profile_summary(&draft) }),
    );
    Ok(draft)
}

/// Assign both identity and name while holding the edit lock. Imports and drafts
/// must never update or activate a profile, even on concurrent submissions.
fn insert_new_profile(
    ctx: &ServiceContext,
    mut profile: MachineProfile,
    unique_name: fn(&str, &[MachineProfile]) -> String,
) -> ServiceResult<MachineProfile> {
    let _settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    profile.id = fresh_profile_id(&settings.machine_profiles);
    profile.name = unique_name(&profile.name, &settings.machine_profiles);
    super::output::normalize_scanning_offsets(&mut profile.scanning_offsets);

    let mut candidate = settings.clone();
    candidate.machine_profiles.push(profile.clone());
    // Persist the candidate before publishing it in memory. A disk failure
    // therefore leaves both the active profile and profile list untouched.
    crate::persist::save_settings(&candidate).map_err(|e| {
        ServiceError::persistence(format!("Failed to persist new machine profile: {e}"))
    })?;
    *settings = candidate;
    Ok(profile)
}

pub fn save_profile(
    ctx: &ServiceContext,
    input: SaveProfileInput,
) -> ServiceResult<MachineProfile> {
    let mut scanning_offsets = input.scanning_offsets;
    super::output::normalize_scanning_offsets(&mut scanning_offsets);
    let profile = MachineProfile {
        id: input.profile_id.unwrap_or_default(),
        name: input.name,
        preset_id: input.preset_id,
        preset_version: input.preset_version,
        bed_width_mm: input.bed_width_mm,
        bed_height_mm: input.bed_height_mm,
        max_speed_mm_min: input.max_speed_mm_min,
        acceleration_mm_s2: input.acceleration_mm_s2,
        grbl_use_controller_bed: input.grbl_use_controller_bed,
        exhaust_direction: input.exhaust_direction,
        grbl_acceleration_xy: None,
        junction_deviation_mm: input.junction_deviation_mm,
        max_power_percent: input.max_power_percent,
        s_value_max: input.s_value_max,
        homing_enabled: input.homing_enabled,
        home_on_connect: input.home_on_connect,
        default_baud_rate: input.default_baud_rate,
        firmware_type: input.firmware_type,
        notes: input.notes,
        connection_preference: input.connection_preference,
        selected_camera_id: input.selected_camera_id,
        selected_camera_name: input.selected_camera_name,
        // Network camera URL is managed through camera settings and kept across profile saves below.
        network_camera_url: None,
        camera_calibration: input.camera_calibration,
        camera_alignment: input.camera_alignment,
        camera_configs: BTreeMap::new(),
        origin: input.origin,
        laser_offset_x: input.laser_offset_x,
        laser_offset_y: input.laser_offset_y,
        enable_laser_offset: input.enable_laser_offset,
        swap_xy: input.swap_xy,
        job_checklist: input.job_checklist,
        frame_continuously: input.frame_continuously,
        laser_on_when_framing: input.laser_on_when_framing,
        tab_pulse_width_ms: input.tab_pulse_width_ms,
        cnc_machine: input.cnc_machine,
        use_constant_power: input.use_constant_power,
        emit_s_every_g1: input.emit_s_every_g1,
        grbl_raster_clustering: input.grbl_raster_clustering,
        use_g0_for_overscan: input.use_g0_for_overscan,
        air_assist_on_gcode: input.air_assist_on_gcode,
        air_assist_off_gcode: input.air_assist_off_gcode,
        air_assist_on_delay_ms: input.air_assist_on_delay_ms,
        job_header_gcode: input.job_header_gcode,
        job_footer_gcode: input.job_footer_gcode,
        transfer_mode: input.transfer_mode,
        serial_dtr_mode: input.serial_dtr_mode,
        grbl_jog_mode: input.grbl_jog_mode,
        preferred_default_origin: input.preferred_default_origin,
        scanning_offsets,
        enable_scanning_offset: input.enable_scanning_offset,
        dot_width_mm: input.dot_width_mm,
        enable_dot_width: input.enable_dot_width,
        supports_z_moves: input.supports_z_moves,
        z_move_feed_mm_min: input.z_move_feed_mm_min,
        z_mode: input.z_mode,
        z_reverse_direction: input.z_reverse_direction,
        optimize_z_moves: input.optimize_z_moves,
        ruida_table_axis: input.ruida_table_axis,
        ruida_magic_key: input.ruida_magic_key,
        ruida_two_tubes: input.ruida_two_tubes,
        ruida_head2_offset_x_mm: input.ruida_head2_offset_x_mm,
        ruida_head2_offset_y_mm: input.ruida_head2_offset_y_mm,
        ruida_rotary_axis: input.ruida_rotary_axis,
        ruida_rotary_steps_per_rotation: input.ruida_rotary_steps_per_rotation,
        marlin_laser_command_mode: input.marlin_laser_command_mode,
        enable_laser_fire_button: input.enable_laser_fire_button,
        default_fire_power_percent: input.default_fire_power_percent,
        speed_time_unit: input.speed_time_unit,
        quality_test_settings: input.quality_test_settings,
        rotary_enabled: input.rotary_enabled,
        rotary_type: input.rotary_type,
        rotary_axis: input.rotary_axis,
        rotary_mm_per_rotation: input.rotary_mm_per_rotation,
        rotary_roller_diameter_mm: input.rotary_roller_diameter_mm,
        rotary_object_diameter_mm: input.rotary_object_diameter_mm,
        rotary_reverse_direction: input.rotary_reverse_direction,
        galvo_rotary_steps_per_rotation: input.galvo_rotary_steps_per_rotation,
        galvo_rotary_strip_width_mm: input.galvo_rotary_strip_width_mm,
        galvo_rotary_front_to_back: input.galvo_rotary_front_to_back,
        galvo_rotary_overlap_mm: input.galvo_rotary_overlap_mm,
        galvo_rotary_run_whole_shapes: input.galvo_rotary_run_whole_shapes,
        galvo_rotary_max_shape_size_mm: input.galvo_rotary_max_shape_size_mm,
        // The save input does not carry galvo or xTool V2 local settings. An
        // existing profile keeps the ones it has, below.
        galvo: None,
        xtool_v2_model: None,
        xtool_v2_credentials: None,
        xtool_v2_focus_v_mm: None,
        gcode_sources: input.gcode_sources,
        custom_gcode_dialect: input.custom_gcode_dialect,
    };
    if input
        .mirror_distance_mm
        .is_some_and(|mm| !beambench_core::galvo::MIRROR_DISTANCE_RANGE_MM.contains(&mm))
    {
        return Err(ServiceError::invalid_input(
            "Mirror distance must be between 50 and 2000 mm.",
        ));
    }
    if let Some(z_axis) = input.galvo_z_axis {
        z_axis
            .validate()
            .map_err(|error| ServiceError::invalid_input(error.to_string()))?;
    }
    validate_profile(&profile)?;
    let mut profile = profile;
    // Discovery can block. Only scan for a changed camera with a possible
    // legacy archive, before entering the settings write section.
    let needs_lookup = profile.selected_camera_id.as_ref().is_some_and(|id| {
        get_profile(ctx, ProfileLookup::Id(profile.id)).is_ok_and(|old| {
            old.selected_camera_id != profile.selected_camera_id
                && !old.camera_configs.contains_key(id)
                && (!old.camera_configs.is_empty()
                    || old.camera_alignment.is_some()
                    || old.camera_calibration.is_some())
        })
    });
    let devices = if needs_lookup {
        super::camera::current_devices(ctx)?
    } else {
        Vec::new()
    };
    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let mut bsl_identity_changed = false;
    let mut camera_selection_changed = false;
    let editing_active = settings.active_profile_id == Some(profile.id);
    let mut _connection = None;
    if let Some(existing) = settings
        .machine_profiles
        .iter_mut()
        .find(|p| p.id == profile.id)
    {
        if existing.firmware_type == profile.firmware_type
            && existing.preset_id == profile.preset_id
            && existing.acceleration_mm_s2 == profile.acceleration_mm_s2
        {
            profile.grbl_acceleration_xy = existing.grbl_acceleration_xy.filter(|axes| {
                axes.iter().all(|a| a.is_finite() && *a > 0.) && profile.acceleration_mm_s2 > 0.
            });
        }
        bsl_identity_changed = editing_active
            && (existing.firmware_type.eq_ignore_ascii_case("bsl")
                || profile.firmware_type.eq_ignore_ascii_case("bsl"))
            && (existing.firmware_type != profile.firmware_type
                || existing.preset_id != profile.preset_id);
        if profile.firmware_type.eq_ignore_ascii_case("bsl")
            && let Some(galvo) = &existing.galvo
        {
            validate_bsl_inputs(&galvo.io)?;
        }
        if editing_active
            && existing.galvo.is_some()
            && (profile.bed_width_mm != existing.bed_width_mm
                || profile.bed_height_mm != existing.bed_height_mm
                || profile.swap_xy != existing.swap_xy
                || input
                    .galvo_z_axis
                    .is_some_and(|axis| existing.galvo.as_ref().is_some_and(|g| axis != g.z_axis)))
        {
            _connection =
                Some(ctx.controller_connection_gate.try_lock().map_err(|_| {
                    ServiceError::busy("Wait for the connection change to finish.")
                })?);
            if matches!(
                ctx.session
                    .try_lock()
                    .map_err(|_| ServiceError::busy("Wait for the controller to become idle."))?
                    .as_ref(),
                Some(crate::runtime::MachineSessionHandle::Jcz(_))
            ) {
                return Err(ServiceError::invalid_state(
                    "Disconnect before changing JCZ field dimensions, orientation or Z axis settings.",
                ));
            }
        }
        let block_lift = existing.relative_lift_blocked();
        profile.galvo = existing.galvo.take();
        if block_lift && let Some(g) = profile.galvo.as_mut() {
            g.relative_lift_blocked = true;
            g.z_axis.enabled = false;
        }
        if let (Some(mm), Some(galvo)) = (input.mirror_distance_mm, profile.galvo.as_mut()) {
            galvo.mirror_distance_mm = Some(mm);
        }
        if let Some(z_axis) = input.galvo_z_axis
            && profile.is_generic_galvo_z_profile()
            && let Some(galvo) = profile.galvo.as_mut()
        {
            galvo.z_axis = z_axis;
        }
        profile.xtool_v2_model = existing.xtool_v2_model.clone();
        profile.xtool_v2_credentials = existing.xtool_v2_credentials.clone();
        profile.xtool_v2_focus_v_mm = existing.xtool_v2_focus_v_mm;
        profile.network_camera_url = existing.network_camera_url.clone();
        let mut camera_configs = existing.camera_configs.clone();
        if profile.selected_camera_id == existing.selected_camera_id {
            if profile.selected_camera_name.is_none() {
                profile.selected_camera_name = existing.selected_camera_name.clone();
            }
            if let Some(cam_id) = profile.selected_camera_id.as_deref()
                && (profile.camera_calibration != existing.camera_calibration
                    || profile.camera_alignment != existing.camera_alignment)
            {
                if profile.camera_calibration.is_none() && profile.camera_alignment.is_none() {
                    camera_configs.remove(cam_id);
                } else {
                    let display_name = profile.selected_camera_name.clone().or_else(|| {
                        camera_configs
                            .get(cam_id)
                            .and_then(|cfg| cfg.display_name.clone())
                    });
                    camera_configs.insert(
                        cam_id.to_string(),
                        SavedCameraConfig {
                            display_name,
                            calibration: profile.camera_calibration.clone(),
                            alignment: profile.camera_alignment.clone(),
                        },
                    );
                }
            }
        } else {
            camera_selection_changed = true;
            if let Some(old_id) = existing.selected_camera_id.as_deref()
                && (existing.camera_calibration.is_some() || existing.camera_alignment.is_some())
            {
                let display_name = existing.selected_camera_name.clone().or_else(|| {
                    camera_configs
                        .get(old_id)
                        .and_then(|cfg| cfg.display_name.clone())
                });
                camera_configs.insert(
                    old_id.to_string(),
                    SavedCameraConfig {
                        display_name,
                        calibration: existing.camera_calibration.clone(),
                        alignment: existing.camera_alignment.clone(),
                    },
                );
            }
            if let Some(new_id) = profile.selected_camera_id.as_deref() {
                let archived = super::camera::restore_camera_config(
                    &mut camera_configs,
                    new_id,
                    profile.firmware_type == "bsl",
                    &devices,
                );
                if profile.selected_camera_name.is_none()
                    || profile.selected_camera_name == existing.selected_camera_name
                {
                    profile.selected_camera_name =
                        archived.as_ref().and_then(|cfg| cfg.display_name.clone());
                }
                if profile.camera_calibration == existing.camera_calibration {
                    profile.camera_calibration =
                        archived.as_ref().and_then(|cfg| cfg.calibration.clone());
                }
                if profile.camera_alignment == existing.camera_alignment {
                    profile.camera_alignment =
                        archived.as_ref().and_then(|cfg| cfg.alignment.clone());
                }
                if profile.camera_calibration.is_some() || profile.camera_alignment.is_some() {
                    let display_name = profile
                        .selected_camera_name
                        .clone()
                        .or_else(|| archived.as_ref().and_then(|cfg| cfg.display_name.clone()));
                    camera_configs.insert(
                        new_id.to_string(),
                        SavedCameraConfig {
                            display_name,
                            calibration: profile.camera_calibration.clone(),
                            alignment: profile.camera_alignment.clone(),
                        },
                    );
                } else {
                    camera_configs.remove(new_id);
                }
            } else {
                profile.selected_camera_name = None;
                profile.camera_calibration = None;
                profile.camera_alignment = None;
            }
        }
        profile.camera_configs = camera_configs;
        *existing = profile.clone();
    } else {
        if let Some(cam_id) = profile.selected_camera_id.as_deref()
            && (profile.camera_calibration.is_some() || profile.camera_alignment.is_some())
        {
            profile.camera_configs.insert(
                cam_id.to_string(),
                SavedCameraConfig {
                    display_name: profile.selected_camera_name.clone(),
                    calibration: profile.camera_calibration.clone(),
                    alignment: profile.camera_alignment.clone(),
                },
            );
        }
        settings.machine_profiles.push(profile.clone());
    }
    let should_invalidate = settings.active_profile_id == Some(profile.id);
    let result = profile;
    drop(settings);
    drop(settings_edit);
    if bsl_identity_changed {
        super::machine::refresh_bsl_session(ctx);
    }
    if camera_selection_changed {
        super::camera::clear_cached_camera_state_for_profile(ctx, result.id)?;
    }
    let project_workspace_synced = if should_invalidate {
        super::machine::sync_open_project_workspace_from_profile(ctx, &result, "profile_save")?
    } else {
        false
    };
    if should_invalidate && !project_workspace_synced {
        super::planning::invalidate_plan_cache(ctx)?;
    }
    if should_invalidate {
        super::machine::sync_live_grbl_jog_mode(ctx, result.grbl_jog_mode);
    }
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": events::profile_summary(&result),
        }),
    );
    Ok(result)
}

/// The limits of one galvo laser source, as the owner of the machine sets
/// them. The source's identifier, name and kind are not part of it: layers
/// refer to a source by its identifier.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct GalvoSourceLimitsInput {
    pub id: String,
    pub max_power_percent: f64,
    pub frequency_khz_min: f64,
    pub frequency_khz_max: f64,
    pub default_frequency_khz: f64,
    /// A MOPA fiber source lets a job choose its pulse width. Others do not.
    pub adjustable_pulse_width: bool,
}

/// Store new limits for every laser source of a galvo profile. The profile
/// must already have galvo settings, which a first connection creates. Limits
/// are read when a connection starts, so they cannot change under one.
pub fn set_galvo_source_limits(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    sources: Vec<GalvoSourceLimitsInput>,
) -> ServiceResult<MachineProfile> {
    use beambench_core::galvo::GalvoSourceKind;

    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let is_active = settings.active_profile_id == Some(profile_id);
    let profile = settings
        .machine_profiles
        .iter_mut()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    let Some(current) = profile.galvo.as_ref() else {
        return Err(ServiceError::invalid_state(
            "This machine profile has no galvo settings yet. Connect to the galvo board once, then set its laser source limits.",
        ));
    };
    if is_active
        && ctx
            .session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .is_some()
    {
        return Err(ServiceError::invalid_state(
            "Disconnect from the machine before changing its laser source limits.",
        ));
    }

    let mut galvo = current.clone();
    let same_sources = sources.len() == galvo.sources.len()
        && galvo
            .sources
            .iter()
            .all(|source| sources.iter().filter(|input| input.id == source.id).count() == 1);
    if !same_sources {
        return Err(ServiceError::invalid_input(
            "The limits must name each of the profile's laser sources exactly once. Laser sources cannot be added, removed or renamed here.",
        ));
    }
    for source in &mut galvo.sources {
        let Some(input) = sources.iter().find(|input| input.id == source.id) else {
            continue;
        };
        if input.adjustable_pulse_width && source.kind != GalvoSourceKind::Fiber {
            return Err(ServiceError::invalid_input(
                "Only a fiber source has an adjustable pulse width.",
            ));
        }
        source.max_power_percent = input.max_power_percent;
        source.frequency_khz_min = input.frequency_khz_min;
        source.frequency_khz_max = input.frequency_khz_max;
        source.default_frequency_khz = input.default_frequency_khz;
        source.adjustable_pulse_width = input.adjustable_pulse_width;
        source.pulse_widths_ns = if input.adjustable_pulse_width {
            beambench_galvo::jcz::MOPA_PULSE_WIDTHS_NS.to_vec()
        } else {
            Vec::new()
        };
    }
    galvo
        .validate()
        .map_err(|error| ServiceError::invalid_input(error.to_string()))?;

    profile.galvo = Some(galvo);
    let result = profile.clone();
    drop(settings);
    drop(settings_edit);
    if is_active {
        super::planning::invalidate_plan_cache(ctx)?;
    }
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": events::profile_summary(&result),
        }),
    );
    Ok(result)
}

pub(super) fn validate_bsl_timing(
    timing: &beambench_core::galvo::GalvoTiming,
) -> ServiceResult<()> {
    if !(3000.0..=1200000.0).contains(&timing.jump_speed_mm_min)
        || !(0.0..=500.0).contains(&timing.jump_delay_long_distance_mm)
        || !(0..=10000).contains(&timing.laser_on_delay_us)
        || timing.jump_delay_short_us > timing.jump_delay_long_us
        || [
            timing.jump_delay_short_us,
            timing.jump_delay_long_us,
            timing.laser_off_delay_us,
            timing.polygon_delay_us,
        ]
        .iter()
        .any(|n| *n > 10000)
    {
        return Err(ServiceError::invalid_input(
            "Invalid BSL jump speed, distance or delay.",
        ));
    }
    Ok(())
}

fn validate_galvo_timing(
    timing: &beambench_core::galvo::GalvoTiming,
    is_bsl: bool,
) -> ServiceResult<()> {
    if is_bsl {
        return validate_bsl_timing(timing);
    }
    if !(3000.0..=1_200_000.0).contains(&timing.jump_speed_mm_min)
        || !(0.0..=500.0).contains(&timing.jump_delay_long_distance_mm)
        || !(-10_000..=10_000).contains(&timing.laser_on_delay_us)
        || timing.jump_delay_short_us > timing.jump_delay_long_us
        || [
            timing.jump_delay_short_us,
            timing.jump_delay_long_us,
            timing.laser_off_delay_us,
            timing.mark_end_delay_us,
            timing.stroke_end_delay_us,
            timing.polygon_delay_us,
        ]
        .iter()
        .any(|n| *n > 10_000)
    {
        return Err(ServiceError::invalid_input(
            "Invalid galvo jump speed, distance or delay.",
        ));
    }
    Ok(())
}

/// Update machine-level scanner timing for any JCZ or BSL galvo profile.
/// BSL profiles reject negative laser-on delays and preserve end delays.
pub fn set_galvo_timing(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    timing: beambench_core::galvo::GalvoTiming,
) -> ServiceResult<MachineProfile> {
    edit_galvo_profile(ctx, profile_id, |firmware_type, galvo| {
        let is_bsl = firmware_type.eq_ignore_ascii_case("bsl");
        validate_galvo_timing(&timing, is_bsl)?;
        galvo.timing = if is_bsl {
            beambench_core::galvo::GalvoTiming {
                mark_end_delay_us: galvo.timing.mark_end_delay_us,
                stroke_end_delay_us: galvo.timing.stroke_end_delay_us,
                ..timing
            }
        } else {
            timing
        };
        Ok(())
    })
}

/// Backward-compatible alias for [`set_galvo_timing`].
pub fn set_bsl_timing(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    timing: beambench_core::galvo::GalvoTiming,
) -> ServiceResult<MachineProfile> {
    set_galvo_timing(ctx, profile_id, timing)
}

/// Update framing pointer offset (±25 mm per axis) and optional scale (50–150%)
/// for any JCZ or BSL galvo profile. Allowed while connected as long as no job
/// or framing preview is active, and synced immediately to a live JCZ session.
pub fn set_galvo_pointer(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    offset: [f64; 2],
    scale_pct: Option<[f64; 2]>,
) -> ServiceResult<MachineProfile> {
    use beambench_core::galvo::{POINTER_OFFSET_MAX_MM, POINTER_SCALE_PCT_RANGE};
    if !offset
        .iter()
        .all(|n| n.is_finite() && (-POINTER_OFFSET_MAX_MM..=POINTER_OFFSET_MAX_MM).contains(n))
    {
        return Err(ServiceError::invalid_input(
            "The framing pointer offset must be within ±25 mm on each axis.",
        ));
    }
    if let Some(scale) = scale_pct
        && !scale
            .iter()
            .all(|n| n.is_finite() && POINTER_SCALE_PCT_RANGE.contains(n))
    {
        return Err(ServiceError::invalid_input(
            "The framing pointer scale must be between 50% and 150%.",
        ));
    }
    if ctx.job.try_lock().map(|job| job.is_some()).unwrap_or(true) {
        return Err(ServiceError::invalid_state(
            "Stop framing or wait for the active job to finish before saving pointer calibration.",
        ));
    }
    {
        let mut session = ctx.session.try_lock().map_err(|_| {
            ServiceError::busy("The laser is busy. Stop framing before saving pointer calibration.")
        })?;
        if let Some(crate::runtime::MachineSessionHandle::Bsl(board)) = session.as_mut()
            && board.has_active_operation()
        {
            return Err(ServiceError::invalid_state(
                "Stop framing or wait for the active job to finish before saving pointer calibration.",
            ));
        }
    }

    let edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let mut next = settings.clone();
    let is_active = next.active_profile_id == Some(profile_id);
    let profile = next
        .machine_profiles
        .iter_mut()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    if profile.firmware_type.eq_ignore_ascii_case("xtool_v2") {
        return Err(ServiceError::invalid_state(
            "Galvo scanner parameters apply to JCZ and BSL profiles only.",
        ));
    }
    let galvo = profile
        .galvo
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Choose a galvo laser profile."))?;
    if let Some(scale) = scale_pct {
        galvo.pointer_scale_x_pct = scale[0];
        galvo.pointer_scale_y_pct = scale[1];
    }
    galvo.pointer_offset_x_mm = offset[0];
    galvo.pointer_offset_y_mm = offset[1];
    let result = profile.clone();
    crate::persist::save_settings(&next)
        .map_err(|e| ServiceError::persistence(format!("Saving machine parameters failed: {e}")))?;
    *settings = next;
    drop(settings);
    drop(edit);
    if is_active
        && let Ok(mut session) = ctx.session.lock()
        && let Some(crate::runtime::MachineSessionHandle::Jcz(jcz)) = session.as_mut()
    {
        jcz.update_pointer_settings(offset, scale_pct);
    }
    super::planning::invalidate_plan_cache(ctx)?;
    ctx.emit_event(
        "profile.saved",
        json!({"profile": events::profile_summary(&result)}),
    );
    Ok(result)
}

/// Backward-compatible alias for [`set_galvo_pointer`] (preserves existing scale).
pub fn set_bsl_pointer(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    offset: [f64; 2],
) -> ServiceResult<MachineProfile> {
    set_galvo_pointer(ctx, profile_id, offset, None)
}

/// JCZ LMC board-level hardware parameters stored on `GalvoProfileSettings`.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct JczHardwareParamsInput {
    #[serde(default)]
    pub pointer_port_bit: Option<u8>,
    #[serde(default)]
    pub open_mo_delay_us: Option<u32>,
    #[serde(default)]
    pub standby_frequency_khz: Option<f64>,
    #[serde(default)]
    pub standby_pulse_width_us: Option<f64>,
    #[serde(default)]
    pub first_pulse_killer_us: Option<u32>,
    #[serde(default)]
    pub mo_only_when_running: bool,
}

/// Save JCZ hardware source parameters (pointer port bit, MO delay, standby, FPK).
pub fn set_jcz_hardware_params(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    params: JczHardwareParamsInput,
) -> ServiceResult<MachineProfile> {
    edit_galvo_profile(ctx, profile_id, |firmware_type, galvo| {
        if firmware_type.eq_ignore_ascii_case("bsl") {
            return Err(ServiceError::invalid_state(
                "JCZ hardware parameters apply to JCZ galvo profiles only.",
            ));
        }
        if galvo.io.done_output_bit
            == Some(
                params
                    .pointer_port_bit
                    .unwrap_or(beambench_galvo::jcz::protocol::DEFAULT_POINTER_PORT_BIT),
            )
        {
            return Err(ServiceError::invalid_input(
                "The JCZ pointer and completion output must use separate pins.",
            ));
        }
        galvo.pointer_port_bit = params.pointer_port_bit;
        galvo.open_mo_delay_us = params.open_mo_delay_us;
        galvo.standby_frequency_khz = params.standby_frequency_khz;
        galvo.standby_pulse_width_us = params.standby_pulse_width_us;
        galvo.first_pulse_killer_us = params.first_pulse_killer_us;
        galvo.mo_only_when_running = params.mo_only_when_running;
        galvo
            .validate()
            .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
        Ok(())
    })
}

fn edit_galvo_profile(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    update: impl FnOnce(&str, &mut beambench_core::galvo::GalvoProfileSettings) -> ServiceResult<()>,
) -> ServiceResult<MachineProfile> {
    let edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let mut next = settings.clone();
    let profile = next
        .machine_profiles
        .iter_mut()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    let firmware = profile.firmware_type.clone();
    if firmware.eq_ignore_ascii_case("xtool_v2") {
        return Err(ServiceError::invalid_state(
            "Galvo scanner parameters apply to JCZ and BSL profiles only.",
        ));
    }
    let galvo = profile
        .galvo
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Choose a galvo laser profile."))?;
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::invalid_state(
            "Disconnect before changing machine parameters.",
        ));
    }
    update(&firmware, galvo)?;
    let result = profile.clone();
    crate::persist::save_settings(&next)
        .map_err(|e| ServiceError::persistence(format!("Saving machine parameters failed: {e}")))?;
    *settings = next;
    drop(settings);
    drop(edit);
    super::planning::invalidate_plan_cache(ctx)?;
    ctx.emit_event(
        "profile.saved",
        json!({"profile":events::profile_summary(&result)}),
    );
    Ok(result)
}

/// Turn the door check on or off for a profile. The job check reads the
/// profile each time it runs, so this is allowed while connected and applies
/// from the next job.
pub fn set_bsl_door_check(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    enabled: bool,
) -> ServiceResult<MachineProfile> {
    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let is_active = settings.active_profile_id == Some(profile_id);
    let profile = settings
        .machine_profiles
        .iter_mut()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    let Some(galvo) = profile.galvo.as_mut() else {
        return Err(ServiceError::invalid_state(
            "This machine profile has no galvo settings.",
        ));
    };
    galvo.cover_check_disabled = !enabled;
    let io_snapshot = galvo.io;
    let door_disabled = galvo.cover_check_disabled;
    let result = profile.clone();
    drop(settings);
    drop(settings_edit);
    if is_active {
        if let Ok(mut session) = ctx.session.lock()
            && let Some(crate::runtime::MachineSessionHandle::Jcz(jcz)) = session.as_mut()
        {
            jcz.update_io_settings(io_snapshot, door_disabled);
        }
        super::galvo_io::sync_io_config(ctx, io_snapshot, door_disabled);
    }
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": events::profile_summary(&result),
        }),
    );
    Ok(result)
}

/// Save external digital IO pin settings (`GalvoIoConfig`) on a galvo profile.
/// Allowed while connected as long as no job is running; updates the active
/// session and IO state machine immediately.
pub fn set_galvo_io_config(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    io: beambench_core::galvo::GalvoIoConfig,
) -> ServiceResult<MachineProfile> {
    if ctx.job.try_lock().map(|job| job.is_some()).unwrap_or(true) {
        return Err(ServiceError::invalid_state(
            "Wait for the active job to finish before changing galvo IO settings.",
        ));
    }
    io.validate()
        .map_err(|error| ServiceError::invalid_input(error.to_string()))?;

    super::galvo_io::require_done_inactive(ctx)?;
    let _gate = ctx.controller_connection_gate.try_lock().map_err(|_| {
        ServiceError::busy("Wait for the connection change before editing galvo IO.")
    })?;
    let connected_jcz = matches!(
        ctx.session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .as_ref(),
        Some(crate::runtime::MachineSessionHandle::Jcz(_))
    );
    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let is_active = settings.active_profile_id == Some(profile_id);
    let profile = settings
        .machine_profiles
        .iter_mut()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    let is_bsl = profile.firmware_type.eq_ignore_ascii_case("bsl");
    if is_bsl {
        validate_bsl_inputs(&io)?;
    } else {
        for bit in [
            io.start_input_bit,
            io.stop_input_bit,
            io.door_input_bit,
            io.done_output_bit,
        ]
        .into_iter()
        .flatten()
        {
            if bit >= 16 {
                return Err(ServiceError::invalid_input(
                    "JCZ LMC IO pin indices must be between 0 and 15.",
                ));
            }
        }
        if io.done_output_bit == Some(beambench_galvo::jcz::protocol::PORT_BIT_MARKING) {
            return Err(ServiceError::invalid_input(
                "JCZ output bit 0 is reserved for the laser marking gate. Choose bit 1 through 15.",
            ));
        }
    }
    let Some(galvo) = profile.galvo.as_mut() else {
        return Err(ServiceError::invalid_state(
            "This machine profile has no galvo settings yet.",
        ));
    };
    if !is_bsl {
        if io.done_output_bit
            == Some(
                galvo
                    .pointer_port_bit
                    .unwrap_or(beambench_galvo::jcz::protocol::DEFAULT_POINTER_PORT_BIT),
            )
        {
            return Err(ServiceError::invalid_input(
                "The JCZ pointer and completion output must use separate pins.",
            ));
        }
        let active_low = |io: beambench_core::galvo::GalvoIoConfig| {
            io.done_output_bit.filter(|_| !io.done_active_high)
        };
        if is_active && connected_jcz && active_low(io) != active_low(galvo.io) {
            return Err(ServiceError::invalid_state(
                "Disconnect before changing an active-low JCZ completion output.",
            ));
        }
    }
    if is_bsl
        && galvo
            .g3_source_selector
            .is_some_and(|selector| io.done_output_bit == Some(selector.output_bit))
    {
        return Err(ServiceError::invalid_input(
            "The source selector and completion output must use separate pins.",
        ));
    }
    galvo.io = io;
    let door_disabled = galvo.cover_check_disabled;
    let result = profile.clone();
    drop(settings);
    drop(settings_edit);
    if is_active {
        if let Ok(mut session) = ctx.session.lock()
            && let Some(crate::runtime::MachineSessionHandle::Jcz(jcz)) = session.as_mut()
        {
            jcz.update_io_settings(io, door_disabled);
        }
        super::galvo_io::sync_io_config(ctx, io, door_disabled);
    }
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": events::profile_summary(&result),
        }),
    );
    Ok(result)
}

pub fn delete_profile(ctx: &ServiceContext, profile_id: MachineProfileId) -> ServiceResult<()> {
    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let initial_len = settings.machine_profiles.len();
    settings.machine_profiles.retain(|p| p.id != profile_id);
    if settings.machine_profiles.len() == initial_len {
        return Err(ServiceError::not_found("Profile not found"));
    }
    let should_invalidate = settings.active_profile_id == Some(profile_id);
    if should_invalidate {
        settings.active_profile_id = None;
    }
    drop(settings);
    drop(settings_edit);
    if should_invalidate {
        super::planning::invalidate_plan_cache(ctx)?;
        super::machine::refresh_bsl_session(ctx);
    }
    persist_settings_to_disk(ctx);
    super::bsl_setup::remove_profile_files(profile_id);
    ctx.emit_event(
        "profile.deleted",
        json!({
            "profile_id": profile_id,
        }),
    );
    if should_invalidate {
        super::machine::restore_active_profile_from_connected_grbl(ctx);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_common::{CameraAlignmentSource, SimilarityTransform};
    use beambench_core::{AppSettings, Project, Workspace};
    use beambench_grbl::GrblSession;
    use beambench_planner::ExecutionPlan;
    use beambench_serial::MockSerialTransport;
    use chrono::Utc;
    use uuid::Uuid;

    use crate::test_support::PersistTestGuard;

    // Model, X, Y, speed, serial baud, full-scale S, rear-left origin.
    const USB_FRAME_CASES: &[(&str, f64, f64, f64, u32, u32, bool)] = &[
        ("wainlux_x2_12w", 200.0, 150.0, 6000.0, 115200, 1000, false),
        (
            "carverall_k15_pro_5w",
            200.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_k15_pro_7w",
            200.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_k15_pro_10w",
            200.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_k15_pro_12w",
            200.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_k15_pro_1w_ir",
            200.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_a1_pro_5w",
            100.0,
            100.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_a1_pro_7w",
            100.0,
            100.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_a1_pro_10w",
            100.0,
            100.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_a1_pro_12w",
            100.0,
            100.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_a1_pro_1w_ir",
            100.0,
            95.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "carverall_x1_pro_jl9_20w",
            300.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_jinsoku_le_1620_5_5w",
            160.0,
            200.0,
            4000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kiosk_1w_ir",
            100.0,
            100.0,
            7000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kortek_1w_ir",
            150.0,
            150.0,
            7000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_jinsoku_lc_60a_10w",
            600.0,
            600.0,
            10000.0,
            115200,
            10000,
            false,
        ),
        (
            "genmitsu_3018_pro_5_5w",
            300.0,
            180.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_3018_prover_v1_5_5w",
            260.0,
            155.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_3018_prover_v2_5_5w",
            290.0,
            180.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_cubiko_5_5w",
            145.0,
            110.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_3020_pro_max_5_5w",
            300.0,
            200.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_3020_pro_max_v2_5_5w",
            300.0,
            205.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_3020_pro_max_v2_10w",
            300.0,
            205.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_3030_prover_max_5_5w",
            300.0,
            300.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_3030_prover_max_10w",
            300.0,
            300.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_proverxl_4030_v1_5_5w",
            400.0,
            300.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_proverxl_4030_v2_5_5w",
            400.0,
            300.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_proverxl_4030_v2_10w",
            400.0,
            300.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_proverxl_6050_plus_5_5w",
            600.0,
            500.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_proverxl_6050_plus_10w",
            600.0,
            500.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_4040_pro_5_5w",
            400.0,
            400.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_4040_pro_10w",
            400.0,
            400.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_4040_reno_5_5w",
            400.0,
            380.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_4040_pro_max_10w",
            400.0,
            400.0,
            1000.0,
            115200,
            1000,
            false,
        ),
        ("blazex_m3_3w", 200.0, 150.0, 7000.0, 115200, 1000, false),
        ("blazex_m3_5w", 200.0, 150.0, 7000.0, 115200, 1000, false),
        ("blazex_m3_1w_ir", 200.0, 150.0, 7000.0, 115200, 1000, false),
        (
            "blazex_m3_pro_5w",
            200.0,
            150.0,
            7000.0,
            115200,
            1000,
            false,
        ),
        (
            "blazex_m3_pro_10w",
            200.0,
            150.0,
            7000.0,
            115200,
            1000,
            false,
        ),
        (
            "blazex_m3_pro_1w_ir",
            200.0,
            150.0,
            7000.0,
            115200,
            1000,
            false,
        ),
        (
            "blazex_m2_pro_5w",
            300.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "blazex_m2_pro_10w",
            300.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "blazex_m2_pro_20w",
            300.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "blazex_m2_pro_1w_ir",
            300.0,
            300.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "k40_co2_40w_vms_tech_lx2b",
            300.0,
            200.0,
            6000.0,
            921600,
            1000,
            false,
        ),
        (
            "k40_co2_40w_vms_tech_lx4s",
            300.0,
            200.0,
            6000.0,
            921600,
            1000,
            false,
        ),
        (
            "k40_co2_40w_awesome_tech_mini_gerbil_2_mg2",
            300.0,
            200.0,
            5000.0,
            115200,
            1000,
            true,
        ),
        (
            "k40_co2_40w_awesome_tech_mini_gerbil_3_mg3",
            300.0,
            200.0,
            8000.0,
            115200,
            1000,
            true,
        ),
        ("acmer_s1_2_5w", 130.0, 130.0, 10000.0, 115200, 1000, false),
        ("acmer_s1_3_5w", 130.0, 130.0, 10000.0, 115200, 1000, false),
        ("acmer_s1_6w", 130.0, 130.0, 10000.0, 115200, 1000, false),
        ("acmer_k1_2_5w", 150.0, 150.0, 10000.0, 115200, 1000, false),
        ("acmer_k1_3_5w", 150.0, 150.0, 10000.0, 115200, 1000, false),
        ("acmer_k1_7w", 150.0, 150.0, 10000.0, 115200, 1000, false),
        ("acmer_k1_12w", 150.0, 150.0, 10000.0, 115200, 1000, false),
        ("acmer_p1_10w", 400.0, 410.0, 10000.0, 115200, 1000, true),
        ("acmer_p1_20w", 390.0, 385.0, 10000.0, 115200, 1000, true),
        (
            "acmer_p1_10w_l60_extended",
            400.0,
            800.0,
            10000.0,
            115200,
            1000,
            true,
        ),
        (
            "acmer_p1_20w_l60_extended",
            390.0,
            775.0,
            10000.0,
            115200,
            1000,
            true,
        ),
        (
            "acmer_p1_s_pro_20w",
            380.0,
            350.0,
            10000.0,
            115200,
            1000,
            false,
        ),
        ("acmer_p3_24w", 400.0, 400.0, 6000.0, 115200, 1000, false),
        ("acmer_p3_48w", 400.0, 390.0, 6000.0, 115200, 1000, false),
        ("acmer_p3_ir_2w", 400.0, 400.0, 6000.0, 115200, 1000, false),
        ("acmer_x1_120w", 800.0, 800.0, 6000.0, 115200, 1000, false),
        (
            "acmer_x1_plus_120w",
            1250.0,
            1250.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "acmer_x1_ultra_120w",
            1250.0,
            2450.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        ("elidor_z6_6w", 300.0, 300.0, 10000.0, 115200, 1000, false),
        ("elidor_z6_12w", 300.0, 300.0, 10000.0, 115200, 1000, false),
        (
            "genmitsu_kiosk_2_5w",
            100.0,
            100.0,
            12000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kiosk_5w",
            100.0,
            100.0,
            12000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kiosk_10w",
            100.0,
            100.0,
            12000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kortek_2_5w",
            150.0,
            150.0,
            7000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kortek_5w",
            150.0,
            150.0,
            7000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kortek_10w",
            150.0,
            150.0,
            7000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kintix_5w",
            200.0,
            100.0,
            90000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_kintix_10w",
            200.0,
            100.0,
            90000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_l8_20w",
            400.0,
            400.0,
            40000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_l8_40w",
            390.0,
            390.0,
            40000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_le5040_5_5w",
            500.0,
            400.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "genmitsu_jinsoku_lc_40_5_5w",
            395.0,
            365.0,
            6000.0,
            115200,
            10000,
            false,
        ),
        (
            "genmitsu_jinsoku_lc_40_10w",
            395.0,
            365.0,
            6000.0,
            115200,
            10000,
            false,
        ),
        (
            "genmitsu_jinsoku_lc_50_plus_10w",
            500.0,
            400.0,
            20000.0,
            115200,
            10000,
            false,
        ),
        (
            "genmitsu_jinsoku_lc_60a_5_5w",
            600.0,
            600.0,
            10000.0,
            115200,
            10000,
            false,
        ),
        ("neje_master_2", 170.0, 170.0, 6000.0, 38400, 1000, false),
        (
            "neje_master_2_plus",
            255.0,
            420.0,
            6000.0,
            38400,
            1000,
            false,
        ),
        (
            "neje_master_2_max",
            810.0,
            460.0,
            6000.0,
            38400,
            1000,
            false,
        ),
        ("neje_master_2s", 170.0, 170.0, 6000.0, 115200, 1000, false),
        (
            "neje_master_2s_plus",
            255.0,
            420.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        (
            "neje_master_2s_max",
            810.0,
            460.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        ("neje_3", 170.0, 170.0, 6000.0, 115200, 1000, false),
        ("neje_3_plus", 255.0, 420.0, 6000.0, 115200, 1000, false),
        ("neje_3_pro", 400.0, 410.0, 6000.0, 115200, 1000, false),
        ("neje_3_max", 810.0, 460.0, 6000.0, 115200, 1000, false),
        ("neje_max_4", 750.0, 460.0, 6000.0, 115200, 1000, false),
        ("neje_max_4_v2", 720.0, 450.0, 6000.0, 115200, 1000, false),
        (
            "neje_max_4_v2_plus_extended",
            720.0,
            1030.0,
            6000.0,
            115200,
            1000,
            false,
        ),
        ("neje_5", 170.0, 170.0, 6000.0, 115200, 1000, false),
        ("neje_5_plus", 260.0, 400.0, 6000.0, 115200, 1000, false),
        ("neje_5_pro", 360.0, 360.0, 6000.0, 115200, 1000, false),
    ];

    const ALGOLASER_MECPOW_CASES: &[(&str, f64, f64, f64, &str)] = &[
        ("algolaser_alpha_22w", 400.0, 400.0, 20000.0, ""),
        ("algolaser_alpha_22w_extended", 400.0, 850.0, 20000.0, ""),
        ("algolaser_alpha_mk2_10w", 400.0, 400.0, 20000.0, ""),
        (
            "algolaser_alpha_mk2_20w_extended",
            400.0,
            850.0,
            20000.0,
            "",
        ),
        ("algolaser_alpha_mk2_40w", 400.0, 386.0, 20000.0, ""),
        ("algolaser_delta_22w", 440.0, 415.0, 30000.0, ""),
        ("algolaser_delta_40w", 425.0, 415.0, 30000.0, ""),
        ("algolaser_diy_kit_2w", 400.0, 400.0, 12000.0, ""),
        ("algolaser_diy_kit_5w", 400.0, 400.0, 12000.0, ""),
        ("algolaser_diy_kit_10w", 400.0, 400.0, 12000.0, ""),
        ("algolaser_diy_kit_2w_extended", 400.0, 850.0, 12000.0, ""),
        ("algolaser_diy_kit_5w_extended", 400.0, 850.0, 12000.0, ""),
        ("algolaser_diy_kit_10w_extended", 400.0, 850.0, 12000.0, ""),
        ("algolaser_diy_kit_mini_2w", 300.0, 300.0, 12000.0, ""),
        ("algolaser_diy_kit_mini_5w", 300.0, 300.0, 12000.0, ""),
        ("algolaser_diy_kit_mini_10w", 300.0, 300.0, 12000.0, ""),
        ("algolaser_diy_kit_mk2_5w", 400.0, 435.0, 12000.0, ""),
        ("algolaser_diy_kit_mk2_10w", 400.0, 435.0, 12000.0, ""),
        ("algolaser_diy_kit_mk2_20w", 400.0, 435.0, 12000.0, ""),
        (
            "algolaser_diy_kit_mk2_5w_extended",
            400.0,
            880.0,
            12000.0,
            "",
        ),
        (
            "algolaser_diy_kit_mk2_10w_extended",
            400.0,
            880.0,
            12000.0,
            "",
        ),
        ("algolaser_diy_kit_mk3_8w", 400.0, 400.0, 15000.0, ""),
        ("algolaser_diy_kit_mk3_15w", 400.0, 400.0, 15000.0, ""),
        ("algolaser_diy_kit_mk3_20w", 400.0, 400.0, 15000.0, ""),
        ("algolaser_pixi_3w", 100.0, 100.0, 6000.0, ""),
        ("algolaser_pixi_5w", 100.0, 100.0, 6000.0, ""),
        ("algolaser_pixi_10w", 100.0, 100.0, 6000.0, ""),
        ("algolaser_pixi_ir_1_5w", 80.0, 80.0, 6000.0, ""),
        ("algolaser_t150_pro_3w", 150.0, 150.0, 8000.0, ""),
        ("algolaser_t150_pro_6w", 150.0, 150.0, 8000.0, ""),
        ("algolaser_t150_pro_10w", 150.0, 150.0, 8000.0, ""),
        ("mecpow_m1_3_5w", 100.0, 100.0, 10000.0, ""),
        ("mecpow_m1_5w", 100.0, 100.0, 10000.0, ""),
        ("mecpow_x3_5w", 400.0, 410.0, 10000.0, ""),
        ("mecpow_x3_5w_ex3_extended", 400.0, 750.0, 10000.0, ""),
        ("mecpow_x3_pro_10w", 400.0, 410.0, 10000.0, ""),
        ("mecpow_x3_pro_10w_ex3_extended", 400.0, 750.0, 10000.0, ""),
        ("mecpow_x3s_7w", 360.0, 360.0, 10000.0, ""),
        ("mecpow_x3s_12w", 360.0, 360.0, 10000.0, ""),
        ("mecpow_x3s_7w_extended", 360.0, 730.0, 10000.0, ""),
        ("mecpow_x3s_12w_extended", 360.0, 730.0, 10000.0, ""),
        ("mecpow_x4_22w", 410.0, 400.0, 22000.0, "M7"),
        ("mecpow_x4_pro_22w", 410.0, 400.0, 22000.0, "M7"),
        ("mecpow_x4_pro_40w", 400.0, 398.0, 30000.0, ""),
        ("mecpow_x5_22w", 600.0, 600.0, 28000.0, "M7"),
        ("mecpow_x5_pro_33w", 600.0, 600.0, 28000.0, "M7"),
    ];

    // Model workspace and initial speed from docs/machines/ortur-usb-presets.md.
    const ORTUR_PRESET_CASES: &[(&str, f64, f64, f64)] = &[
        ("ortur_lm1", 150.0, 160.0, 3000.0),
        ("ortur_lm2", 400.0, 430.0, 3000.0),
        ("ortur_lm2_s2", 390.0, 410.0, 5000.0),
        ("ortur_lm2_s2_10w", 390.0, 400.0, 5000.0),
        ("ortur_lm2_s2_ir_1_3w", 390.0, 400.0, 5000.0),
        ("ortur_lm2_s2_etk1", 390.0, 800.0, 5000.0),
        ("ortur_lm2_s2_10w_etk1", 390.0, 790.0, 5000.0),
        ("ortur_lm2_pro_s2_etk1", 400.0, 800.0, 6000.0),
        ("ortur_lm3_5_5w", 400.0, 400.0, 6000.0),
        ("ortur_lm3_10w_etk2", 400.0, 850.0, 6000.0),
        ("ortur_lm3_20w_etk2", 400.0, 830.0, 6000.0),
        ("ortur_lm3_le_2_1w", 400.0, 400.0, 6000.0),
        ("ortur_lm3_le_20w", 400.0, 380.0, 6000.0),
        ("aufero_laser_2_10w", 390.0, 390.0, 6000.0),
        ("aufero_laser_2_extended", 390.0, 600.0, 6000.0),
        ("ortur_lm2_pro_s1", 400.0, 400.0, 6000.0),
        ("ortur_lm2_pro_s2_10w", 400.0, 400.0, 6000.0),
        ("ortur_lm3_le_5w", 400.0, 400.0, 6000.0),
        ("ortur_lm_h10", 300.0, 300.0, 6000.0),
        ("ortur_h20_10w", 420.0, 300.0, 6000.0),
        ("ortur_h20_20w", 420.0, 300.0, 6000.0),
        ("ortur_h20_40w", 410.0, 275.0, 6000.0),
        ("ortur_h20_ir_2w", 420.0, 275.0, 6000.0),
        ("ortur_r1_5w", 100.0, 100.0, 3000.0),
        ("ortur_r1_ir_1_3w", 100.0, 80.0, 3000.0),
        ("ortur_r2_10w", 300.0, 210.0, 6000.0),
        ("ortur_r2_20w", 300.0, 190.0, 6000.0),
        ("ortur_r2_ir_1_3w", 300.0, 210.0, 6000.0),
        ("ortur_f20", 150.0, 150.0, 6000.0),
        ("ortur_f20_pro", 150.0, 150.0, 6000.0),
        ("aufero_laser_3", 400.0, 400.0, 6000.0),
    ];

    const MONPORT_PRESET_IDS: &[&str] = &["monport_k40_grbl_2_0", "monport_k40_pro"];

    // Manufacturer manuals and U1 setup videos establish different X/Y travel.
    // See docs/machines/artilume-usb-presets.md.
    const ARTILUME_PRESET_CASES: &[(&str, f64, f64, bool)] = &[
        ("artilume_t1_2_5w", 150.0, 200.0, true),
        ("artilume_t1_3w", 150.0, 200.0, true),
        ("artilume_t1_6w", 150.0, 200.0, true),
        ("artilume_t1_7w", 150.0, 200.0, true),
        ("artilume_t1_10w", 150.0, 200.0, true),
        ("artilume_t1_12w", 150.0, 200.0, true),
        ("artilume_t1_ir_1w", 150.0, 200.0, true),
        ("artilume_t1_p_3w", 150.0, 200.0, true),
        ("artilume_t1_p_7w", 150.0, 200.0, true),
        ("artilume_t1_p_12w", 150.0, 200.0, true),
        ("artilume_t1_p_ir_1w", 150.0, 200.0, true),
        ("artilume_u1_3w", 200.0, 150.0, false),
        ("artilume_u1_7w", 200.0, 150.0, false),
        ("artilume_u1_12w", 200.0, 150.0, false),
        ("artilume_u1_ir_1w", 200.0, 150.0, false),
        ("artilume_a4_7w", 400.0, 400.0, true),
        ("artilume_a4_12w", 400.0, 400.0, true),
        ("artilume_a4_22w", 400.0, 400.0, true),
    ];

    // Independent manufacturer facts for the catalog and real output checks.
    // See docs/machines/atomstack-usb-presets.md for revisions and source pages.
    const ATOMSTACK_PRESET_CASES: &[(&str, u32, f64, f64, f64, &str, bool)] = &[
        (
            "atomstack_swift_7w",
            460800,
            300.0,
            300.0,
            6000.0,
            "",
            false,
        ),
        (
            "atomstack_swift_12w",
            460800,
            300.0,
            300.0,
            6000.0,
            "",
            false,
        ),
        ("atomstack_a5_10w", 115200, 410.0, 400.0, 3000.0, "", true),
        ("atomstack_a5_15w", 115200, 410.0, 400.0, 3000.0, "", true),
        ("atomstack_a5_20w", 115200, 410.0, 400.0, 3000.0, "", true),
        ("atomstack_a5_30w", 115200, 410.0, 400.0, 3000.0, "", true),
        ("atomstack_a5_pro", 115200, 410.0, 400.0, 3000.0, "", true),
        (
            "atomstack_a5_pro_plus",
            115200,
            410.0,
            400.0,
            3000.0,
            "",
            true,
        ),
        ("atomstack_a5_m30", 115200, 410.0, 400.0, 3000.0, "", true),
        ("atomstack_a5_m40", 115200, 410.0, 400.0, 3000.0, "", true),
        ("atomstack_a5_m50", 115200, 410.0, 400.0, 3000.0, "", true),
        (
            "atomstack_a5_m50_pro",
            115200,
            410.0,
            400.0,
            3000.0,
            "",
            true,
        ),
        (
            "atomstack_a5_pro_v2",
            115200,
            400.0,
            365.0,
            6000.0,
            "",
            false,
        ),
        ("atomstack_a6_pro", 115200, 365.0, 305.0, 6000.0, "", false),
        ("atomstack_a12_pro", 115200, 365.0, 305.0, 6000.0, "", false),
        ("atomstack_a24_pro", 115200, 360.0, 280.0, 6000.0, "", false),
        ("atomstack_x12_pro", 115200, 365.0, 305.0, 6000.0, "", false),
        ("atomstack_a20_pro", 115200, 400.0, 400.0, 6000.0, "", true),
        ("atomstack_a30_pro", 115200, 400.0, 400.0, 6000.0, "", true),
        (
            "atomstack_a40_pro",
            115200,
            400.0,
            400.0,
            6000.0,
            "M7",
            false,
        ),
        (
            "atomstack_a40_max",
            115200,
            800.0,
            400.0,
            6000.0,
            "M7",
            false,
        ),
        (
            "atomstack_x40_pro",
            115200,
            400.0,
            400.0,
            6000.0,
            "M7",
            false,
        ),
        (
            "atomstack_x40_max",
            115200,
            800.0,
            400.0,
            6000.0,
            "M7",
            false,
        ),
        (
            "atomstack_s40_pro",
            115200,
            400.0,
            400.0,
            6000.0,
            "M7",
            false,
        ),
        (
            "atomstack_s40_max",
            115200,
            800.0,
            400.0,
            6000.0,
            "M7",
            false,
        ),
        (
            "atomstack_a70_pro",
            115200,
            500.0,
            400.0,
            6000.0,
            "M8",
            false,
        ),
        (
            "atomstack_a70_max",
            115200,
            850.0,
            800.0,
            6000.0,
            "M8",
            false,
        ),
        ("atomstack_x70_max", 115200, 850.0, 800.0, 6000.0, "", false),
        ("atomstack_p1_5w", 460800, 110.0, 110.0, 6000.0, "", false),
        (
            "atomstack_kraft_lite_40w",
            460800,
            500.0,
            320.0,
            6000.0,
            "",
            false,
        ),
        (
            "atomstack_kraft_dual_20w_ir",
            460800,
            500.0,
            320.0,
            6000.0,
            "",
            false,
        ),
        (
            "atomstack_hurricane_55w",
            460800,
            500.0,
            300.0,
            6000.0,
            "",
            false,
        ),
        (
            "atomstack_glacier_90w",
            460800,
            800.0,
            800.0,
            6000.0,
            "",
            false,
        ),
        (
            "atomstack_glacier_120w",
            460800,
            800.0,
            800.0,
            6000.0,
            "",
            false,
        ),
        (
            "atomstack_a10_pro_v2",
            115200,
            400.0,
            365.0,
            6000.0,
            "",
            false,
        ),
        (
            "atomstack_a20_pro_v2",
            115200,
            400.0,
            365.0,
            6000.0,
            "",
            false,
        ),
        (
            "atomstack_a40_pro_v2",
            115200,
            385.0,
            400.0,
            6000.0,
            "",
            false,
        ),
    ];

    fn install_grbl_session_with_info(ctx: &ServiceContext, lines: &[&str]) {
        let mut transport = MockSerialTransport::new("mock");
        for line in lines {
            transport.enqueue_response(line);
        }
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        *ctx.session.lock().unwrap() =
            Some(crate::runtime::MachineSessionHandle::Grbl(session.into()));
    }

    /// Run `writer` while a preference change is held between reading the
    /// settings and storing its result, which is where its side effects (for
    /// example restarting the local API) can take a second or more.
    fn write_during_a_slow_preference_change(
        ctx: &std::sync::Arc<ServiceContext>,
        writer: impl FnOnce(&ServiceContext) + Send + 'static,
    ) {
        use std::sync::{Mutex, mpsc};
        use std::time::Duration;
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let entered_tx = Mutex::new(entered_tx);
        let release_rx = Mutex::new(release_rx);
        ctx.set_settings_applier(move |_, _| {
            entered_tx.lock().unwrap().send(()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            Ok(())
        })
        .unwrap();
        let update_ctx = std::sync::Arc::clone(ctx);
        let update = std::thread::spawn(move || {
            crate::ops::app::update_app_settings(
                &update_ctx,
                crate::ops::app::UpdateAppSettingsInput {
                    grid_spacing_mm: Some(37.0),
                    ..Default::default()
                },
            )
            .unwrap();
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let writer_ctx = std::sync::Arc::clone(ctx);
        let writer = std::thread::spawn(move || writer(&writer_ctx));
        // Long enough for an unserialized writer to finish inside the window.
        std::thread::sleep(Duration::from_millis(150));
        release_tx.send(()).unwrap();
        update.join().unwrap();
        writer.join().unwrap();
        assert_eq!(ctx.settings.lock().unwrap().grid_spacing_mm, 37.0);
    }

    #[test]
    fn a_profile_saved_during_a_slow_preference_change_is_kept() {
        let ctx = std::sync::Arc::new(ServiceContext::with_settings(AppSettings::default()));

        write_during_a_slow_preference_change(&ctx, |ctx| {
            save_profile(ctx, sample_input()).unwrap();
        });

        assert_eq!(ctx.settings.lock().unwrap().machine_profiles.len(), 1);
    }

    #[test]
    fn a_profile_deleted_during_a_slow_preference_change_stays_deleted() {
        let ctx = std::sync::Arc::new(ServiceContext::with_settings(AppSettings::default()));
        let profile = save_profile(&ctx, sample_input()).unwrap();

        write_during_a_slow_preference_change(&ctx, move |ctx| {
            delete_profile(ctx, profile.id).unwrap();
        });

        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
    }

    #[test]
    fn a_profile_activated_during_a_slow_preference_change_stays_active() {
        let ctx = std::sync::Arc::new(ServiceContext::with_settings(AppSettings::default()));
        let profile = save_profile(&ctx, sample_input()).unwrap();

        write_during_a_slow_preference_change(&ctx, move |ctx| {
            set_active_profile(ctx, Some(profile.id)).unwrap();
        });

        assert_eq!(
            ctx.settings.lock().unwrap().active_profile_id,
            Some(profile.id)
        );
    }

    fn sample_input() -> SaveProfileInput {
        SaveProfileInput {
            profile_id: None,
            name: "Alpha".to_string(),
            preset_id: None,
            preset_version: None,
            bed_width_mm: 300.0,
            bed_height_mm: 200.0,
            max_speed_mm_min: 4000.0,
            acceleration_mm_s2: 500.0,
            grbl_use_controller_bed: false,
            exhaust_direction: None,
            junction_deviation_mm: None,
            max_power_percent: 80.0,
            s_value_max: 1000,
            homing_enabled: true,
            home_on_connect: false,
            default_baud_rate: 115200,
            firmware_type: "grbl".to_string(),
            notes: "notes".to_string(),
            connection_preference: None,
            selected_camera_id: None,
            selected_camera_name: None,
            camera_calibration: None,
            camera_alignment: None,
            origin: WorkspaceOrigin::default(),
            laser_offset_x: 0.0,
            laser_offset_y: 0.0,
            enable_laser_offset: false,
            swap_xy: false,
            job_checklist: false,
            frame_continuously: false,
            laser_on_when_framing: false,
            tab_pulse_width_ms: 0.0,
            cnc_machine: false,
            use_constant_power: false,
            grbl_raster_clustering: false,
            emit_s_every_g1: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "M7".to_string(),
            air_assist_off_gcode: "M9".to_string(),
            air_assist_on_delay_ms: 0,
            job_header_gcode: String::new(),
            job_footer_gcode: String::new(),
            transfer_mode: TransferMode::Buffered,
            serial_dtr_mode: SerialDtrMode::Auto,
            grbl_jog_mode: GrblJogMode::Auto,
            preferred_default_origin: None,
            scanning_offsets: Vec::new(),
            enable_scanning_offset: false,
            dot_width_mm: 0.0,
            enable_dot_width: false,
            supports_z_moves: false,
            z_move_feed_mm_min: 300.0,
            z_mode: ZAxisMode::default(),
            z_reverse_direction: false,
            optimize_z_moves: false,
            ruida_table_axis: RuidaTableAxis::Disabled,
            ruida_magic_key: None,
            ruida_two_tubes: false,
            ruida_head2_offset_x_mm: 0.,
            ruida_head2_offset_y_mm: 0.,
            ruida_rotary_axis: RuidaRotaryAxis::Y,
            ruida_rotary_steps_per_rotation: 10_000,
            marlin_laser_command_mode: MarlinLaserCommandMode::Standard,
            enable_laser_fire_button: false,
            default_fire_power_percent: 1.0,
            speed_time_unit: None,
            quality_test_settings: QualityTestSettings::default(),
            rotary_enabled: false,
            rotary_type: RotaryType::Roller,
            rotary_axis: RotaryAxis::Y,
            rotary_mm_per_rotation: 50.0,
            rotary_roller_diameter_mm: 16.0,
            rotary_object_diameter_mm: 75.0,
            rotary_reverse_direction: false,
            galvo_rotary_steps_per_rotation: None,
            galvo_rotary_strip_width_mm: None,
            galvo_rotary_front_to_back: None,
            galvo_rotary_overlap_mm: 0.0,
            galvo_rotary_run_whole_shapes: false,
            galvo_rotary_max_shape_size_mm: 0.0,
            galvo_z_axis: None,
            mirror_distance_mm: None,
            gcode_sources: Vec::new(),
            custom_gcode_dialect: None,
        }
    }

    fn sample_camera_calibration() -> CameraCalibration {
        CameraCalibration {
            image_width_px: 1920,
            image_height_px: 1080,
            transform: SimilarityTransform::default(),
            rmse_px: 0.5,
            quality_score: 0.9,
            solved_at: "2026-07-12T12:00:00Z".to_string(),
        }
    }

    fn sample_camera_alignment() -> CameraAlignment {
        CameraAlignment {
            transform: SimilarityTransform::default(),
            image_warp: None,
            image_width_px: Some(1920),
            image_height_px: Some(1080),
            rmse_mm: 0.25,
            quality_score: 0.95,
            solved_at: "2026-07-12T12:00:00Z".to_string(),
            centered_bed_mm: None,
            source: CameraAlignmentSource::SolvedPoints,
            pattern_fit: None,
        }
    }

    fn test_profile_payload(profile: MachineProfile) -> MachineProfileFile {
        MachineProfileFile {
            format: MACHINE_PROFILE_FILE_FORMAT.to_string(),
            format_version: MACHINE_PROFILE_FILE_FORMAT_VERSION.to_string(),
            app_version: "test".to_string(),
            created_at: "2026-07-12T12:00:00Z".to_string(),
            profile,
        }
    }

    fn write_test_profile_file(path: &Path, payload: &MachineProfileFile) {
        fs::write(path, serde_json::to_string_pretty(payload).unwrap()).unwrap();
    }

    fn dummy_plan() -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "dummy".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(1.0, 1.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments: vec![],
            layer_order: vec![],
            warnings: vec![],
            failed_entries: vec![],
        }
    }

    #[test]
    fn machine_profile_file_roundtrip_is_portable_unique_and_inactive() {
        let _guard = PersistTestGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("alpha.bbprofile");
        let mut original = MachineProfile {
            name: "Alpha".to_string(),
            bed_width_mm: 640.0,
            bed_height_mm: 440.0,
            max_speed_mm_min: 12_000.0,
            job_header_gcode: "T10M6".to_string(),
            connection_preference: Some(MachineConnectionPreference::Network {
                host: "10.0.1.155".to_string(),
                port: 8080,
                controller_selection: beambench_common::ControllerSelection::KnownDriver {
                    driver: beambench_common::ControllerDriverId::GrblHal,
                },
            }),
            selected_camera_id: Some("host-camera".to_string()),
            selected_camera_name: Some("Host Camera".to_string()),
            camera_calibration: Some(sample_camera_calibration()),
            camera_alignment: Some(sample_camera_alignment()),
            camera_configs: BTreeMap::from([(
                "host-camera".to_string(),
                SavedCameraConfig {
                    display_name: Some("Host Camera".to_string()),
                    calibration: Some(sample_camera_calibration()),
                    alignment: Some(sample_camera_alignment()),
                },
            )]),
            ..MachineProfile::default()
        };
        original.scanning_offsets = vec![
            ScanningOffsetEntry {
                speed_mm_min: 2000.0,
                offset_mm: 0.2,
            },
            ScanningOffsetEntry {
                speed_mm_min: 1000.0,
                offset_mm: 0.1,
            },
        ];
        let original_id = original.id;
        let settings = AppSettings {
            machine_profiles: vec![original.clone()],
            active_profile_id: Some(original_id),
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        export_machine_profile_to_path(&ctx, original_id, &path).unwrap();
        let mut payload: MachineProfileFile =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(payload.format, MACHINE_PROFILE_FILE_FORMAT);
        assert_eq!(payload.format_version, MACHINE_PROFILE_FILE_FORMAT_VERSION);
        assert!(!payload.app_version.is_empty());
        assert!(!payload.created_at.is_empty());
        assert!(payload.profile.connection_preference.is_none());
        assert!(payload.profile.selected_camera_id.is_none());
        assert!(payload.profile.selected_camera_name.is_none());
        assert!(payload.profile.camera_calibration.is_none());
        assert!(payload.profile.camera_alignment.is_none());
        assert!(payload.profile.camera_configs.is_empty());

        // A hand-edited/shared file may try to carry another host's connection
        // or camera state; import must strip it independently of export sanitization.
        payload.profile.connection_preference = Some(MachineConnectionPreference::Serial {
            port_name: "/dev/ttyUSB9".to_string(),
            baud_rate: 115_200,
            controller_selection: beambench_common::ControllerSelection::AutoDetect,
        });
        payload.profile.selected_camera_id = Some("other-host-camera".to_string());
        payload.profile.selected_camera_name = Some("Other Host Camera".to_string());
        payload.profile.camera_calibration = Some(sample_camera_calibration());
        payload.profile.camera_alignment = Some(sample_camera_alignment());
        payload.profile.camera_configs.insert(
            "other-host-camera".to_string(),
            SavedCameraConfig {
                display_name: Some("Other Host Camera".to_string()),
                calibration: Some(sample_camera_calibration()),
                alignment: Some(sample_camera_alignment()),
            },
        );
        write_test_profile_file(&path, &payload);

        let imported = import_machine_profile_from_path(&ctx, &path).unwrap();
        assert_ne!(imported.id, original_id);
        assert_eq!(imported.name, "Alpha (Imported)");
        assert_eq!(imported.job_header_gcode, "T10M6");
        assert!(imported.connection_preference.is_none());
        assert!(imported.selected_camera_id.is_none());
        assert!(imported.selected_camera_name.is_none());
        assert!(imported.camera_calibration.is_none());
        assert!(imported.camera_alignment.is_none());
        assert!(imported.camera_configs.is_empty());
        assert_eq!(imported.scanning_offsets[0].speed_mm_min, 1000.0);
        assert_eq!(imported.scanning_offsets[1].speed_mm_min, 2000.0);
        assert_eq!(get_active_profile_id(&ctx).unwrap(), Some(original_id));

        let imported_again = import_machine_profile_from_path(&ctx, &path).unwrap();
        assert_ne!(imported_again.id, original_id);
        assert_ne!(imported_again.id, imported.id);
        assert_eq!(imported_again.name, "Alpha (Imported 2)");
        assert_eq!(get_active_profile_id(&ctx).unwrap(), Some(original_id));

        let persisted = crate::persist::load_settings();
        assert_eq!(persisted.active_profile_id, Some(original_id));
        assert!(
            persisted
                .machine_profiles
                .iter()
                .any(|profile| profile.id == imported.id)
        );
        assert!(
            persisted
                .machine_profiles
                .iter()
                .any(|profile| profile.id == imported_again.id)
        );
    }

    #[test]
    fn machine_profile_export_overwrites_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machine.bbprofile");
        fs::write(&path, "old contents").unwrap();
        let profile = MachineProfile {
            name: "Replacement".to_string(),
            ..MachineProfile::default()
        };
        let profile_id = profile.id;
        let ctx = ServiceContext::with_settings(AppSettings {
            machine_profiles: vec![profile],
            ..AppSettings::default()
        });

        export_machine_profile_to_path(&ctx, profile_id, &path).unwrap();

        let payload: MachineProfileFile =
            serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(payload.profile.name, "Replacement");
    }

    #[test]
    fn portable_profiles_never_inherit_live_custom_streaming() {
        let mut dialect = beambench_core::CustomGcodeDialect::default();
        dialect.enabled = true;
        dialect.allow_live_streaming = true;
        let profile = MachineProfile {
            custom_gcode_dialect: Some(dialect.clone()),
            ..Default::default()
        };
        dialect.allow_live_streaming = false;
        assert_eq!(
            portable_profile(profile).custom_gcode_dialect,
            Some(dialect)
        );
    }
    #[test]
    fn exported_profile_leaves_out_bsl_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bsl.bbprofile");
        let record = beambench_core::galvo::BslImportRecord {
            schema_version: 1,
            imported_at: "2026-12-09T10:00:00Z".to_string(),
            provenance: Vec::new(),
            unresolved: vec!["sources.diode.frequency_khz_max".to_string()],
        };
        let profile = MachineProfile {
            firmware_type: "bsl".to_string(),
            galvo: Some(beambench_core::galvo::GalvoProfileSettings {
                g3_area_profile: Some("/data/g3/one/area.json".to_string()),
                g3_import: Some(record.clone()),
                ..Default::default()
            }),
            ..MachineProfile::default()
        };
        let profile_id = profile.id;
        let ctx = ServiceContext::with_settings(AppSettings {
            machine_profiles: vec![profile],
            ..AppSettings::default()
        });

        export_machine_profile_to_path(&ctx, profile_id, &path).unwrap();

        let galvo = read_portable_machine_profile(&path)
            .unwrap()
            .profile
            .galvo
            .unwrap();
        assert_eq!(galvo.g3_area_profile, None);
        assert_eq!(galvo.g3_import, Some(record));
    }

    #[test]
    fn machine_profile_import_rejects_wrong_wrapper_before_mutating_settings() {
        let _guard = PersistTestGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid.bbprofile");
        let active = MachineProfile {
            name: "Active".to_string(),
            ..MachineProfile::default()
        };
        let active_id = active.id;
        let ctx = ServiceContext::with_settings(AppSettings {
            machine_profiles: vec![active],
            active_profile_id: Some(active_id),
            ..AppSettings::default()
        });

        let mut payload = test_profile_payload(MachineProfile::default());
        payload.format = "something-else".to_string();
        write_test_profile_file(&path, &payload);
        let format_error = import_machine_profile_from_path(&ctx, &path).unwrap_err();
        assert!(
            format_error
                .message
                .contains("Unsupported machine profile format")
        );

        payload.format = MACHINE_PROFILE_FILE_FORMAT.to_string();
        payload.format_version = "99.0".to_string();
        write_test_profile_file(&path, &payload);
        let version_error = import_machine_profile_from_path(&ctx, &path).unwrap_err();
        assert!(
            version_error
                .message
                .contains("Unsupported machine profile version")
        );

        payload.format_version = MACHINE_PROFILE_FILE_FORMAT_VERSION.to_string();
        payload.profile.bed_width_mm = 0.0;
        write_test_profile_file(&path, &payload);
        let profile_error = import_machine_profile_from_path(&ctx, &path).unwrap_err();
        assert!(profile_error.message.contains("bed width"));

        assert_eq!(list_profiles(&ctx).unwrap().len(), 1);
        assert_eq!(get_active_profile_id(&ctx).unwrap(), Some(active_id));
    }

    #[test]
    fn device_file_import_preview_and_apply_saves_reviewed_profiles_atomically() {
        let _guard = PersistTestGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machines.lbdev");
        fs::write(
            &path,
            r#"{
                "DeviceList": [
                    {
                        "DisplayName": "Workshop GRBL",
                        "Name": "GRBL",
                        "Width": 400,
                        "Height": 400,
                        "CommPort": "COM5",
                        "Settings": { "BaudRate": 115200, "S_Scale": 1000 }
                    },
                    {
                        "DisplayName": "Shop Ruida",
                        "Name": "Ruida",
                        "Width": 700,
                        "Height": 500
                    },
                    {
                        "DisplayName": "Unsupported TW",
                        "Name": "TopWisdom",
                        "Width": 600,
                        "Height": 400
                    }
                ]
            }"#,
        )
        .unwrap();

        let active = MachineProfile {
            name: "Workshop GRBL".to_string(),
            ..MachineProfile::default()
        };
        let active_id = active.id;
        let ctx = ServiceContext::with_settings(AppSettings {
            machine_profiles: vec![active],
            active_profile_id: Some(active_id),
            ..AppSettings::default()
        });

        let report = preview_device_file_import(&path).unwrap();
        assert_eq!(report.devices.len(), 3);
        assert!(report.devices[0].importable);
        assert!(report.devices[1].importable);
        assert!(!report.devices[2].importable);
        assert_eq!(list_profiles(&ctx).unwrap().len(), 1);

        let selected: Vec<MachineProfile> = report
            .devices
            .into_iter()
            .filter_map(|d| d.profile)
            .collect();
        let saved = apply_device_file_import(&ctx, selected).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].name, "Workshop GRBL (Imported)");
        assert_eq!(saved[0].firmware_type, "grbl");
        assert!(saved[0].connection_preference.is_none());
        assert_eq!(saved[1].name, "Shop Ruida");
        assert_eq!(saved[1].firmware_type, "ruida");
        assert_ne!(saved[0].id, active_id);
        assert_ne!(saved[1].id, active_id);
        assert_ne!(saved[0].id, saved[1].id);
        assert_eq!(get_active_profile_id(&ctx).unwrap(), Some(active_id));

        let persisted = crate::persist::load_settings();
        assert_eq!(persisted.machine_profiles.len(), 3);
        assert_eq!(persisted.active_profile_id, Some(active_id));
    }

    #[test]
    fn device_file_import_apply_rejects_empty_or_invalid_batch_without_mutating() {
        let _guard = PersistTestGuard::new();
        let active = MachineProfile::default();
        let active_id = active.id;
        let ctx = ServiceContext::with_settings(AppSettings {
            machine_profiles: vec![active],
            active_profile_id: Some(active_id),
            ..AppSettings::default()
        });

        assert!(apply_device_file_import(&ctx, Vec::new()).is_err());

        let invalid = MachineProfile {
            name: "Bad".to_string(),
            bed_width_mm: -5.0,
            ..MachineProfile::default()
        };
        assert!(apply_device_file_import(&ctx, vec![MachineProfile::default(), invalid]).is_err());
        assert_eq!(list_profiles(&ctx).unwrap().len(), 1);
    }

    #[test]
    fn imported_machine_profile_validation_rejects_unsafe_values() {
        let invalid_profiles = vec![
            MachineProfile {
                name: "   ".to_string(),
                ..MachineProfile::default()
            },
            MachineProfile {
                bed_height_mm: -1.0,
                ..MachineProfile::default()
            },
            MachineProfile {
                max_speed_mm_min: f64::NAN,
                ..MachineProfile::default()
            },
            MachineProfile {
                max_power_percent: 100.1,
                ..MachineProfile::default()
            },
            MachineProfile {
                s_value_max: 0,
                ..MachineProfile::default()
            },
            MachineProfile {
                default_baud_rate: 0,
                ..MachineProfile::default()
            },
            MachineProfile {
                laser_offset_x: f64::INFINITY,
                ..MachineProfile::default()
            },
            MachineProfile {
                dot_width_mm: -0.1,
                ..MachineProfile::default()
            },
            MachineProfile {
                z_move_feed_mm_min: f64::NEG_INFINITY,
                ..MachineProfile::default()
            },
            MachineProfile {
                default_fire_power_percent: -0.1,
                ..MachineProfile::default()
            },
            MachineProfile {
                scanning_offsets: vec![ScanningOffsetEntry {
                    speed_mm_min: 0.0,
                    offset_mm: 0.1,
                }],
                ..MachineProfile::default()
            },
            MachineProfile {
                scanning_offsets: vec![ScanningOffsetEntry {
                    speed_mm_min: 1000.0,
                    offset_mm: f64::NAN,
                }],
                ..MachineProfile::default()
            },
        ];

        for profile in invalid_profiles {
            assert!(validate_profile(&profile).is_err());
        }
    }

    #[test]
    fn create_update_roundtrip_by_id() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut input = sample_input();
        input.connection_preference = Some(MachineConnectionPreference::Network {
            host: "10.0.1.155".to_string(),
            port: 8080,
            controller_selection: beambench_common::ControllerSelection::KnownDriver {
                driver: beambench_common::ControllerDriverId::GrblHal,
            },
        });
        let created = save_profile(&ctx, input).unwrap();
        let loaded = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
        assert_eq!(loaded.name, "Alpha");
        assert_eq!(loaded.connection_preference, created.connection_preference);

        let mut update = sample_input();
        update.profile_id = Some(created.id);
        update.name = "Beta".to_string();
        let updated = save_profile(&ctx, update).unwrap();
        assert_eq!(updated.id, created.id);
        assert_eq!(updated.name, "Beta");

        let by_name = get_profile(&ctx, ProfileLookup::Name("Beta".to_string())).unwrap();
        assert_eq!(by_name.id, created.id);
    }

    #[test]
    fn connected_jcz_rejects_z_calibration_changes_but_accepts_unchanged_axis() {
        use crate::jcz_runtime::{
            JczIdentifiedBoard,
            test_support::{SharedBoard, virtual_device},
        };
        let _guard = PersistTestGuard::new();
        let mut input = sample_input();
        input.firmware_type = "jcz".into();
        let galvo = beambench_core::galvo::GalvoProfileSettings {
            field_width_mm: input.bed_width_mm,
            field_height_mm: input.bed_height_mm,
            sources: vec![fiber_source()],
            ..Default::default()
        };
        let session =
            JczIdentifiedBoard::identify(SharedBoard::new(), virtual_device(), galvo.clone())
                .unwrap()
                .into_session(true, None)
                .unwrap();
        let profile = MachineProfile {
            firmware_type: "jcz".into(),
            bed_width_mm: input.bed_width_mm,
            bed_height_mm: input.bed_height_mm,
            galvo: Some(galvo.clone()),
            ..Default::default()
        };
        input.profile_id = Some(profile.id);
        let ctx = ServiceContext::with_settings(AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        });
        *ctx.session.lock().unwrap() = Some(crate::runtime::MachineSessionHandle::Jcz(session));
        input.galvo_z_axis = Some(beambench_core::galvo::GalvoZAxisConfig {
            enabled: true,
            ..galvo.z_axis
        });
        let err = save_profile(&ctx, input.clone()).unwrap_err();
        assert!(err.message.contains("Disconnect"), "{}", err.message);
        let err = apply_profile_preset(&ctx, input.profile_id.unwrap(), "carverall_k15_pro_5w")
            .unwrap_err();
        assert!(err.message.contains("Disconnect"), "{}", err.message);
        input.galvo_z_axis = Some(galvo.z_axis);
        assert_eq!(
            save_profile(&ctx, input).unwrap().galvo.unwrap().z_axis,
            galvo.z_axis
        );
    }

    #[test]
    fn saving_a_profile_keeps_its_galvo_settings() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();
        assert_eq!(created.galvo, None);

        let galvo = beambench_core::galvo::GalvoProfileSettings {
            field_width_mm: 170.0,
            field_height_mm: 170.0,
            ..Default::default()
        };
        ctx.settings
            .lock()
            .unwrap()
            .machine_profiles
            .iter_mut()
            .find(|profile| profile.id == created.id)
            .unwrap()
            .galvo = Some(galvo.clone());

        // The profile editor saves every field it knows. It does not know the
        // galvo settings, so a save must not erase them.
        let mut update = sample_input();
        update.profile_id = Some(created.id);
        update.name = "Renamed".to_owned();
        let updated = save_profile(&ctx, update).unwrap();
        assert_eq!(updated.name, "Renamed");
        assert_eq!(updated.galvo, Some(galvo.clone()));
        let settings = ctx.settings.lock().unwrap();
        let stored = settings
            .machine_profiles
            .iter()
            .find(|profile| profile.id == created.id)
            .unwrap();
        assert_eq!(stored.galvo, Some(galvo));
        drop(settings);
        let mut mirror = sample_input();
        mirror.profile_id = Some(created.id);
        mirror.mirror_distance_mm = Some(315.0);
        assert_eq!(
            save_profile(&ctx, mirror.clone())
                .unwrap()
                .galvo
                .unwrap()
                .mirror_distance_mm,
            Some(315.0)
        );
        mirror.mirror_distance_mm = Some(-5.0);
        assert!(save_profile(&ctx, mirror).is_err());
    }

    fn galvo_profile(
        ctx: &ServiceContext,
        sources: Vec<beambench_core::galvo::GalvoSource>,
    ) -> MachineProfile {
        let created = save_profile(ctx, sample_input()).unwrap();
        ctx.settings
            .lock()
            .unwrap()
            .machine_profiles
            .iter_mut()
            .find(|profile| profile.id == created.id)
            .unwrap()
            .galvo = Some(beambench_core::galvo::GalvoProfileSettings {
            sources,
            ..Default::default()
        });
        created
    }

    fn fiber_source() -> beambench_core::galvo::GalvoSource {
        beambench_core::galvo::GalvoSource {
            id: "source-1".to_owned(),
            name: "Fiber".to_owned(),
            ..Default::default()
        }
    }

    fn limits(id: &str) -> GalvoSourceLimitsInput {
        GalvoSourceLimitsInput {
            id: id.to_owned(),
            max_power_percent: 80.0,
            frequency_khz_min: 25.0,
            frequency_khz_max: 60.0,
            default_frequency_khz: 40.0,
            adjustable_pulse_width: true,
        }
    }

    #[test]
    fn galvo_source_limits_are_saved_without_changing_identity_or_other_settings() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = galvo_profile(&ctx, vec![fiber_source()]);

        let updated = set_galvo_source_limits(&ctx, created.id, vec![limits("source-1")]).unwrap();

        let galvo = updated.galvo.unwrap();
        let source = &galvo.sources[0];
        assert_eq!(
            (source.id.as_str(), source.name.as_str()),
            ("source-1", "Fiber")
        );
        assert_eq!(source.kind, beambench_core::galvo::GalvoSourceKind::Fiber);
        assert_eq!(source.max_power_percent, 80.0);
        assert_eq!(
            (
                source.frequency_khz_min,
                source.frequency_khz_max,
                source.default_frequency_khz
            ),
            (25.0, 60.0, 40.0)
        );
        assert_eq!(
            source.pulse_widths_ns,
            beambench_galvo::jcz::MOPA_PULSE_WIDTHS_NS.to_vec()
        );
        assert_eq!(galvo.field_width_mm, 110.0);
        assert_eq!(galvo.timing, beambench_core::galvo::GalvoTiming::default());

        // Stored on the profile, and read back by a fresh settings load.
        let reloaded = crate::persist::load_settings();
        let stored = reloaded
            .machine_profiles
            .iter()
            .find(|profile| profile.id == created.id)
            .unwrap();
        assert_eq!(
            stored.galvo.as_ref().unwrap().sources[0].max_power_percent,
            80.0
        );

        // Turning the adjustable pulse width off clears the list again.
        let mut fixed = limits("source-1");
        fixed.adjustable_pulse_width = false;
        let updated = set_galvo_source_limits(&ctx, created.id, vec![fixed]).unwrap();
        assert!(updated.galvo.unwrap().sources[0].pulse_widths_ns.is_empty());
    }

    #[test]
    fn galvo_source_limits_reject_what_would_break_a_machine_or_its_layers() {
        let ctx = ServiceContext::with_settings(AppSettings::default());

        // A profile that was never connected as a galvo has nothing to edit.
        let plain = save_profile(&ctx, sample_input()).unwrap();
        let error = set_galvo_source_limits(&ctx, plain.id, vec![limits("source-1")]).unwrap_err();
        assert!(
            error.message.contains("no galvo settings"),
            "{}",
            error.message
        );

        let mut second = sample_input();
        second.name = "Galvo".to_owned();
        let created = save_profile(&ctx, second).unwrap();
        let co2 = beambench_core::galvo::GalvoSource {
            id: "co2".to_owned(),
            kind: beambench_core::galvo::GalvoSourceKind::Co2,
            ..Default::default()
        };
        ctx.settings
            .lock()
            .unwrap()
            .machine_profiles
            .iter_mut()
            .find(|profile| profile.id == created.id)
            .unwrap()
            .galvo = Some(beambench_core::galvo::GalvoProfileSettings {
            sources: vec![fiber_source(), co2],
            ..Default::default()
        });
        let before = get_profile(&ctx, ProfileLookup::Id(created.id))
            .unwrap()
            .galvo;
        let mut co2_limits = limits("co2");
        co2_limits.adjustable_pulse_width = false;

        // Sources cannot be added, dropped or renamed here: layers refer to them.
        for sources in [
            vec![limits("source-1")],
            vec![limits("source-1"), co2_limits.clone(), limits("extra")],
            vec![limits("source-1"), limits("renamed")],
            vec![limits("source-1"), limits("source-1")],
        ] {
            let error = set_galvo_source_limits(&ctx, created.id, sources).unwrap_err();
            assert!(error.message.contains("sources"), "{}", error.message);
        }

        // Only a fiber source has a pulse width to adjust.
        let error =
            set_galvo_source_limits(&ctx, created.id, vec![limits("source-1"), limits("co2")])
                .unwrap_err();
        assert!(error.message.contains("fiber"), "{}", error.message);

        // Limits are checked by the same rules as every galvo profile.
        let mut inverted = limits("source-1");
        inverted.frequency_khz_min = 90.0;
        let error = set_galvo_source_limits(&ctx, created.id, vec![inverted, co2_limits.clone()])
            .unwrap_err();
        assert!(error.message.contains("frequency"), "{}", error.message);
        let mut too_strong = limits("source-1");
        too_strong.max_power_percent = 120.0;
        assert!(
            set_galvo_source_limits(&ctx, created.id, vec![too_strong, co2_limits.clone()])
                .is_err()
        );

        // Nothing was changed by any refused request.
        assert_eq!(
            get_profile(&ctx, ProfileLookup::Id(created.id))
                .unwrap()
                .galvo,
            before
        );

        // An unknown profile is reported as such.
        let error = set_galvo_source_limits(&ctx, MachineProfileId::new(), vec![]).unwrap_err();
        assert!(error.message.contains("not found"), "{}", error.message);
    }

    #[test]
    fn unified_galvo_timing_pointer_and_jcz_hardware_params_work_for_jcz_and_bsl() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let jcz = galvo_profile(&ctx, vec![fiber_source()]);
        ctx.settings
            .lock()
            .unwrap()
            .machine_profiles
            .iter_mut()
            .find(|p| p.id == jcz.id)
            .unwrap()
            .firmware_type = "jcz".to_owned();

        // JCZ allows negative laser_on_delay_us and end delays.
        let mut timing = beambench_core::galvo::GalvoTiming::default();
        timing.laser_on_delay_us = -80;
        timing.mark_end_delay_us = 450;
        timing.stroke_end_delay_us = 120;
        let saved = set_galvo_timing(&ctx, jcz.id, timing).unwrap();
        let saved_timing = saved.galvo.as_ref().unwrap().timing;
        assert_eq!(saved_timing.laser_on_delay_us, -80);
        assert_eq!(saved_timing.mark_end_delay_us, 450);
        assert_eq!(saved_timing.stroke_end_delay_us, 120);

        // Pointer accepts ±25 mm offset and 50–150% scale, rejecting out-of-range inputs.
        assert!(set_galvo_pointer(&ctx, jcz.id, [25.5, 0.0], None).is_err());
        assert!(set_galvo_pointer(&ctx, jcz.id, [0.0, 0.0], Some([49.0, 100.0])).is_err());
        assert!(set_galvo_pointer(&ctx, jcz.id, [0.0, 0.0], Some([100.0, 151.0])).is_err());
        let ptr = set_galvo_pointer(&ctx, jcz.id, [12.5, -18.0], Some([98.5, 101.2])).unwrap();
        let g = ptr.galvo.as_ref().unwrap();
        assert_eq!(
            (g.pointer_offset_x_mm, g.pointer_offset_y_mm),
            (12.5, -18.0)
        );
        assert_eq!(
            (g.pointer_scale_x_pct, g.pointer_scale_y_pct),
            (98.5, 101.2)
        );

        // Backward-compatible set_bsl_pointer alias preserves existing scale.
        let ptr_alias = set_bsl_pointer(&ctx, jcz.id, [1.0, -2.0]).unwrap();
        let g = ptr_alias.galvo.as_ref().unwrap();
        assert_eq!((g.pointer_offset_x_mm, g.pointer_offset_y_mm), (1.0, -2.0));
        assert_eq!(
            (g.pointer_scale_x_pct, g.pointer_scale_y_pct),
            (98.5, 101.2)
        );

        // JCZ hardware parameters save and validate bounds.
        let hw = set_jcz_hardware_params(
            &ctx,
            jcz.id,
            JczHardwareParamsInput {
                pointer_port_bit: Some(10),
                open_mo_delay_us: Some(6_000),
                standby_frequency_khz: Some(5.0),
                standby_pulse_width_us: Some(2.0),
                first_pulse_killer_us: Some(180),
                mo_only_when_running: true,
            },
        )
        .unwrap();
        let g = hw.galvo.as_ref().unwrap();
        assert_eq!(g.pointer_port_bit, Some(10));
        assert_eq!(g.open_mo_delay_us, Some(6_000));
        assert_eq!(g.standby_frequency_khz, Some(5.0));
        assert_eq!(g.standby_pulse_width_us, Some(2.0));
        assert_eq!(g.first_pulse_killer_us, Some(180));
        assert!(g.mo_only_when_running);

        let io = beambench_core::galvo::GalvoIoConfig {
            done_output_bit: Some(4),
            ..Default::default()
        };
        set_galvo_io_config(&ctx, jcz.id, io).unwrap();
        let conflict = set_jcz_hardware_params(
            &ctx,
            jcz.id,
            JczHardwareParamsInput {
                pointer_port_bit: Some(4),
                open_mo_delay_us: None,
                standby_frequency_khz: None,
                standby_pulse_width_us: None,
                first_pulse_killer_us: None,
                mo_only_when_running: false,
            },
        )
        .unwrap_err();
        assert!(conflict.message.contains("separate pins"));
        assert_eq!(
            get_profile(&ctx, ProfileLookup::Id(jcz.id))
                .unwrap()
                .galvo
                .unwrap()
                .pointer_port_bit,
            Some(10)
        );

        // Reject invalid pointer port bit 0 on JCZ.
        assert!(
            set_jcz_hardware_params(
                &ctx,
                jcz.id,
                JczHardwareParamsInput {
                    pointer_port_bit: Some(0),
                    open_mo_delay_us: None,
                    standby_frequency_khz: None,
                    standby_pulse_width_us: None,
                    first_pulse_killer_us: None,
                    mo_only_when_running: false,
                },
            )
            .is_err()
        );

        // BSL profiles reject JCZ hardware params and negative laser_on_delay_us.
        let bsl = galvo_profile(&ctx, vec![fiber_source()]);
        ctx.settings
            .lock()
            .unwrap()
            .machine_profiles
            .iter_mut()
            .find(|p| p.id == bsl.id)
            .unwrap()
            .firmware_type = "bsl".to_owned();
        assert!(set_galvo_timing(&ctx, bsl.id, timing).is_err());
        assert!(
            set_jcz_hardware_params(
                &ctx,
                bsl.id,
                JczHardwareParamsInput {
                    pointer_port_bit: Some(8),
                    open_mo_delay_us: None,
                    standby_frequency_khz: None,
                    standby_pulse_width_us: None,
                    first_pulse_killer_us: None,
                    mo_only_when_running: false,
                },
            )
            .is_err()
        );
    }

    #[test]
    fn bsl_rejects_unmonitored_inputs_but_keeps_pedal_and_factory_cover() {
        let mut profile = MachineProfile {
            firmware_type: "bsl".into(),
            galvo: Some(Default::default()),
            ..Default::default()
        };
        let galvo = profile.galvo.as_mut().unwrap();
        galvo.cover_input_bit = Some(7);
        galvo.io.start_input_bit = Some(3);
        validate_bsl_inputs(&galvo.io).unwrap();
        galvo.io.stop_input_bit = Some(4);
        assert!(
            validate_profile(&profile)
                .unwrap_err()
                .message
                .contains("BSL cannot monitor")
        );
        let ctx = ServiceContext::with_settings(AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile.clone()],
            ..Default::default()
        });
        let mut input = sample_input();
        input.profile_id = Some(profile.id);
        input.firmware_type = "bsl".into();
        assert!(
            save_profile(&ctx, input)
                .unwrap_err()
                .message
                .contains("BSL cannot monitor")
        );
        assert!(set_galvo_io_config(&ctx, profile.id, profile.galvo.as_ref().unwrap().io).is_err());
        let io = &mut profile.galvo.as_mut().unwrap().io;
        io.stop_input_bit = None;
        io.door_input_bit = Some(5);
        assert!(
            validate_profile(&profile)
                .unwrap_err()
                .message
                .contains("BSL cannot monitor")
        );
    }
    #[test]
    fn the_bsl_door_check_switch_is_saved_and_works_while_connected() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = galvo_profile(&ctx, vec![fiber_source()]);
        set_active_profile(&ctx, Some(created.id)).unwrap();
        install_grbl_session_with_info(&ctx, &["Grbl 1.1h ['$' for help]", "ok"]);

        let off = set_bsl_door_check(&ctx, created.id, false).unwrap();
        assert!(off.galvo.as_ref().unwrap().cover_check_disabled);
        let stored = |id| {
            crate::persist::load_settings()
                .machine_profiles
                .into_iter()
                .find(|profile| profile.id == id)
                .and_then(|profile| profile.galvo)
                .unwrap()
        };
        assert!(stored(created.id).cover_check_disabled);
        assert_eq!(stored(created.id).sources, off.galvo.unwrap().sources);

        let on = set_bsl_door_check(&ctx, created.id, true).unwrap();
        assert!(!on.galvo.unwrap().cover_check_disabled);
        assert!(!stored(created.id).cover_check_disabled);
    }

    #[test]
    fn the_bsl_door_check_switch_needs_a_galvo_profile() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = galvo_profile(&ctx, vec![fiber_source()]);
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.machine_profiles[0].galvo = None;
        }
        assert!(set_bsl_door_check(&ctx, created.id, false).is_err());
        assert!(set_bsl_door_check(&ctx, MachineProfileId::new(), false).is_err());
    }

    #[test]
    fn galvo_source_limits_cannot_change_under_a_connected_machine() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = galvo_profile(&ctx, vec![fiber_source()]);
        set_active_profile(&ctx, Some(created.id)).unwrap();
        install_grbl_session_with_info(&ctx, &["Grbl 1.1h ['$' for help]", "ok"]);

        let error =
            set_galvo_source_limits(&ctx, created.id, vec![limits("source-1")]).unwrap_err();

        assert!(error.message.contains("Disconnect"), "{}", error.message);
        let stored = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
        assert_eq!(stored.galvo.unwrap().sources[0].max_power_percent, 100.0);
    }

    #[test]
    fn save_profile_rejects_invalid_enabled_rotary_calibration() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut input = sample_input();
        input.rotary_enabled = true;
        input.rotary_mm_per_rotation = 0.0;

        let error = save_profile(&ctx, input).unwrap_err();

        assert!(error.message.contains("rotary mm per rotation"));
        assert!(list_profiles(&ctx).unwrap().is_empty());
    }

    #[test]
    fn atomstack_swift_preset_updates_saved_serial_baud_and_previews_it() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut input = sample_input();
        input.connection_preference = Some(MachineConnectionPreference::Serial {
            port_name: "COM3".to_string(),
            baud_rate: 115_200,
            controller_selection: beambench_common::ControllerSelection::KnownDriver {
                driver: beambench_common::ControllerDriverId::Grbl,
            },
        });
        let created = save_profile(&ctx, input).unwrap();
        let preview = profile_preset_diff(&ctx, created.id, "atomstack_swift_7w").unwrap();
        let result = apply_profile_preset(&ctx, created.id, "atomstack_swift_7w").unwrap();
        assert_eq!(result.diff, preview);
        let saved = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
        assert_eq!(saved.default_baud_rate, 460_800);
        let Some(MachineConnectionPreference::Serial {
            port_name,
            baud_rate,
            controller_selection,
        }) = saved.connection_preference
        else {
            panic!("the saved serial port should be preserved");
        };
        assert_eq!(port_name, "COM3");
        assert_eq!(
            baud_rate, 460_800,
            "reopening must use the preset's baud rate"
        );
        assert_eq!(
            controller_selection,
            beambench_common::ControllerSelection::KnownDriver {
                driver: beambench_common::ControllerDriverId::Grbl,
            }
        );
        assert!(preview.iter().any(|change| {
            change.field == "connection_preference.baud_rate"
                && change.old == 115_200
                && change.new == 460_800
        }));
        assert!(
            profile_preset_diff(&ctx, created.id, "atomstack_swift_7w")
                .unwrap()
                .is_empty()
        );
    }

    const SMOOTHIE_CASES: &[(&str, WorkspaceOrigin)] = &[
        ("k40_omtech_plus_smoothie", WorkspaceOrigin::TopLeft),
        ("k40_cohesion3d_laserboard", WorkspaceOrigin::BottomLeft),
        ("k40_cohesion3d_mini", WorkspaceOrigin::BottomLeft),
        ("k40_smoothieboard_4xc", WorkspaceOrigin::TopLeft),
    ];

    const SLIDE_CASES: &[(&str, &str)] = &[
        ("laserpecker_lp2_plus_slide", "M3031"),
        ("laserpecker_lp4_slide_450nm", "M3031\nM3010"),
        ("laserpecker_lp4_slide_1064nm", "M3031\nM3011"),
        ("laserpecker_lp5_slide_450nm", "M3031\nM3010"),
        ("laserpecker_lp5_slide_1064nm", "M3031\nM3011"),
    ];

    #[test]
    fn documented_presets_apply_stock_settings_and_generate_vector_and_raster_output() {
        use beambench_common::RasterMode;
        use beambench_core::layer::{Layer, OperationType};
        use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
        use beambench_core::{Asset, AssetMediaType};
        use beambench_grbl::generate_gcode;
        use beambench_planner::{PlanSegment, build_plan};

        let _guard = PersistTestGuard::new();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(
            image::GrayImage::from_raw(2, 2, vec![0, 128, 255, 0]).unwrap(),
        )
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        let png = png.into_inner();
        assert_eq!(
            builtin_profile_presets()
                .iter()
                .filter(|preset| preset.id.starts_with("atomstack_"))
                .count(),
            ATOMSTACK_PRESET_CASES.len()
        );

        assert_eq!(
            builtin_profile_presets()
                .iter()
                .filter(|preset| preset.id.starts_with("artilume_"))
                .count(),
            ARTILUME_PRESET_CASES.len()
        );
        let cases = ATOMSTACK_PRESET_CASES
            .iter()
            .map(
                |&(id, baud, width, height, speed, air_on, constant_power)| {
                    (
                        id,
                        baud,
                        width,
                        height,
                        speed,
                        air_on,
                        constant_power,
                        false,
                        WorkspaceOrigin::BottomLeft,
                    )
                },
            )
            .chain(
                ARTILUME_PRESET_CASES
                    .iter()
                    .map(|&(id, width, height, homing)| {
                        (
                            id,
                            115200,
                            width,
                            height,
                            6000.0,
                            "",
                            false,
                            homing,
                            WorkspaceOrigin::BottomLeft,
                        )
                    }),
            );
        assert_eq!(
            builtin_profile_presets()
                .iter()
                .filter(|preset| preset.id.starts_with("monport_k40"))
                .count(),
            MONPORT_PRESET_IDS.len()
        );
        let cases = cases.chain(MONPORT_PRESET_IDS.iter().map(|&id| {
            (
                id,
                115200,
                300.0,
                200.0,
                6000.0,
                "",
                false,
                true,
                WorkspaceOrigin::TopLeft,
            )
        }));
        let cases = cases.chain(
            ORTUR_PRESET_CASES
                .iter()
                .map(|&(id, width, height, speed)| {
                    (
                        id,
                        115200,
                        width,
                        height,
                        speed,
                        "",
                        false,
                        false,
                        WorkspaceOrigin::BottomLeft,
                    )
                }),
        );
        let catalog = profile_presets();
        for &(id, width, height, _, air) in ALGOLASER_MECPOW_CASES {
            let preset = catalog.iter().find(|p| p.id == id).unwrap();
            let key = if air == "M7" {
                "usb_flatbed_m7"
            } else {
                "usb_flatbed"
            };
            assert_eq!(preset.guidance_key.as_deref(), Some(key), "{id}");
            assert!(
                preset
                    .advisory_text
                    .as_deref()
                    .unwrap()
                    .starts_with(&format!("{width} x {height} mm,")),
                "{id}"
            );
        }
        let cases = cases.chain(ALGOLASER_MECPOW_CASES.iter().map(
            |&(id, width, height, speed, air)| {
                (
                    id,
                    115200,
                    width,
                    height,
                    speed,
                    air,
                    false,
                    false,
                    WorkspaceOrigin::BottomLeft,
                )
            },
        ));
        let cases = cases.chain([
            (
                "algolaser_alpha_mk2_20w",
                115200,
                400.0,
                410.0,
                30000.0,
                "M8",
                false,
                true,
                WorkspaceOrigin::BottomLeft,
            ),
            (
                "cnc_3018_pro_awoopecker_v3_1",
                115200,
                300.0,
                180.0,
                2000.0,
                "",
                false,
                true,
                WorkspaceOrigin::TopLeft,
            ),
            (
                "k40_lihuiyu_m2_nano",
                115200,
                300.,
                200.,
                6000.,
                "",
                false,
                false,
                WorkspaceOrigin::TopLeft,
            ),
            (
                "k40_lihuiyu_m3_nano",
                115200,
                300.,
                200.,
                6000.,
                "",
                false,
                false,
                WorkspaceOrigin::TopLeft,
            ),
        ]);
        let cases =
            cases
                .map(|case| (case, 1000))
                .chain(SMOOTHIE_CASES.iter().map(|&(id, origin)| {
                    (
                        (id, 115200, 300., 200., 6000., "", false, false, origin),
                        1000,
                    )
                }))
                .chain(SLIDE_CASES.iter().map(|&(id, _)| {
                    (
                        (
                            id,
                            460800,
                            160.,
                            300.,
                            4200.,
                            "",
                            false,
                            false,
                            WorkspaceOrigin::TopLeft,
                        ),
                        255,
                    )
                }))
                .chain(USB_FRAME_CASES.iter().map(
                    |&(id, width, height, speed, baud, scale, rear)| {
                        let origin = if rear {
                            WorkspaceOrigin::TopLeft
                        } else {
                            WorkspaceOrigin::BottomLeft
                        };
                        let preset = catalog.iter().find(|p| p.id == id).unwrap();
                        let key = if id == "neje_max_4_v2" {
                            assert!(preset.description.starts_with("Beta."));
                            "neje_max_4_v2"
                        } else if matches!(id, "neje_master_2" | "neje_master_2s") {
                            assert!(
                                preset
                                    .advisory_text
                                    .as_deref()
                                    .unwrap()
                                    .contains("acceleration sensor")
                            );
                            "neje_master_2_usb"
                        } else if rear {
                            "usb_flatbed_rear"
                        } else {
                            "usb_flatbed"
                        };
                        assert_eq!(preset.guidance_key.as_deref(), Some(key), "{id}");
                        assert!(
                            preset
                                .advisory_text
                                .as_deref()
                                .unwrap()
                                .contains(&format!("S{scale}.")),
                            "{id}"
                        );
                        (
                            (id, baud, width, height, speed, "", false, false, origin),
                            scale,
                        )
                    },
                ));
        for ((id, baud, width, height, speed, air_on, constant_power, homing, origin), scale) in
            cases
        {
            let nano = id.starts_with("k40_lihuiyu_");
            let smoothie = SMOOTHIE_CASES.iter().any(|&(key, _)| key == id);
            let slide = SLIDE_CASES
                .iter()
                .find(|&&(key, _)| key == id)
                .map(|&(_, header)| header);
            let firmware = if nano {
                "lihuiyu"
            } else if smoothie {
                "smoothieware"
            } else if slide.is_some() {
                "laser_pecker"
            } else {
                "grbl"
            };
            let ctx = ServiceContext::with_settings(AppSettings::default());
            let mut input = sample_input();
            input.connection_preference = Some(MachineConnectionPreference::Serial {
                port_name: "COM3".into(),
                baud_rate: 9600,
                controller_selection: beambench_common::ControllerSelection::KnownDriver {
                    driver: beambench_common::ControllerDriverId::Grbl,
                },
            });
            let created = save_profile(&ctx, input).unwrap();
            set_active_profile(&ctx, Some(created.id)).unwrap();
            let mut project = Project::new("Documented preset workflow");
            project.machine_profile_id = Some(created.id);
            let mut layer = Layer::new("Vector", OperationType::Line);
            layer.primary_entry_mut().power_percent = 25.0;
            layer.primary_entry_mut().speed_mm_min = 1000.0;
            layer.primary_entry_mut().air_assist = true;
            let layer_id = layer.id;
            project.add_layer(layer);
            project.add_object(ProjectObject::new(
                "Rectangle",
                layer_id,
                Bounds::new(
                    Point2D::new(width - 20.0, height - 20.0),
                    Point2D::new(width - 10.0, height - 10.0),
                ),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 10.0,
                    height: 10.0,
                    corner_radius: 0.0,
                },
            ));
            *ctx.project.lock().unwrap() = Some(project);
            let preview = profile_preset_diff(&ctx, created.id, id).unwrap();
            let applied = apply_profile_preset(&ctx, created.id, id).unwrap();
            assert_eq!(applied.diff, preview, "{id}");
            let profile = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
            let reopened = crate::persist::load_settings()
                .machine_profiles
                .into_iter()
                .find(|saved| saved.id == created.id)
                .unwrap();
            assert_eq!(reopened, profile, "{id}: persisted profile differs");
            assert_eq!(
                profile.connection_preference,
                Some(MachineConnectionPreference::Serial {
                    port_name: "COM3".into(),
                    baud_rate: if nano { 9600 } else { baud },
                    controller_selection: beambench_common::ControllerSelection::KnownDriver {
                        driver: beambench_common::ControllerDriverId::Grbl,
                    },
                }),
                "{id}: saved USB connection differs"
            );
            assert_eq!(profile.default_baud_rate, baud, "{id}");
            assert_eq!(
                (profile.bed_width_mm, profile.bed_height_mm),
                (width, height),
                "{id}"
            );
            assert_eq!(profile.max_speed_mm_min, speed, "{id}");
            assert_eq!(profile.s_value_max, scale, "{id}");
            assert_eq!(profile.firmware_type, firmware, "{id}");
            assert_eq!(profile.origin, origin, "{id}");
            assert_eq!(profile.preferred_default_origin, Some(origin), "{id}");
            assert_eq!(profile.use_constant_power, constant_power, "{id}");
            assert_eq!(profile.air_assist_on_gcode, air_on, "{id}");
            assert!(
                profile.homing_enabled == homing
                    && !profile.home_on_connect
                    && !profile.supports_z_moves,
                "{id}"
            );
            assert!(
                profile.emit_s_every_g1 == smoothie && !profile.use_g0_for_overscan,
                "{id}"
            );
            assert_eq!(
                profile.transfer_mode,
                if id.starts_with("carverall_") || id == "wainlux_x2_12w" {
                    TransferMode::Synchronous
                } else {
                    TransferMode::Buffered
                },
                "{id}"
            );
            assert!(
                profile.job_header_gcode == slide.unwrap_or("")
                    && profile.job_footer_gcode.is_empty(),
                "{id}"
            );
            assert!(
                profile_preset_diff(&ctx, created.id, id)
                    .unwrap()
                    .is_empty(),
                "{id}"
            );

            let mut project = ctx.project.lock().unwrap().as_ref().unwrap().clone();
            assert_eq!(
                (
                    project.workspace.bed_width_mm,
                    project.workspace.bed_height_mm
                ),
                (width, height),
                "{id}"
            );
            let preview = super::super::planning::generate_preview(&ctx).unwrap();
            assert!(!preview.layers.is_empty(), "{id}: empty preview");
            for raster in [false, true] {
                if raster {
                    project.objects.clear();
                    project.layers.clear();
                    let mut layer = Layer::new("Raster", OperationType::Image);
                    layer.primary_entry_mut().power_percent = 25.0;
                    layer.primary_entry_mut().speed_mm_min = 1000.0;
                    layer.primary_entry_mut().air_assist = true;
                    let settings = layer.primary_entry_mut().raster_settings.as_mut().unwrap();
                    settings.dpi = 254;
                    settings.mode = RasterMode::Grayscale;
                    let layer_id = layer.id;
                    project.add_layer(layer);
                    let asset = Asset::new(
                        "test.png",
                        AssetMediaType::Png,
                        png.len() as u64,
                        Some(2),
                        Some(2),
                    );
                    let asset_key = asset.id.to_string();
                    project.add_asset(asset, png.clone());
                    project.add_object(ProjectObject::new(
                        "Image",
                        layer_id,
                        Bounds::new(
                            Point2D::new(width - 11.0, height - 11.0),
                            Point2D::new(width - 10.0, height - 10.0),
                        ),
                        ObjectData::RasterImage {
                            asset_key,
                            original_width_px: 2,
                            original_height_px: 2,
                            adjustments: None,
                            masks: Vec::new(),
                        },
                    ));
                }
                let plan = build_plan(&project).unwrap();
                assert!(
                    plan.segments.iter().any(|segment| if raster {
                        matches!(segment, PlanSegment::Raster { .. })
                    } else {
                        matches!(segment, PlanSegment::Vector { .. })
                    }),
                    "{id}: expected actual engraving segments"
                );
                if nano {
                    let job = super::super::machine::compile_lihuiyu_execution_plan(
                        &plan, &project, &profile,
                    )
                    .unwrap();
                    assert!(
                        job.summary.hardware_set_power && job.summary.uses_beam,
                        "{id}"
                    );
                    assert!(!job.packets.is_empty(), "{id}");
                    continue;
                }
                let mut config =
                    super::super::output::build_gcode_config(&project.optimization, &profile);
                super::super::output::apply_project_gcode_metadata(&mut config, &project);
                if smoothie {
                    for (scale, word) in [(1.0, "S0.25"), (1000.0, "S250")] {
                        let lines = super::super::machine::smoothieware_gcode_commands_for_scale(
                            Some(scale),
                            &plan,
                            config.clone(),
                        )
                        .unwrap();
                        assert!(
                            lines
                                .iter()
                                .any(|line| line.split_whitespace().any(|s| s == word)),
                            "{id}: {lines:?}"
                        );
                        assert_eq!(lines.last().unwrap(), "M400");
                        assert!(!lines.iter().any(|line| matches!(
                            line.split_whitespace().next(),
                            Some("M3" | "M4" | "M5" | "M7" | "M8" | "$H")
                        )));
                    }
                    continue;
                }
                let gcode = generate_gcode(&plan, &config).unwrap();
                if let Some(header) = slide {
                    let setup = gcode
                        .iter()
                        .take_while(|line| !line.starts_with("M4 "))
                        .filter(|line| line.starts_with("M30"))
                        .map(String::as_str)
                        .collect::<Vec<_>>();
                    assert_eq!(setup, header.lines().collect::<Vec<_>>(), "{id}: {gcode:?}");
                }
                let mode = if constant_power { "M3 " } else { "M4 " };
                assert!(
                    gcode.iter().any(|line| line.starts_with(mode)),
                    "{id}: {gcode:?}"
                );
                let quarter_power = format!("S{}", (scale as f64 / 4.0).round() as u32);
                assert!(
                    gcode
                        .iter()
                        .any(|line| line.split_whitespace().any(|word| word == quarter_power)),
                    "{id}: {gcode:?}"
                );
                assert!(gcode.iter().any(|line| line == "M5"), "{id}");
                if !raster {
                    for coordinate in [
                        format!(
                            "Y{:.3}",
                            if origin == WorkspaceOrigin::TopLeft {
                                height - 10.0
                            } else {
                                10.0
                            }
                        ),
                        format!(
                            "Y{:.3}",
                            if origin == WorkspaceOrigin::TopLeft {
                                height - 20.0
                            } else {
                                20.0
                            }
                        ),
                        format!("X{:.3}", width - 20.0),
                        format!("X{:.3}", width - 10.0),
                    ] {
                        assert!(
                            gcode.iter().any(|line| line.contains(&coordinate)),
                            "{id}: {gcode:?}"
                        );
                    }
                }
                for command in ["M7", "M8"] {
                    assert_eq!(
                        gcode.iter().any(|line| line == command),
                        command == air_on,
                        "{id}"
                    );
                }
                assert_eq!(
                    gcode.iter().any(|line| line == "M9"),
                    !air_on.is_empty(),
                    "{id}"
                );
                assert!(
                    gcode
                        .iter()
                        .all(|line| line != "$H" && !line.starts_with("[ESP")),
                    "{id}"
                );
                project.layers[0].primary_entry_mut().air_assist = false;
                super::super::output::apply_project_gcode_metadata(&mut config, &project);
                let without_air = generate_gcode(&plan, &config).unwrap();
                assert!(
                    without_air
                        .iter()
                        .all(|line| !matches!(line.as_str(), "M7" | "M8" | "M9")),
                    "{id}"
                );
            }
        }
    }

    #[test]
    fn preset_application_keeps_network_endpoints_and_new_profile_connections_unchanged() {
        let preset = find_preset("atomstack_swift_7w").unwrap();
        for preference in [
            None,
            Some(MachineConnectionPreference::Network {
                host: "192.0.2.10".to_string(),
                port: 8080,
                controller_selection: beambench_common::ControllerSelection::KnownDriver {
                    driver: beambench_common::ControllerDriverId::Grbl,
                },
            }),
        ] {
            let mut profile = MachineProfile {
                connection_preference: preference.clone(),
                home_on_connect: true,
                ..Default::default()
            };
            let preview = diff_for_profile(&profile, &preset);
            assert!(
                preview
                    .iter()
                    .all(|change| change.field != "connection_preference.baud_rate")
            );
            apply_preset_fields(&mut profile, &preset);
            assert_eq!(profile.connection_preference, preference);
            assert!(
                profile.home_on_connect,
                "preserve the owner's explicit preference"
            );
        }
    }

    #[test]
    fn preset_diff_and_apply_records_audit_metadata() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();

        let diff = profile_preset_diff(&ctx, created.id, "sculpfun_s30_pro_max_20w").unwrap();
        assert!(
            diff.iter()
                .any(|entry| entry.field == "air_assist_on_gcode" && entry.new == "M8")
        );

        let result = apply_profile_preset(&ctx, created.id, "sculpfun_s30_pro_max_20w").unwrap();
        assert!(result.applied);
        assert_eq!(
            result.profile.preset_id.as_deref(),
            Some("sculpfun_s30_pro_max_20w")
        );
        assert_eq!(result.profile.preset_version, Some(1));
        assert_eq!(result.profile.air_assist_on_gcode, "M8");

        let second_diff =
            profile_preset_diff(&ctx, created.id, "sculpfun_s30_pro_max_20w").unwrap();
        assert!(second_diff.is_empty());
    }

    #[test]
    fn saving_a_bsl_profile_or_switching_away_refreshes_the_open_session() {
        use crate::bsl_runtime::BslStatusSession;
        use crate::runtime::MachineSessionHandle;
        use beambench_core::galvo::{GalvoProfileSettings, GalvoSource};
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let profile = MachineProfile {
            firmware_type: "bsl".into(),
            galvo: Some(GalvoProfileSettings {
                sources: vec![GalvoSource::default()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let id = profile.id;
        ctx.settings.lock().unwrap().machine_profiles.push(profile);
        *ctx.session.lock().unwrap() =
            Some(MachineSessionHandle::Bsl(BslStatusSession::idle_for_test()));
        let supports_source = || {
            let lock = ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Bsl(session)) = lock.as_ref() else {
                panic!("connection closed")
            };
            session.marking_sources_supported
        };
        set_active_profile(&ctx, Some(id)).unwrap();
        assert!(supports_source());
        let mut edit = sample_input();
        edit.profile_id = Some(id);
        edit.firmware_type = "bsl".into();
        edit.preset_id = Some("commarker_cox".into());
        save_profile(&ctx, edit.clone()).unwrap();
        assert!(!supports_source());
        edit.preset_id = None;
        save_profile(&ctx, edit.clone()).unwrap();
        assert!(supports_source());
        edit.firmware_type = "jcz".into();
        save_profile(&ctx, edit).unwrap();
        assert!(!supports_source());
    }

    #[test]
    fn newer_catalog_models_are_known_as_uv_and_co2_lasers_too() {
        let mut profiles = super::super::laser_catalog::embedded_catalog().declarative_profiles;
        let model = profiles
            .iter_mut()
            .find(|p| p.id == "commarker_cox")
            .unwrap();
        model.id = "future_bsl_co2".into();
        assert!(!bundled_bsl_pulse_preset(&model.id));
        assert!(pulse_bsl_ids(profiles).contains("future_bsl_co2"));
        assert!(bundled_bsl_pulse_preset("commarker_cox"));
    }

    #[test]
    fn every_bsl_preset_runs_on_standard_values_except_the_one_with_two_sources() {
        use beambench_core::galvo::GalvoSourceKind;
        let mut pulsed = 0;
        for preset in release_presets()
            .into_iter()
            .filter(|p| p.firmware_type == "bsl" && p.source_capabilities.is_some())
        {
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, &preset);
            assert!(
                crate::bsl_runtime::marking_profile_supported(&profile),
                "{}",
                preset.id
            );
            let grids = crate::ops::bsl_calibration::standard_grids(&profile);
            if preset.id == beambench_core::galvo::TWO_SOURCE_BSL_PRESET {
                assert!(grids.is_none());
                let io = profile.galvo.as_ref().unwrap().io;
                assert_eq!(io.done_output_bit, Some(0));
                assert!(io.done_active_high);
                assert_eq!(io.done_pulse_ms, 50);
                let g = profile.galvo.as_mut().unwrap();
                g.z_axis.enabled = true;
                g.g3_z_axis_index = Some(1);
                g.g3_lift_half_mm_pulses = Some(3200);
                g.other_bsl_machine = false;
                assert!(!profile.has_generic_galvo_z_axis());
                assert_eq!(profile.focus_step_pulses_per_mm(), None);
                profile.galvo.as_mut().unwrap().other_bsl_machine = true;
                profile.preset_id = None;
                assert!(!profile.is_generic_galvo_z_profile());
                continue;
            }
            assert!(profile.galvo.as_ref().unwrap().io.is_default());
            let grids = grids.unwrap().unwrap();
            let galvo = profile.galvo.as_mut().unwrap();
            galvo.validate().unwrap();
            let kind = galvo.sources[0].kind;
            let grid = grids.of_kind(kind).unwrap();
            assert_eq!(grid.work_area_mm(), preset.bed_width_mm, "{}", preset.id);
            assert!(grid.lens_map().unwrap().covers(preset.bed_width_mm));
            if matches!(kind, GalvoSourceKind::Uv | GalvoSourceKind::Co2) {
                pulsed += 1;
                // Settings read from it can say it is a fiber. It is not.
                galvo.sources[0].kind = GalvoSourceKind::Fiber;
                assert!(!crate::bsl_runtime::marking_profile_supported(&profile));
            }
        }
        assert_eq!(pulsed, 14);
    }

    #[test]
    fn crossed_mirrors_end_in_the_same_place_whether_or_not_the_preset_swaps_the_axes() {
        let at = |id: &str, x: f64, y: f64| {
            let presets = release_presets();
            let preset = presets.iter().find(|p| p.id == id).unwrap();
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, preset);
            let galvo = profile.galvo.as_ref().unwrap();
            let p = beambench_galvo::compiler::oriented_centered_mm(
                beambench_common::geometry::Point2D::new(x, y),
                galvo,
            );
            let grids = crate::ops::bsl_calibration::standard_grids(&profile)
                .unwrap()
                .unwrap();
            let map = grids.of_kind(galvo.sources[0].kind).unwrap();
            let (first, second) = map.lens_map().unwrap().at(p.x, p.y).unwrap();
            (first.cmp(&32768), second.cmp(&32768))
        };
        use std::cmp::Ordering::{Equal, Greater, Less};
        // The preset of the V12 swaps the axes and that of the COX does not.
        for id in [
            "sculpfun_v12",
            "commarker_cox",
            "commarker_omni_xe",
            "commarker_omni_xe_150mm",
        ] {
            assert_eq!(at(id, 10.0, 0.0), (Equal, Greater), "{id} right");
            assert_eq!(at(id, 0.0, -10.0), (Greater, Equal), "{id} up");
        }
        assert_eq!(at("gweike_g2_pro", 10.0, 0.0), (Greater, Equal));
        assert_eq!(at("gweike_g2_pro", 0.0, -10.0), (Equal, Greater));
        assert_eq!(at("sculpfun_g20", 0.0, -10.0), (Equal, Less));
        assert_eq!(at("hansmaker_f1_pro_110mm", 10.0, 0.0), (Equal, Less));
    }

    #[test]
    fn stock_serial_presets_select_their_frame_and_drop_incompatible_connections() {
        for (id, width, height, power) in [
            ("snapmaker_2_a250_20w", 230., 250., 255),
            ("snapmaker_2_a250_40w", 230., 250., 255),
            ("snapmaker_2_a350_20w", 320., 350., 255),
            ("snapmaker_2_a350_40w", 320., 350., 255),
            ("lasertree_k1_mini_10w", 300., 300., 1000),
            ("lasertree_k1_mini_plus_20w", 400., 800., 1000),
            ("lasertree_k1_pro_30w", 400., 400., 1000),
            ("lasertree_k1_pro_40w", 400., 400., 1000),
        ] {
            let preset = find_preset(id).unwrap();
            let mut profile = MachineProfile {
                connection_preference: Some(MachineConnectionPreference::Network {
                    host: "saved".into(),
                    port: 23,
                    controller_selection: beambench_common::ControllerSelection::AutoDetect,
                }),
                rotary_enabled: true,
                home_on_connect: true,
                enable_laser_offset: true,
                ..Default::default()
            };
            assert!(
                diff_for_profile(&profile, &preset)
                    .iter()
                    .any(|d| d.field == "connection_preference")
            );
            apply_preset_fields(&mut profile, &preset);
            assert_eq!(
                (
                    profile.bed_width_mm,
                    profile.bed_height_mm,
                    profile.s_value_max
                ),
                (width, height, power)
            );
            assert_eq!(profile.default_baud_rate, 115_200);
            assert_eq!(profile.origin, WorkspaceOrigin::BottomLeft);
            assert_eq!(
                profile.firmware_type,
                if power == 255 { "snapmaker" } else { "grbl" }
            );
            assert!(profile.connection_preference.is_none());
            assert!(
                !profile.rotary_enabled && !profile.home_on_connect && !profile.enable_laser_offset
            );
            assert!(profile.job_header_gcode.is_empty() && profile.air_assist_on_gcode.is_empty());
        }
    }

    #[test]
    fn stock_serial_presets_keep_auto_ports_and_clear_conflicting_drivers() {
        for id in ["lasertree_k1_max", "lasertree_k1_max_plus"] {
            assert!(!is_stock_k1(&find_preset(id).unwrap()));
        }
        use beambench_common::{ControllerDriverId, ControllerSelection};
        let mut profile = MachineProfile::default();
        let serial = |controller_selection| {
            Some(MachineConnectionPreference::Serial {
                port_name: "saved".into(),
                baud_rate: 115200,
                controller_selection,
            })
        };
        for id in ["snapmaker_2_a250_40w", "lasertree_k1_pro_40w"] {
            let preset = find_preset(id).unwrap();
            profile.connection_preference = serial(ControllerSelection::AutoDetect);
            apply_preset_fields(&mut profile, &preset);
            assert_eq!(
                profile.connection_preference,
                serial(ControllerSelection::AutoDetect)
            );
            profile.connection_preference = serial(ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Marlin,
            });
            apply_preset_fields(&mut profile, &preset);
            assert!(profile.connection_preference.is_none());
        }
        apply_preset_fields(&mut profile, &find_preset("snapmaker_2_a250_40w").unwrap());
        profile.connection_preference = serial(ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Snapmaker,
        });
        let preset = find_preset("acmer_p1_s_pro_6w").unwrap();
        assert!(
            diff_for_profile(&profile, &preset)
                .iter()
                .any(|d| d.field == "connection_preference")
        );
        apply_preset_fields(&mut profile, &preset);
        assert!(profile.connection_preference.is_none());
    }

    #[test]
    fn loklik_usb_uses_the_lef01_settings_and_clears_inherited_accessories() {
        let preset = find_preset("loklik_iengrave_10w").unwrap();
        assert_eq!(preset.firmware_type, "grbl");
        assert_eq!(preset.default_baud_rate, 921_600);
        assert_eq!(preset.transfer_mode, TransferMode::Buffered);
        assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (300., 300.));
        assert_eq!(preset.origin, WorkspaceOrigin::TopLeft);
        assert_eq!(preset.max_speed_mm_min, 30_000.);
        assert_eq!(preset.s_value_max, 1000);
        assert!(!preset.homing_enabled && !preset.use_constant_power);
        assert!(preset.job_header_gcode.is_empty() && preset.job_footer_gcode.is_empty());
        let mut profile = MachineProfile {
            enable_laser_offset: true,
            rotary_enabled: true,
            home_on_connect: true,
            ..MachineProfile::default()
        };
        apply_preset_fields(&mut profile, &preset);
        validate_profile(&profile).unwrap();
        assert!(
            !profile.enable_laser_offset && !profile.rotary_enabled && !profile.home_on_connect
        );
    }

    #[test]
    fn monport_gm30_presets_keep_standard_fiber_separate_from_mopa() {
        for (id, width, mopa) in [
            ("monport_gm30_pro", 150., false),
            ("monport_gm_pro_mopa", 110., true),
        ] {
            let preset = find_preset(id).unwrap();
            let galvo = catalog_galvo(&preset).unwrap();
            assert_eq!(galvo.field_width_mm, width);
            assert_eq!(galvo.sources[0].adjustable_pulse_width, mopa);
            assert_eq!(
                galvo.sources[0].frequency_khz_max,
                if mopa { 4000. } else { 60. }
            );
            assert_eq!(galvo.sources[0].id, if mopa { "mopa" } else { "fiber" });
        }
    }

    #[test]
    fn e3_fields_keep_the_legacy_id_and_cannot_drive_an_unrelated_bsl_board() {
        for (id, size, speed) in [
            ("xlaserlab_e3", 150., 600000.),
            ("xlaserlab_e3_7w_150mm", 150., 360000.),
            ("xlaserlab_e3_10w_150mm", 150., 420000.),
            ("xlaserlab_e3_10w_70mm", 70., 420000.),
        ] {
            let preset = find_preset(id).unwrap();
            assert_eq!(preset.max_speed_mm_min, speed);
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, &preset);
            let galvo = profile.galvo.as_ref().unwrap();
            assert_eq!((galvo.field_width_mm, galvo.field_height_mm), (size, size));
            assert_eq!(
                galvo.sources[0].kind,
                beambench_core::galvo::GalvoSourceKind::Uv
            );
            assert!(!crate::bsl_runtime::live_marking_supported(&profile));
            assert!(bundled_bsl_pulse_preset(id));
        }
    }

    #[test]
    fn usb_beta_presets_offer_an_explicit_update_from_version_one() {
        for (id, prefix, old_size, size) in [
            (
                "onelaser_xrf",
                "Beta. Ruida USB",
                (610., 305.),
                (600., 300.),
            ),
            (
                "nortd_lasersaur_grbl",
                "Beta. USB",
                (1200., 600.),
                (1200., 600.),
            ),
        ] {
            let preset = find_preset(id).unwrap();
            assert!(preset.description.starts_with(prefix));
            let mut saved = MachineProfile::default();
            apply_preset_fields(&mut saved, &preset);
            saved.preset_version = Some(1);
            (saved.bed_width_mm, saved.bed_height_mm) = old_size;
            let changes = diff_for_profile(&saved, &preset);
            assert!(
                changes
                    .iter()
                    .any(|change| change.field == "preset_version")
            );
            for field in ["bed_width_mm", "bed_height_mm"] {
                assert_eq!(
                    changes.iter().any(|change| change.field == field),
                    old_size != size
                );
            }
            assert_eq!((saved.bed_width_mm, saved.bed_height_mm), old_size);
            apply_preset_fields(&mut saved, &preset);
            assert_eq!(
                saved.preset_version,
                Some(if id == "onelaser_xrf" { 3 } else { 2 })
            );
            assert_eq!((saved.bed_width_mm, saved.bed_height_mm), size);
            validate_profile(&saved).unwrap();
        }
    }

    #[test]
    fn pronto_beta_profiles_keep_model_specific_dimensions_speeds_and_origins() {
        use WorkspaceOrigin::{TopLeft, TopRight};
        let presets = release_presets();
        for (model, width, height, speed, corner) in [
            ("35", 700., 500., 60_000., TopRight),
            ("40", 900., 600., 48_000., TopRight),
            ("45", 1000., 600., 60_000., TopRight),
            ("60", 1300., 900., 48_000., TopRight),
            ("75", 1600., 1000., 60_000., TopLeft),
            ("u1_40", 900., 600., 72_000., TopRight),
            ("u1_45", 1000., 600., 72_000., TopRight),
            ("u1_60", 1300., 900., 72_000., TopRight),
            ("u1_75", 1600., 1000., 72_000., TopRight),
        ] {
            let id = format!("omtech_pronto_{model}");
            let preset = presets
                .iter()
                .find(|p| p.id == id)
                .unwrap_or_else(|| panic!("missing {id}"));
            assert!(preset.description.starts_with("Beta."), "{id}");
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, preset);
            validate_profile(&profile).unwrap();
            assert_eq!(profile.firmware_type, "ruida", "{id}");
            assert_eq!(
                profile.preset_version,
                Some(if model == "75" { 3 } else { 2 }),
                "{id}"
            );
            assert_eq!(
                (profile.bed_width_mm, profile.bed_height_mm),
                (width, height),
                "{id}"
            );
            assert_eq!(profile.max_speed_mm_min, speed, "{id}");
            assert_eq!(profile.origin, corner, "{id}");
            assert_eq!(profile.preferred_default_origin, Some(corner), "{id}");
        }
    }

    #[test]
    fn new_lasers_keep_their_controller_and_lens_dimensions() {
        let presets = release_presets();
        for (id, fw, w, h) in [
            ("monport_mega_s", "grbl", 690., 350.),
            ("monport_mega", "grbl", 690., 350.),
            ("monport_mega_lite", "grbl", 690., 350.),
            ("mks_ls_esp32_pro_v22", "grbl", 395., 440.),
            ("wecreat_vision_pro", "grbl", 500., 320.),
            ("creality_cr_laser_falcon_5w", "grbl", 400., 415.),
            ("creality_cr_laser_falcon_7_5w", "grbl", 400., 415.),
            ("creality_cr_laser_falcon_10w", "grbl", 400., 415.),
            ("flux_beambox", "grbl", 400., 375.),
            ("flux_hexa", "grbl", 730., 410.),
            ("flux_beamo", "grbl", 300., 210.),
            ("flux_beambox_pro", "grbl", 600., 375.),
            ("flux_beambox_ii", "grbl", 600., 375.),
            ("monport_reno45_pro", "topwisdom", 400., 300.),
            ("monport_reno65_pro", "topwisdom", 600., 400.),
            ("wecreat_lumos_diode_10w", "grbl", 116., 116.),
            ("commarker_omni_1", "jcz", 150., 150.),
            ("commarker_omni_1_70mm", "jcz", 70., 70.),
        ] {
            let preset = presets.iter().find(|p| p.id == id).unwrap();
            assert_eq!(preset.firmware_type, fw);
            assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (w, h));
            let mut profile = MachineProfile::default();
            if id == "wecreat_vision_pro" || id.starts_with("creality_cr_laser_falcon_") {
                assert!(safe_frame_defaults(preset));
                assert_eq!(
                    preset.description.starts_with("Beta."),
                    id != "wecreat_vision_pro"
                );
            }
            if safe_frame_defaults(preset) {
                profile.laser_on_when_framing = true;
                profile.frame_continuously = true;
                profile.supports_z_moves = true;
                profile.rotary_enabled = true;
                profile.home_on_connect = true;
                profile.enable_laser_offset = true;
                profile.enable_scanning_offset = true;
            }
            apply_preset_fields(&mut profile, preset);
            validate_profile(&profile).unwrap();
            if id.starts_with("commarker_omni_1") {
                assert_eq!(profile.preset_version, Some(3), "{id}");
                assert_eq!(profile.origin, WorkspaceOrigin::TopLeft);
                assert!(profile.galvo.is_some() && profile.swap_xy);
                assert!(preset.description.starts_with("Beta."), "{id}");
                let uv = preset.source_capabilities.as_ref().unwrap();
                assert_eq!(uv.source_kind, "uv");
                assert_eq!(uv.frequency_min_khz, Some(20.0));
                assert_eq!(uv.frequency_max_khz, Some(40.0));
                assert!(
                    preset
                        .advisory_text
                        .as_deref()
                        .unwrap()
                        .contains("correction file")
                );
            }
            if id.starts_with("monport_reno") {
                assert!(
                    preset
                        .description
                        .starts_with("Beta. TopWisdom USB file transfer")
                );
                assert_eq!(profile.origin, WorkspaceOrigin::TopRight);
                assert!(preset.name.ends_with("/ Pro Vision"));
            }
            if id.starts_with("monport_mega") {
                assert!(preset.description.starts_with("Beta."), "{id}");
                assert!(preset.description.contains("USB with manual focus"));
                assert_eq!(preset.origin, WorkspaceOrigin::TopLeft);
                assert_eq!(preset.transfer_mode, TransferMode::Synchronous);
                assert_eq!(preset.s_value_max, 1000);
                assert_eq!(preset.max_speed_mm_min, 30_000.);
                assert!(preset.job_header_gcode.is_empty() && preset.job_footer_gcode.is_empty());
                assert_eq!(profile.preset_version, Some(2));
                assert!(!profile.supports_z_moves);
                assert!(!profile.rotary_enabled);
                assert!(!profile.enable_laser_offset);
                assert!(!profile.enable_scanning_offset);
            }
            if safe_frame_defaults(preset) {
                assert!(!profile.laser_on_when_framing && !profile.frame_continuously);
                assert!(!profile.supports_z_moves && !profile.rotary_enabled);
            }
            if id.starts_with("flux_") {
                assert_eq!(
                    profile.job_header_gcode.contains("M136P5Q1000"),
                    id == "flux_beambox_ii"
                );
                assert_eq!(profile.job_footer_gcode.contains("B34"), flux_bridge(id));
            }
            if id.contains("mega") || id.starts_with("flux_") {
                assert_eq!(profile.default_baud_rate, 230400);
                assert!(!profile.home_on_connect);
            }
        }
    }

    #[test]
    fn ray5_mini_modules_use_their_own_travel_limits() {
        let presets = super::super::laser_catalog::embedded_catalog().declarative_profiles;
        for (id, version, height, modules) in [
            ("longer_ray5_mini", 2, 140., ["2.5W", "3.5W"]),
            ("longer_ray5_minis_5_5w_10w", 1, 120., ["5.5W", "10W"]),
        ] {
            let entry = presets.iter().find(|p| p.id == id).unwrap();
            let preset = declarative_profile_to_preset(entry.clone()).unwrap();
            for module in modules {
                assert!(preset.name.contains(module));
            }
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, &preset);
            validate_profile(&profile).unwrap();
            assert_eq!(profile.preset_version, Some(version));
            assert_eq!(
                (profile.bed_width_mm, profile.bed_height_mm),
                (130., height)
            );
            assert_eq!(profile.default_baud_rate, 115200);
            assert_eq!(profile.s_value_max, 1000);
            assert!(!profile.home_on_connect && !profile.homing_enabled);
        }
    }

    #[test]
    fn falcon2_pro_beta_is_scoped_to_stock_60w_usb() {
        for watts in [22, 40, 60] {
            let p = find_preset(&format!("creality_falcon2_pro_{watts}w")).unwrap();
            assert_eq!(p.description.starts_with("Beta."), watts == 60);
            assert_eq!(p.bed_height_mm, if watts == 60 { 400. } else { 415. });
        }
    }

    #[test]
    fn stock_falcon_a1_beta_is_limited_to_the_usb_10w_model() {
        let preset = find_preset("creality_falcon_a1_10w").unwrap();
        assert!(preset.description.starts_with("Beta."));
        assert_eq!(preset.version, 2);
        assert_eq!(preset.firmware_type, "grbl");
        assert_eq!(preset.default_baud_rate, 115_200);
        assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (381., 305.));
        assert_eq!(preset.s_value_max, 1000);
        assert!(!preset.homing_enabled);
        assert!(preset.job_header_gcode.is_empty() && preset.job_footer_gcode.is_empty());
    }

    #[test]
    fn lasersaur_is_an_explicit_grbl_conversion_with_passive_defaults() {
        let mut profile = MachineProfile {
            home_on_connect: true,
            ..Default::default()
        };
        let preset = find_preset("nortd_lasersaur_grbl").unwrap();
        apply_preset_fields(&mut profile, &preset);
        assert_eq!(preset.firmware_type, "grbl");
        assert_eq!(
            preset.source_capabilities.as_ref().unwrap().source_kind,
            "co2"
        );
        assert_eq!(profile.origin, WorkspaceOrigin::TopLeft);
        assert_eq!((profile.bed_width_mm, profile.bed_height_mm), (1200., 600.));
        assert_eq!(
            (profile.max_speed_mm_min, profile.acceleration_mm_s2),
            (5000., 150.)
        );
        assert!(profile.grbl_use_controller_bed && !profile.home_on_connect);
        assert!(profile.air_assist_on_gcode.is_empty());
        assert!(diff_for_profile(&profile, &preset).is_empty());
        assert!(!profile.laser_on_when_framing && !profile.frame_continuously);
        apply_preset_fields(&mut profile, &find_preset("generic_grbl_diode").unwrap());
        assert_eq!(profile.acceleration_mm_s2, 0.);
    }

    #[test]
    fn catalog_presets_have_unique_ids_and_valid_machine_settings() {
        let mut ids = std::collections::HashSet::new();
        for preset in profile_presets() {
            assert!(
                ids.insert(preset.id.clone()),
                "duplicate preset: {}",
                preset.id
            );
            assert!(!preset.id.is_empty());
            assert!(!preset.name.trim().is_empty(), "{}", preset.id);
            assert!(preset.version > 0, "{}", preset.id);
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, &preset);
            validate_profile(&profile)
                .unwrap_or_else(|error| panic!("invalid preset {}: {}", preset.id, error.message));
            assert_eq!(
                preset.air_assist_on_gcode.trim().is_empty(),
                preset.air_assist_off_gcode.trim().is_empty(),
                "{} must specify both air commands or neither",
                preset.id
            );
            if preset.air_assist_on_gcode.trim().is_empty() {
                assert_eq!(preset.air_assist_on_delay_ms, 0, "{}", preset.id);
            }
        }
    }

    #[test]
    fn blazex_preset_keeps_connection_motion_and_accessories_explicit() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();
        let preset = profile_presets()
            .into_iter()
            .find(|p| p.id == "blazex_m3_10w")
            .unwrap();
        assert_eq!(preset.name, "BlazeX M3 (10W)");
        assert!(
            !profile_preset_diff(&ctx, created.id, &preset.id)
                .unwrap()
                .is_empty()
        );
        let applied = apply_profile_preset(&ctx, created.id, &preset.id).unwrap();
        assert!(applied.applied);
        let mut profile = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
        assert_eq!(profile.preset_id.as_deref(), Some(preset.id.as_ref()));
        assert_eq!(profile.preset_version, Some(preset.version));
        assert!(
            profile_preset_diff(&ctx, created.id, &preset.id)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            (profile.bed_width_mm, profile.bed_height_mm),
            (200.0, 150.0)
        );
        assert_eq!(profile.s_value_max, 1000);
        assert!(profile.homing_enabled);
        assert!(!profile.home_on_connect);
        assert!(!profile.supports_z_moves);
        assert_eq!(profile.origin, WorkspaceOrigin::BottomLeft);
        assert!(profile.air_assist_on_gcode.is_empty());
        assert!(profile.air_assist_off_gcode.is_empty());
        profile.home_on_connect = true;
        apply_preset_fields(&mut profile, &preset);
        assert!(
            profile.home_on_connect,
            "reapplying a preset must preserve the owner's preference"
        );
        assert!(!portable_profile(profile).home_on_connect);
    }

    #[test]
    fn applying_grbl_presets_retains_connected_controller_power_scale() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let active = save_profile(&ctx, sample_input()).unwrap();
        set_active_profile(&ctx, Some(active.id)).unwrap();
        install_grbl_session_with_info(&ctx, &["Grbl 1.1h ['$' for help]", "$30=255", "ok"]);

        for preset_id in [
            "algolaser_alpha_mk2_20w",
            "acmer_p1_s_pro_6w",
            "acmer_p1_s_pro_10w",
            "acmer_p2_10w",
            "acmer_p2_20w",
            "acmer_p2_33w",
            "acmer_s2_pro_36w",
            "acmer_s2_pro_48w",
            "creality_falcon_a1_10w",
            "creality_falcon2_pro_22w",
            "creality_falcon2_pro_40w",
            "creality_falcon2_pro_60w",
            "longer_ray5_10w",
            "ortur_lm2_pro_s2",
            "ortur_lm3_10w",
            "ortur_lm3_20w",
            "ortur_lm3_40w",
            "ortur_lm3_le_10w",
            "aufero_laser_1",
            "aufero_laser_2",
            "atomstack_a10_pro_v2",
            "atomstack_a20_pro_v2",
            "atomstack_a40_pro_v2",
            "creality_cr_laser_falcon_5w",
            "creality_cr_laser_falcon_7_5w",
            "creality_cr_laser_falcon_10w",
            "creality_falcon2_12w",
            "creality_falcon2_22w",
            "creality_falcon2_40w",
            "creality_falcon_pro_10w",
            "creality_falcon_a1c_5w",
            "creality_falcon_a1c_10w",
            "creality_falcon_a1_pro_20w",
            "sculpfun_s10",
            "sculpfun_s30_5w",
            "sculpfun_s30_ultra_11w",
            "sculpfun_s30_ultra_22w",
            "sculpfun_s30_ultra_33w",
            "twotrees_tts_55",
            "twotrees_tts_55_pro",
            "twotrees_tts_10_pro",
            "twotrees_tts_20_pro",
            "twotrees_ts2_10w",
            "twotrees_ts2_20w",
            "twotrees_tt_2_5",
            "twotrees_tt_5_5",
            "twotrees_tt_50",
            "twotrees_tts_25",
            "twotrees_tts_10",
            "twotrees_ts1_mini",
            "twotrees_ts2_40w",
            "twotrees_ts2_20w_max",
            "twotrees_ts2_40w_max",
            "twotrees_ts3_10w",
            "longer_ray5_5w",
            "longer_ray5_20w",
            "longer_ray5_40w",
            "longer_b1_20w",
            "longer_b1_30w",
            "longer_b1_40w",
            "longer_nano_6w",
            "longer_nano_pro_12w",
            "longer_nano_duo_450nm",
            "longer_nano_duo_1064nm",
            "twotrees_tt_5_5s",
        ]
        .into_iter()
        .chain(ATOMSTACK_PRESET_CASES.iter().map(|case| case.0))
        .chain(ARTILUME_PRESET_CASES.iter().map(|case| case.0))
        .chain(MONPORT_PRESET_IDS.iter().copied())
        .chain(USB_FRAME_CASES.iter().map(|&(id, ..)| id))
        .chain(ALGOLASER_MECPOW_CASES.iter().map(|&(id, ..)| id))
        .chain(ORTUR_PRESET_CASES.iter().map(|&(id, ..)| id))
        {
            let diff = profile_preset_diff(&ctx, active.id, preset_id).unwrap();
            let power_change = diff.iter().find(|change| change.field == "s_value_max");
            if let Some(change) = power_change {
                assert_eq!(change.new, json!(255));
            }
            let applied = apply_profile_preset(&ctx, active.id, preset_id).unwrap();
            assert_eq!(applied.diff, diff);
            assert_eq!(applied.profile.s_value_max, 255);
            assert!(
                profile_preset_diff(&ctx, active.id, preset_id)
                    .unwrap()
                    .is_empty()
            );
        }

        let inactive = save_profile(&ctx, sample_input()).unwrap();
        let applied = apply_profile_preset(&ctx, inactive.id, "twotrees_tt_5_5s").unwrap();
        assert_eq!(applied.profile.s_value_max, 1000);
        assert_eq!(
            get_profile(&ctx, ProfileLookup::Id(active.id))
                .unwrap()
                .s_value_max,
            255
        );

        install_grbl_session_with_info(&ctx, &["Grbl 1.1h ['$' for help]", "$30=0", "ok"]);
        let applied = apply_profile_preset(&ctx, active.id, "twotrees_tt_5_5s").unwrap();
        assert_eq!(applied.profile.s_value_max, 1000);
    }

    #[test]
    fn d1_presets_preview_and_clear_inherited_accessories_and_offsets() {
        for (id, width, height, expect_constant_power) in [
            ("xtool_d1_5w_10w_wifi", 432.0, 406.0, false),
            ("xtool_d1_pro_5w_10w_wifi", 430.0, 400.0, false),
            ("xtool_d1_pro_20w_wifi", 430.0, 390.0, false),
            ("xtool_d1_pro_40w_wifi", 430.0, 348.0, false),
            ("xtool_d1_pro_ir_wifi", 430.0, 400.0, true),
            ("xtool_d1_5w_10w_usb", 432.0, 406.0, false),
            ("xtool_d1_pro_5w_10w_usb", 430.0, 400.0, false),
            ("xtool_d1_pro_20w_usb", 430.0, 390.0, false),
            ("xtool_d1_pro_40w_usb", 430.0, 348.0, false),
            ("xtool_d1_pro_ir_usb", 430.0, 400.0, true),
        ] {
            let preset = find_preset(id).unwrap();
            assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (width, height));
            assert_eq!(preset.firmware_type, "xtool_d1");
            assert_eq!(preset.s_value_max, 1000);
            assert_eq!(preset.use_constant_power, expect_constant_power, "{id}");
            let advisory = preset.advisory_text.as_deref().unwrap();
            assert!(
                advisory.contains("Rotary and extension frames are not supported"),
                "{id}: {advisory}"
            );
            if expect_constant_power {
                assert!(advisory.contains("1064 nm"), "{id}: {advisory}");
                assert!(advisory.contains("Constant Power (M3)"), "{id}: {advisory}");
            } else {
                assert!(advisory.contains("-16 mm X"), "{id}: {advisory}");
                assert!(advisory.contains("-21 mm Y"), "{id}: {advisory}");
            }
            let mut profile = MachineProfile {
                enable_laser_offset: true,
                enable_scanning_offset: true,
                rotary_enabled: true,
                supports_z_moves: true,
                home_on_connect: true,
                ..Default::default()
            };
            let diff = diff_for_profile(&profile, &preset);
            for field in [
                "enable_laser_offset",
                "enable_scanning_offset",
                "rotary_enabled",
                "supports_z_moves",
                "home_on_connect",
            ] {
                assert!(
                    diff.iter()
                        .any(|change| change.field == field && change.new == false),
                    "{id}: {field}"
                );
            }
            apply_preset_fields(&mut profile, &preset);
            assert!(diff_for_profile(&profile, &preset).is_empty());
            assert!(
                !profile.enable_laser_offset
                    && !profile.enable_scanning_offset
                    && !profile.rotary_enabled
                    && !profile.supports_z_moves
                    && !profile.home_on_connect
            );
            assert_eq!(profile.use_constant_power, expect_constant_power, "{id}");
            assert_eq!(profile.origin, WorkspaceOrigin::TopLeft);
            assert!(profile.air_assist_on_gcode.is_empty() && profile.job_header_gcode.is_empty());
        }
    }

    #[test]
    fn the_xtool_s1_infrared_preset_stays_experimental_without_start_commands() {
        let preset = find_preset("xtool_s1_2w_ir").unwrap();
        assert_eq!(preset.name, "xTool S1 (2W 1064nm IR, USB)");
        assert!(preset.description.starts_with("Experimental"));
        assert!(preset.description.contains("Physical testing pending"));
        assert_eq!(preset.firmware_type, "grbl");
        assert_eq!(preset.default_baud_rate, 115_200);
        assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (470.0, 305.0));
        assert_eq!(preset.origin, WorkspaceOrigin::TopLeft);
        assert_eq!(
            preset.preferred_default_origin,
            Some(WorkspaceOrigin::TopLeft)
        );
        assert_eq!(preset.s_value_max, 1000);
        assert_eq!(preset.transfer_mode, TransferMode::Synchronous);
        assert!(!preset.homing_enabled);
        assert!(preset.use_constant_power);
        assert!(preset.job_header_gcode.is_empty());
        assert!(preset.job_footer_gcode.is_empty());

        let advisory = preset.advisory_text.as_deref().unwrap();
        assert!(advisory.contains("1064 nm"), "{advisory}");
        assert!(advisory.contains("470 × 305 mm"), "{advisory}");
        assert!(advisory.contains("$L"), "{advisory}");
        assert!(advisory.contains("M110 X1Y1Z1"), "{advisory}");

        let (profile, project, gcode) =
            rectangle_job_for_preset("xtool_s1_2w_ir", WorkspaceOrigin::TopLeft);
        assert_eq!(profile.transfer_mode, TransferMode::Synchronous);
        assert!(profile.use_constant_power);
        assert_eq!(
            (
                project.workspace.bed_width_mm,
                project.workspace.bed_height_mm
            ),
            (470.0, 305.0)
        );
        assert_eq!(&gcode[..3], ["G90", "G21", "M5"]);
        assert!(
            gcode.iter().any(|line| line.starts_with("M3 S")),
            "expected constant power M3 in S1 2W IR G-code: {gcode:?}"
        );
        assert!(gcode.iter().any(|line| line.starts_with("G1")));
        assert_eq!(gcode.last().map(String::as_str), Some("M5"));
    }

    #[test]
    fn xtool_s1_diode_presets_start_each_job_with_the_setup_commands() {
        for (id, name) in [
            ("xtool_s1_10w", "xTool S1 (10W, USB)"),
            ("xtool_s1_20w", "xTool S1 (20W, USB)"),
            ("xtool_s1_40w", "xTool S1 (40W, USB)"),
        ] {
            let preset = find_preset(id).unwrap();
            assert_eq!(preset.name, name);
            assert_eq!(preset.version, 2, "{id}");
            assert!(!preset.description.contains("xperimental"), "{id}");
            assert!(
                preset.description.contains("Physical testing pending"),
                "{id}"
            );
            assert_eq!(preset.firmware_type, "grbl", "{id}");
            assert_eq!(preset.default_baud_rate, 115_200, "{id}");
            assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (498.0, 319.0));
            assert_eq!(preset.origin, WorkspaceOrigin::TopLeft, "{id}");
            assert_eq!(
                preset.preferred_default_origin,
                Some(WorkspaceOrigin::TopLeft),
                "{id}"
            );
            assert_eq!(preset.s_value_max, 1000, "{id}");
            assert_eq!(preset.transfer_mode, TransferMode::Synchronous, "{id}");
            assert!(!preset.homing_enabled && !preset.use_constant_power, "{id}");
            assert!(preset.air_assist_on_gcode.is_empty(), "{id}");
            assert!(preset.air_assist_off_gcode.is_empty(), "{id}");
            assert_eq!(
                preset.job_header_gcode,
                beambench_core::machine_profile::XTOOL_S1_START_HEADER,
                "{id}"
            );
            assert!(preset.job_footer_gcode.is_empty(), "{id}");

            let advisory = preset.advisory_text.as_deref().unwrap();
            assert!(!advisory.contains("xperimental"), "{id}: {advisory}");
            assert!(!advisory.contains("Header"), "{id}: {advisory}");
            assert!(advisory.contains("low-power test"), "{id}: {advisory}");
            assert!(advisory.contains("one line at a time"), "{id}: {advisory}");
            assert!(advisory.contains("115200 baud"), "{id}: {advisory}");

            let (profile, project, gcode) = rectangle_job_for_preset(id, WorkspaceOrigin::TopLeft);
            assert_eq!(profile.transfer_mode, TransferMode::Synchronous, "{id}");
            assert_eq!(
                (
                    project.workspace.bed_width_mm,
                    project.workspace.bed_height_mm
                ),
                (498.0, 319.0),
                "{id}"
            );
            assert_eq!(
                &gcode[..8],
                [
                    "$L",
                    "G90",
                    "G21",
                    "M5",
                    "M109 S1",
                    "M96 S0",
                    "M110 X1Y1Z1",
                    "M7 S1"
                ],
                "{id}"
            );
            assert!(
                gcode.iter().any(|line| line.starts_with("G1")),
                "{id}: {gcode:?}"
            );
            assert_eq!(gcode.last().map(String::as_str), Some("M5"), "{id}");
            for forbidden in ["M7", "M8", "M9", "$H"] {
                assert!(
                    gcode.iter().all(|line| line != forbidden),
                    "{id}: unexpected {forbidden}"
                );
            }
        }
    }

    #[test]
    fn documented_diode_presets_apply_stock_settings_and_generate_grbl_output() {
        use beambench_core::layer::{Layer, OperationType};
        use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
        use beambench_grbl::generate_gcode;
        use beambench_planner::build_plan;

        for (preset_id, width, height, max_speed, air_on, constant_power, homing) in [
            ("sculpfun_s9", 410.0, 415.0, 3000.0, "", false, false),
            (
                "sculpfun_s30_pro_10w",
                380.0,
                385.0,
                6000.0,
                "M8",
                false,
                false,
            ),
            (
                "creality_falcon_a1_10w",
                381.0,
                305.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon2_pro_22w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon2_pro_40w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon2_pro_60w",
                400.0,
                400.0,
                6000.0,
                "",
                false,
                false,
            ),
            ("longer_ray5_10w", 400.0, 400.0, 6000.0, "", false, false),
            ("twotrees_tt_5_5s", 300.0, 300.0, 3000.0, "", true, false),
            ("longer_ray5_5w", 400.0, 400.0, 6000.0, "", false, false),
            ("longer_ray5_20w", 375.0, 365.0, 6000.0, "", false, false),
            ("longer_ray5_40w", 385.0, 385.0, 6000.0, "", true, false),
            ("longer_b1_20w", 450.0, 440.0, 6000.0, "M8", false, true),
            ("longer_b1_30w", 450.0, 440.0, 6000.0, "M8", false, true),
            ("longer_b1_40w", 450.0, 440.0, 6000.0, "M8", false, true),
            ("ortur_lm2_pro_s2", 400.0, 400.0, 6000.0, "", false, false),
            ("ortur_lm3_10w", 400.0, 400.0, 6000.0, "", false, false),
            ("ortur_lm3_20w", 400.0, 380.0, 6000.0, "", false, false),
            ("ortur_lm3_40w", 400.0, 380.0, 6000.0, "", false, false),
            ("ortur_lm3_le_10w", 400.0, 400.0, 6000.0, "", false, false),
            ("aufero_laser_1", 180.0, 180.0, 3000.0, "", false, false),
            ("aufero_laser_2", 390.0, 390.0, 6000.0, "", false, false),
            (
                "atomstack_a10_pro_v2",
                400.0,
                365.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "atomstack_a20_pro_v2",
                400.0,
                365.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "atomstack_a40_pro_v2",
                385.0,
                400.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_cr_laser_falcon_5w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_cr_laser_falcon_7_5w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_cr_laser_falcon_10w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon2_12w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon2_22w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon2_40w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon_pro_10w",
                400.0,
                415.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon_a1c_5w",
                150.0,
                150.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon_a1c_10w",
                150.0,
                150.0,
                6000.0,
                "",
                false,
                false,
            ),
            (
                "creality_falcon_a1_pro_20w",
                358.0,
                268.0,
                6000.0,
                "",
                false,
                false,
            ),
            ("sculpfun_s10", 385.0, 385.0, 3000.0, "", true, false),
            ("sculpfun_s30_5w", 380.0, 385.0, 6000.0, "M8", false, false),
            (
                "sculpfun_s30_ultra_11w",
                590.0,
                595.0,
                6000.0,
                "M8",
                false,
                false,
            ),
            (
                "sculpfun_s30_ultra_22w",
                590.0,
                595.0,
                6000.0,
                "M8",
                false,
                false,
            ),
            (
                "sculpfun_s30_ultra_33w",
                590.0,
                595.0,
                6000.0,
                "M8",
                false,
                false,
            ),
            ("twotrees_tts_55", 300.0, 300.0, 6000.0, "", true, false),
            ("twotrees_tts_55_pro", 300.0, 300.0, 6000.0, "", true, false),
            ("twotrees_tts_10_pro", 300.0, 300.0, 6000.0, "", true, false),
            ("twotrees_tts_20_pro", 418.0, 418.0, 6000.0, "", true, false),
            ("twotrees_ts2_10w", 450.0, 450.0, 6000.0, "", true, false),
            ("twotrees_ts2_20w", 410.0, 410.0, 6000.0, "", true, false),
            ("twotrees_tt_2_5", 390.0, 320.0, 3000.0, "", true, false),
            ("twotrees_tt_5_5", 390.0, 320.0, 3000.0, "", true, false),
            ("twotrees_tt_50", 380.0, 380.0, 3000.0, "", true, false),
            ("twotrees_tts_25", 300.0, 300.0, 6000.0, "", true, false),
            ("twotrees_tts_10", 300.0, 300.0, 6000.0, "", true, false),
            ("twotrees_ts1_mini", 80.0, 80.0, 3000.0, "", true, false),
            ("twotrees_ts2_40w", 450.0, 410.0, 6000.0, "", true, false),
            (
                "twotrees_ts2_20w_max",
                450.0,
                900.0,
                6000.0,
                "",
                true,
                false,
            ),
            (
                "twotrees_ts2_40w_max",
                450.0,
                900.0,
                6000.0,
                "",
                true,
                false,
            ),
            ("twotrees_ts3_10w", 300.0, 200.0, 6000.0, "", true, false),
            ("acmer_p1_s_pro_6w", 380.0, 370.0, 6000.0, "", false, false),
            ("acmer_p1_s_pro_10w", 380.0, 370.0, 6000.0, "", false, false),
            ("acmer_p2_10w", 420.0, 400.0, 6000.0, "", false, false),
            ("acmer_p2_20w", 420.0, 400.0, 6000.0, "", false, false),
            ("acmer_p2_33w", 420.0, 400.0, 6000.0, "", false, false),
            ("acmer_s2_pro_36w", 400.0, 400.0, 6000.0, "", false, false),
            ("acmer_s2_pro_48w", 400.0, 400.0, 6000.0, "", false, false),
            ("acmer_p3_ir_diode", 400.0, 390.0, 6000.0, "", false, false),
        ] {
            let ctx = ServiceContext::with_settings(AppSettings::default());
            let created = save_profile(&ctx, sample_input()).unwrap();
            set_active_profile(&ctx, Some(created.id)).unwrap();
            let mut project = Project::new("Stock diode setup");
            project.machine_profile_id = Some(created.id);
            project.workspace.origin = WorkspaceOrigin::BottomLeft;
            let mut layer = Layer::new("Line", OperationType::Line);
            layer.primary_entry_mut().air_assist = true;
            layer.primary_entry_mut().power_percent = 25.0;
            let layer_id = layer.id;
            project.layers.push(layer);
            project.add_object(ProjectObject::new(
                "rectangle",
                layer_id,
                Bounds::new(
                    Point2D::new(10.0, height - 20.0),
                    Point2D::new(20.0, height - 10.0),
                ),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 10.0,
                    height: 10.0,
                    corner_radius: 0.0,
                },
            ));
            *ctx.project.lock().unwrap() = Some(project);

            let result = apply_profile_preset(&ctx, created.id, preset_id).unwrap();
            let profile = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
            assert_eq!(profile.preset_id.as_deref(), Some(preset_id));
            let version = if matches!(
                preset_id,
                "creality_falcon_a1_10w" | "creality_falcon2_pro_60w"
            ) || preset_id.starts_with("creality_cr_laser_falcon_")
            {
                2
            } else {
                1
            };
            assert_eq!(profile.preset_version, Some(version), "{preset_id}");
            assert_eq!(profile.firmware_type, "grbl");
            assert_eq!(profile.default_baud_rate, 115_200);
            assert_eq!(profile.bed_width_mm, width);
            assert_eq!(profile.bed_height_mm, height);
            assert_eq!(profile.max_speed_mm_min, max_speed);
            assert_eq!(profile.s_value_max, 1000);
            assert_eq!(profile.origin, WorkspaceOrigin::BottomLeft);
            assert_eq!(profile.homing_enabled, homing);
            assert!(!profile.home_on_connect);
            assert!(!profile.supports_z_moves);
            assert_eq!(profile.use_constant_power, constant_power);
            assert_eq!(profile.air_assist_on_gcode, air_on);
            assert_eq!(
                profile.air_assist_off_gcode,
                if air_on.is_empty() { "" } else { "M9" }
            );
            assert!(
                result.diff.iter().any(|change| {
                    change.field == "air_assist_on_gcode" && change.new == air_on
                })
            );
            assert!(
                profile_preset_diff(&ctx, created.id, preset_id)
                    .unwrap()
                    .is_empty()
            );

            let project = ctx.project.lock().unwrap().as_ref().unwrap().clone();
            assert_eq!(project.workspace.bed_width_mm, width);
            assert_eq!(project.workspace.bed_height_mm, height);
            let plan = build_plan(&project).unwrap();
            let mut config =
                super::super::output::build_gcode_config(&project.optimization, &profile);
            super::super::output::apply_project_gcode_metadata(&mut config, &project);
            assert!(!config.air_assist_cut_entry_ids.is_empty());
            let gcode = generate_gcode(&plan, &config).unwrap();
            assert!(
                gcode.iter().any(|line| line.starts_with(if constant_power {
                    "M3 S250"
                } else {
                    "M4 S250"
                })),
                "{gcode:?}"
            );
            assert!(
                gcode.iter().any(|line| line.contains("Y10.000")),
                "{gcode:?}"
            );
            assert!(
                gcode.iter().any(|line| line.contains("Y20.000")),
                "{gcode:?}"
            );
            assert!(gcode.iter().any(|line| line == "M5"));
            assert!(
                gcode
                    .iter()
                    .all(|line| !matches!(line.as_str(), "M7" | "$H"))
            );
            if air_on.is_empty() {
                assert!(
                    gcode
                        .iter()
                        .all(|line| !matches!(line.as_str(), "M8" | "M9"))
                );
            } else {
                let on = gcode.iter().position(|line| line == "M8").unwrap();
                let off = gcode.iter().rposition(|line| line == "M9").unwrap();
                assert!(off > on, "{gcode:?}");
                let mut project_without_air = project.clone();
                project_without_air.layers[0].primary_entry_mut().air_assist = false;
                super::super::output::apply_project_gcode_metadata(
                    &mut config,
                    &project_without_air,
                );
                let without_air = generate_gcode(&plan, &config).unwrap();
                assert!(without_air.iter().all(|line| line != "M8"));
            }
        }
    }

    #[test]
    fn laserpecker_presets_match_the_published_device_profiles() {
        let presets = profile_presets();
        let cases = [
            ("laserpecker_lx1", 460_800, 400.0, 420.0, 255, ""),
            ("laserpecker_lx1_max", 460_800, 400.0, 800.0, 1000, ""),
            (
                "laserpecker_lx2",
                115_200,
                500.0,
                305.0,
                1000,
                "START_PRINT",
            ),
            ("laserpecker_lp2_plus", 460_800, 100.0, 100.0, 255, "M3030"),
            (
                "laserpecker_lp4_450nm",
                460_800,
                160.0,
                120.0,
                255,
                "M3030\nM3010",
            ),
            (
                "laserpecker_lp4_1064nm",
                460_800,
                160.0,
                120.0,
                255,
                "M3030\nM3011",
            ),
            (
                "laserpecker_lp5_450nm",
                460_800,
                120.0,
                160.0,
                255,
                "M3030\nM3010",
            ),
            (
                "laserpecker_lp5_1064nm",
                460_800,
                120.0,
                160.0,
                255,
                "M3030\nM3011",
            ),
        ];

        for (id, baud, width, height, s_max, header) in cases {
            let preset = presets.iter().find(|preset| preset.id == id).unwrap();
            assert_eq!(preset.default_baud_rate, baud, "{id}");
            assert_eq!(preset.bed_width_mm, width, "{id}");
            assert_eq!(preset.bed_height_mm, height, "{id}");
            assert_eq!(preset.s_value_max, s_max, "{id}");
            assert_eq!(preset.job_header_gcode, header, "{id}");
            assert_eq!(preset.origin, WorkspaceOrigin::TopLeft, "{id}");
            assert_eq!(
                preset.preferred_default_origin,
                Some(WorkspaceOrigin::TopLeft),
                "{id}"
            );
        }
    }

    #[test]
    fn acmer_s2_preset_matches_published_grbl_defaults() {
        let preset = profile_presets()
            .into_iter()
            .find(|preset| preset.id == "acmer_s2")
            .unwrap();

        assert_eq!(preset.default_baud_rate, 115_200);
        assert_eq!(preset.bed_width_mm, 300.0);
        assert_eq!(preset.bed_height_mm, 300.0);
        assert_eq!(preset.max_speed_mm_min, 10_000.0);
        assert_eq!(preset.s_value_max, 1_000);
        assert_eq!(preset.origin, WorkspaceOrigin::BottomLeft);
        assert_eq!(
            preset.preferred_default_origin,
            Some(WorkspaceOrigin::BottomLeft)
        );
    }

    #[test]
    fn longer_nano_presets_match_the_published_device_settings() {
        let presets = profile_presets();
        for (id, name) in [
            ("longer_nano_6w", "Longer Nano 6W"),
            ("longer_nano_pro_12w", "Longer Nano Pro 12W"),
        ] {
            let preset = presets.iter().find(|preset| preset.id == id).unwrap();
            assert_eq!(preset.name, name);
            assert!(!preset.description.starts_with("Experimental"), "{id}");
            assert!(
                preset.description.contains("Physical testing pending"),
                "{id}"
            );
            assert_eq!(preset.firmware_type, "grbl", "{id}");
            assert_eq!(preset.default_baud_rate, 921_600, "{id}");
            assert_eq!(preset.bed_width_mm, 100.0, "{id}");
            assert_eq!(preset.bed_height_mm, 100.0, "{id}");
            assert_eq!(preset.s_value_max, 1000, "{id}");
            assert_eq!(preset.max_power_percent, 100.0, "{id}");
            assert!(preset.use_constant_power, "{id}");
            assert!(!preset.homing_enabled, "{id}");
            assert_eq!(preset.origin, WorkspaceOrigin::BottomLeft, "{id}");
            assert_eq!(
                preset.preferred_default_origin,
                Some(WorkspaceOrigin::BottomLeft),
                "{id}"
            );
            assert_eq!(preset.job_header_gcode, "$nano/work/mode=1", "{id}");
            assert_eq!(preset.job_footer_gcode, "", "{id}");
            assert_eq!(preset.air_assist_on_gcode, "", "{id}");
            assert_eq!(preset.transfer_mode, TransferMode::Buffered, "{id}");
            let advisory = preset.advisory_text.as_deref().unwrap();
            for fact in [
                "100 x 100 mm",
                "S1000",
                "921600",
                "$nano/work/mode=1",
                "0.06",
                "0.09",
            ] {
                assert!(advisory.contains(fact), "{id}: {fact}");
            }
        }
    }

    #[test]
    fn importing_an_old_stock_nano_duo_profile_updates_the_source_selection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("duo.bbprofile");
        let original = MachineProfile {
            name: "Nano Duo".into(),
            preset_id: Some("longer_nano_duo_1064nm".into()),
            preset_version: Some(1),
            job_header_gcode: "$nano/work/mode=1\r\n$nano/laser/type=red\r\n".into(),
            ..Default::default()
        };
        write_test_profile_file(&path, &test_profile_payload(original));
        let profile = read_portable_machine_profile(&path).unwrap().profile;
        assert_eq!(profile.job_header_gcode, "$nano/work/mode=1\nT1M6");
        assert_eq!(profile.preset_version, Some(2));
    }

    #[test]
    fn longer_nano_duo_presets_differ_only_in_the_laser_they_select() {
        let presets = profile_presets();
        let find = |id: &str| presets.iter().find(|preset| preset.id == id).unwrap();
        let blue = find("longer_nano_duo_450nm");
        let infrared = find("longer_nano_duo_1064nm");
        assert_eq!(blue.name, "Longer Nano Duo - 450 nm");
        assert_eq!(infrared.name, "Longer Nano Duo - 1064 nm");
        assert_eq!(blue.job_header_gcode, "$nano/work/mode=1\nT0M6");
        assert_eq!(infrared.job_header_gcode, "$nano/work/mode=1\nT1M6");

        for preset in [blue, infrared] {
            let id = preset.id.as_ref();
            assert_eq!(preset.version, 2, "{id}");
            assert!(preset.description.starts_with("Experimental"), "{id}");
            assert_eq!(preset.firmware_type, "grbl", "{id}");
            assert_eq!(preset.default_baud_rate, 921_600, "{id}");
            assert_eq!(preset.bed_width_mm, 160.0, "{id}");
            assert_eq!(preset.bed_height_mm, 140.0, "{id}");
            assert_eq!(preset.s_value_max, 1000, "{id}");
            assert_eq!(preset.max_power_percent, 100.0, "{id}");
            assert!(preset.use_constant_power, "{id}");
            assert!(!preset.homing_enabled, "{id}");
            assert_eq!(preset.origin, WorkspaceOrigin::BottomLeft, "{id}");
            assert_eq!(
                preset.preferred_default_origin,
                Some(WorkspaceOrigin::BottomLeft),
                "{id}"
            );
            assert_eq!(preset.job_footer_gcode, "", "{id}");
            assert_eq!(preset.air_assist_on_gcode, "", "{id}");
            assert_eq!(preset.transfer_mode, TransferMode::Buffered, "{id}");
            let advisory = preset.advisory_text.as_deref().unwrap();
            for fact in [
                "160 x 140 mm",
                "S1000",
                "921600",
                "$nano/work/mode=1",
                "has not been confirmed on a machine",
                "450 nm and 1064 nm",
            ] {
                assert!(advisory.contains(fact), "{id}: {fact}");
            }
        }

        let blue_advisory = blue.advisory_text.as_deref().unwrap();
        let infrared_advisory = infrared.advisory_text.as_deref().unwrap();
        assert!(blue_advisory.contains("T0M6"));
        assert!(!blue_advisory.contains("T1M6"));
        assert!(infrared_advisory.contains("T1M6"));
        assert!(!infrared_advisory.contains("T0M6"));
        assert!(infrared_advisory.contains("The infrared beam is invisible."));
    }

    /// (preset, name, baud, bed, origin, max speed, line by line, the lines
    /// every job starts with, the other source's selection)
    #[allow(clippy::type_complexity)]
    const SELECTABLE_SOURCE_CASES: &[(
        &str,
        &str,
        u32,
        f64,
        WorkspaceOrigin,
        f64,
        bool,
        &[&str],
        &str,
    )] = &[
        (
            "creality_falcon_t1c_450nm",
            "Creality Falcon T1C - 450 nm",
            115_200,
            120.0,
            WorkspaceOrigin::BottomLeft,
            390_000.0,
            false,
            &["M500 D12"],
            "M500 D11",
        ),
        (
            "creality_falcon_t1c_1030nm",
            "Creality Falcon T1C - 1030 nm",
            115_200,
            120.0,
            WorkspaceOrigin::BottomLeft,
            390_000.0,
            false,
            &["M500 D11"],
            "M500 D12",
        ),
        (
            "wecreat_lumos_455nm",
            "WeCreat Lumos - 455 nm",
            1_000_000,
            116.0,
            WorkspaceOrigin::TopLeft,
            240_000.0,
            true,
            &[
                "M15S1",
                "M16",
                "M57A130B120",
                "M107X-60Y-60",
                "M19S0",
                "M18S1",
            ],
            "M18S0",
        ),
        (
            "wecreat_lumos_1064nm",
            "WeCreat Lumos - 1064 nm",
            1_000_000,
            116.0,
            WorkspaceOrigin::TopLeft,
            240_000.0,
            true,
            &[
                "M15S1",
                "M16",
                "M57A130B120",
                "M107X-60Y-60",
                "M19S0",
                "M18S0",
            ],
            "M18S1",
        ),
    ];

    #[test]
    fn presets_for_a_machine_with_two_sources_differ_only_in_the_laser_they_select() {
        let presets = profile_presets();
        let find = |id: &str| presets.iter().find(|preset| preset.id == id).unwrap();
        for &(id, name, baud, bed, origin, speed, line_by_line, header, other) in
            SELECTABLE_SOURCE_CASES
        {
            let preset = find(id);
            assert_eq!(preset.name, name);
            let expect_experimental = id.starts_with("wecreat_lumos_");
            assert_eq!(
                preset.description.starts_with("Experimental"),
                expect_experimental,
                "{id}"
            );
            assert_eq!(preset.firmware_type, "grbl", "{id}");
            assert_eq!(preset.default_baud_rate, baud, "{id}");
            assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (bed, bed));
            assert_eq!(preset.origin, origin, "{id}");
            assert_eq!(preset.preferred_default_origin, Some(origin), "{id}");
            assert_eq!(preset.max_speed_mm_min, speed, "{id}");
            assert_eq!(preset.s_value_max, 1000, "{id}");
            assert!(!preset.homing_enabled && !preset.use_constant_power, "{id}");
            assert_eq!(
                preset.transfer_mode == TransferMode::Synchronous,
                line_by_line,
                "{id}"
            );
            assert_eq!(preset.job_header_gcode, header.join("\n"), "{id}");
            assert_eq!(preset.air_assist_on_gcode, "", "{id}");
            assert_eq!(preset.job_footer_gcode, "", "{id}");

            let advisory = preset.advisory_text.as_deref().unwrap();
            let selection = header.last().unwrap();
            assert!(advisory.contains(selection), "{id}");
            assert!(!advisory.contains(other), "{id}");
            assert!(advisory.contains("has not been confirmed on a machine"));
            assert!(advisory.contains(&baud.to_string()), "{id}");
            assert_eq!(
                advisory.contains("The infrared beam is invisible."),
                id.ends_with("1030nm") || id.ends_with("1064nm"),
                "{id}"
            );
        }
        // The two sources of one machine share everything but the selection.
        for pair in SELECTABLE_SOURCE_CASES.chunks(2) {
            let (first, second) = (find(pair[0].0), find(pair[1].0));
            assert_eq!(first.description, second.description);
            assert_ne!(first.job_header_gcode, second.job_header_gcode);
        }
    }

    /// Applies a preset to a fresh profile and generates the job for one
    /// small rectangle, the way a user's first job would be.
    fn rectangle_job_for_preset(
        preset_id: &str,
        origin: WorkspaceOrigin,
    ) -> (MachineProfile, Project, Vec<String>) {
        use beambench_core::layer::{Layer, OperationType};
        use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
        use beambench_grbl::generate_gcode;
        use beambench_planner::build_plan;

        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();
        set_active_profile(&ctx, Some(created.id)).unwrap();
        let mut project = Project::new("Two sources");
        project.machine_profile_id = Some(created.id);
        project.workspace.origin = origin;
        let mut layer = Layer::new("Line", OperationType::Line);
        layer.primary_entry_mut().power_percent = 25.0;
        let layer_id = layer.id;
        project.layers.push(layer);
        project.add_object(ProjectObject::new(
            "rectangle",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        apply_profile_preset(&ctx, created.id, preset_id).unwrap();
        let profile = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
        assert_eq!(profile.preset_id.as_deref(), Some(preset_id));
        assert!(!profile.home_on_connect);
        assert!(
            profile_preset_diff(&ctx, created.id, preset_id)
                .unwrap()
                .is_empty()
        );

        let project = ctx.project.lock().unwrap().as_ref().unwrap().clone();
        let plan = build_plan(&project).unwrap();
        let config = super::super::output::build_gcode_config(&project.optimization, &profile);
        let gcode = generate_gcode(&plan, &config).unwrap();
        (profile, project, gcode)
    }

    #[test]
    fn jobs_for_a_machine_with_two_sources_select_the_laser_before_any_laser_output() {
        for &(preset_id, _, baud, bed, origin, _, _, header, other) in SELECTABLE_SOURCE_CASES {
            let (profile, project, gcode) = rectangle_job_for_preset(preset_id, origin);
            assert_eq!(profile.default_baud_rate, baud);
            assert_eq!(project.workspace.bed_width_mm, bed);
            assert_eq!(project.workspace.bed_height_mm, bed);

            // The start lines arrive in the manufacturer's order, ending with
            // the selection, all before the laser can fire or the head move.
            let first = gcode
                .iter()
                .position(|line| line == header[0])
                .unwrap_or_else(|| panic!("{preset_id}: no {} in {gcode:?}", header[0]));
            let sent: Vec<&str> = gcode[first..first + header.len()]
                .iter()
                .map(String::as_str)
                .collect();
            assert_eq!(sent, header, "{preset_id}");
            let first_output = gcode
                .iter()
                .position(|line| {
                    line.starts_with("M3")
                        || line.starts_with("M4")
                        || line.starts_with("G0")
                        || line.starts_with("G1")
                })
                .unwrap();
            assert!(
                first + header.len() <= first_output,
                "{preset_id}: {gcode:?}"
            );
            assert!(
                gcode.iter().all(|line| line != other),
                "{preset_id}: {gcode:?}"
            );
            assert!(gcode.iter().any(|line| line == "M5"), "{preset_id}");
            for forbidden in ["M7", "M8", "M9", "$H"] {
                assert!(
                    gcode.iter().all(|line| line != forbidden),
                    "{preset_id}: {forbidden}"
                );
            }
        }
    }

    /// (id, name, field, max speed, start lines, the other source's command)
    const XTOOL_F1_CASES: &[(&str, &str, f64, f64, &[&str], &str)] = &[
        (
            "xtool_f1_455nm",
            "xTool F1 - 455 nm (legacy USB, port 8780)",
            115.0,
            240_000.0,
            &["M114S1", "$L", "G90", "G0 F240000"],
            "M114S2",
        ),
        (
            "xtool_f1_1064nm",
            "xTool F1 - 1064 nm (legacy USB, port 8780)",
            115.0,
            240_000.0,
            &["M114S2", "$L", "G90", "G0 F240000"],
            "M114S1",
        ),
        (
            "xtool_f1_ultra_455nm",
            "xTool F1 Ultra - 455 nm (legacy USB, port 8780)",
            220.0,
            600_000.0,
            &["$L", "G90", "G0 F180000", "G21"],
            "G22",
        ),
        (
            "xtool_f1_ultra_1064nm",
            "xTool F1 Ultra - 1064 nm (legacy USB, port 8780)",
            220.0,
            600_000.0,
            &["$L", "G90", "G0 F180000", "G4M1000", "G22"],
            "M114S1",
        ),
    ];
    const XTOOL_F1_END_LINES: [&str; 4] = ["M116A127B127", "G90", "M6", "$P"];

    #[test]
    fn xtool_f1_presets_carry_the_manufacturers_network_settings() {
        let presets = profile_presets();
        for &(id, name, field, speed, header, _) in XTOOL_F1_CASES {
            let preset = presets.iter().find(|preset| preset.id == id).unwrap();
            assert_eq!(preset.name, name);
            assert!(preset.description.starts_with("Experimental"), "{id}");
            assert_eq!(preset.firmware_type, "grbl", "{id}");
            assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (field, field));
            assert_eq!(preset.origin, WorkspaceOrigin::TopLeft, "{id}");
            assert_eq!(
                preset.preferred_default_origin,
                Some(WorkspaceOrigin::TopLeft),
                "{id}"
            );
            assert_eq!(preset.max_speed_mm_min, speed, "{id}");
            assert_eq!(preset.s_value_max, 1000, "{id}");
            assert!(!preset.homing_enabled && !preset.use_constant_power, "{id}");
            assert_eq!(preset.transfer_mode, TransferMode::Buffered, "{id}");
            assert_eq!(preset.job_header_gcode, header.join("\n"), "{id}");
            assert_eq!(
                preset.job_footer_gcode,
                XTOOL_F1_END_LINES.join("\n"),
                "{id}"
            );
            assert_eq!(preset.air_assist_on_gcode, "", "{id}");

            let advisory = preset.advisory_text.as_deref().unwrap();
            for fact in [
                "201.234.3.1, port 8780",
                "Machines with newer firmware refuse this connection.",
                "has not been confirmed on a machine",
                "455 nm and 1064 nm",
            ] {
                assert!(advisory.contains(fact), "{id}: {fact}");
            }
            assert_eq!(
                advisory.contains("The infrared beam is invisible."),
                id.ends_with("1064nm"),
                "{id}"
            );
        }
    }

    #[test]
    fn xtool_f1_jobs_send_the_start_lines_first_and_the_end_lines_last() {
        for &(preset_id, _, field, _, header, other) in XTOOL_F1_CASES {
            let (_, project, gcode) = rectangle_job_for_preset(preset_id, WorkspaceOrigin::TopLeft);
            assert_eq!(project.workspace.bed_width_mm, field);
            assert_eq!(project.workspace.bed_height_mm, field);

            // Around the standard preamble, in the published order, before the
            // laser can fire or the beam move. A `$L` at the very start goes
            // ahead of it.
            let opening = usize::from(header[0] == "$L");
            assert_eq!(
                &gcode[opening..opening + 3],
                ["G90", "G21", "M5"],
                "{preset_id}"
            );
            let sent: Vec<&str> = gcode[..opening]
                .iter()
                .chain(&gcode[opening + 3..3 + header.len()])
                .map(String::as_str)
                .collect();
            assert_eq!(sent, header, "{preset_id}");
            let job = &gcode[3 + header.len()..];
            assert!(
                job.iter().any(|line| line.starts_with("G1")),
                "{preset_id}: {gcode:?}"
            );
            // Nothing later undoes the selection.
            for undo in [other, "G21", "G22", "M114S1", "M114S2"] {
                assert!(
                    job.iter().all(|line| line != undo),
                    "{preset_id}: {undo} in {job:?}"
                );
            }

            // The end lines close the job, followed only by laser off.
            let tail: Vec<&str> = gcode[gcode.len() - 5..]
                .iter()
                .map(String::as_str)
                .collect();
            assert_eq!(&tail[..4], XTOOL_F1_END_LINES, "{preset_id}");
            assert_eq!(tail[4], "M5", "{preset_id}");
            for forbidden in ["M7", "M8", "M9", "$H"] {
                assert!(
                    gcode.iter().all(|line| line != forbidden),
                    "{preset_id}: {forbidden}"
                );
            }
        }
    }

    #[test]
    fn machines_whose_laser_is_chosen_on_the_machine_say_so() {
        let presets = profile_presets();
        for (id, baud, control) in [
            (
                "atomstack_kraft_dual_20w_ir",
                460_800,
                "Laser mode button on the machine",
            ),
            ("acmer_p3_ir_diode", 115_200, "switch on the laser head"),
        ] {
            let preset = presets.iter().find(|preset| preset.id == id).unwrap();
            assert_eq!(preset.default_baud_rate, baud, "{id}");
            // Nothing is sent to pick a source.
            assert_eq!(preset.job_header_gcode, "", "{id}");
            let advisory = preset.advisory_text.as_deref().unwrap();
            for fact in [
                control,
                "Beam Bench does not switch it.",
                "The infrared beam is invisible.",
                "eye protection rated for both lasers",
            ] {
                assert!(advisory.contains(fact), "{id}: {fact}");
            }
        }
    }

    #[test]
    fn longer_nano_duo_jobs_select_mode_and_laser_before_any_laser_output() {
        use beambench_core::layer::{Layer, OperationType};
        use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
        use beambench_grbl::generate_gcode;
        use beambench_planner::build_plan;

        for (preset_id, selected, other) in [
            ("longer_nano_duo_450nm", "T0M6", "T1M6"),
            ("longer_nano_duo_1064nm", "T1M6", "T0M6"),
        ] {
            let ctx = ServiceContext::with_settings(AppSettings::default());
            let created = save_profile(&ctx, sample_input()).unwrap();
            set_active_profile(&ctx, Some(created.id)).unwrap();
            let mut project = Project::new("Nano Duo engraving");
            project.machine_profile_id = Some(created.id);
            project.workspace.origin = WorkspaceOrigin::BottomLeft;
            let mut layer = Layer::new("Line", OperationType::Line);
            layer.primary_entry_mut().power_percent = 25.0;
            let layer_id = layer.id;
            project.layers.push(layer);
            project.add_object(ProjectObject::new(
                "rectangle",
                layer_id,
                Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 10.0,
                    height: 10.0,
                    corner_radius: 0.0,
                },
            ));
            *ctx.project.lock().unwrap() = Some(project);

            apply_profile_preset(&ctx, created.id, preset_id).unwrap();
            let profile = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
            assert_eq!(profile.preset_id.as_deref(), Some(preset_id));
            assert_eq!(profile.default_baud_rate, 921_600);
            assert!(!profile.home_on_connect);
            assert!(
                profile_preset_diff(&ctx, created.id, preset_id)
                    .unwrap()
                    .is_empty()
            );

            let project = ctx.project.lock().unwrap().as_ref().unwrap().clone();
            assert_eq!(project.workspace.bed_width_mm, 160.0);
            assert_eq!(project.workspace.bed_height_mm, 140.0);
            let plan = build_plan(&project).unwrap();
            let config = super::super::output::build_gcode_config(&project.optimization, &profile);
            let gcode = generate_gcode(&plan, &config).unwrap();

            let frame = beambench_planner::build_frame_plan(&plan.bounds, 0.0, 1200.0);
            let frame_lines = generate_gcode(&frame, &config).unwrap();
            assert_eq!(
                &gcode[..6],
                ["G90", "G21", "M5", "$nano/work/mode=1", "M98", selected]
            );
            assert!(gcode.ends_with(&["M5".to_owned(), "M99".to_owned()]));
            assert_eq!(
                &frame_lines[..5],
                ["G90", "G21", "M5", "$nano/work/mode=1", selected]
            );
            for command in ["M98", "M99"] {
                assert_eq!(gcode.iter().filter(|l| *l == command).count(), 1);
                assert!(!frame_lines.iter().any(|l| l == command));
            }
            for lines in [&gcode, &frame_lines] {
                assert!(!lines.iter().any(|l| l.starts_with("G4D")));
                assert!(
                    lines
                        .iter()
                        .all(|l| l != other && !l.starts_with("$nano/laser/"))
                );
                assert_eq!(lines.iter().filter(|l| *l == selected).count(), 1);
            }
            assert!(
                gcode.iter().any(|line| line.starts_with("M3 S250")),
                "{preset_id}: {gcode:?}"
            );
            assert!(
                gcode.iter().all(|line| !line.starts_with("M4")),
                "{preset_id}: {gcode:?}"
            );
            assert!(gcode.iter().any(|line| line == "M5"), "{preset_id}");
            for forbidden in ["M7", "M8", "M9", "$H"] {
                assert!(
                    gcode
                        .iter()
                        .all(|line| line.split_whitespace().next() != Some(forbidden)),
                    "{preset_id}: {forbidden} in {gcode:?}"
                );
            }
        }
    }

    #[test]
    fn longer_nano_jobs_select_engraving_mode_before_any_laser_output() {
        use beambench_core::layer::{Layer, OperationType};
        use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
        use beambench_grbl::generate_gcode;
        use beambench_planner::build_plan;

        for preset_id in ["longer_nano_6w", "longer_nano_pro_12w"] {
            let ctx = ServiceContext::with_settings(AppSettings::default());
            let created = save_profile(&ctx, sample_input()).unwrap();
            set_active_profile(&ctx, Some(created.id)).unwrap();
            let mut project = Project::new("Nano engraving");
            project.machine_profile_id = Some(created.id);
            project.workspace.origin = WorkspaceOrigin::BottomLeft;
            let mut layer = Layer::new("Line", OperationType::Line);
            layer.primary_entry_mut().power_percent = 25.0;
            let layer_id = layer.id;
            project.layers.push(layer);
            project.add_object(ProjectObject::new(
                "rectangle",
                layer_id,
                Bounds::new(Point2D::new(10.0, 80.0), Point2D::new(20.0, 90.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 10.0,
                    height: 10.0,
                    corner_radius: 0.0,
                },
            ));
            *ctx.project.lock().unwrap() = Some(project);

            apply_profile_preset(&ctx, created.id, preset_id).unwrap();
            let profile = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
            assert_eq!(profile.preset_id.as_deref(), Some(preset_id));
            assert_eq!(profile.default_baud_rate, 921_600);
            assert_eq!(profile.origin, WorkspaceOrigin::BottomLeft);
            assert!(!profile.home_on_connect);
            assert!(
                profile_preset_diff(&ctx, created.id, preset_id)
                    .unwrap()
                    .is_empty()
            );

            let project = ctx.project.lock().unwrap().as_ref().unwrap().clone();
            assert_eq!(project.workspace.bed_width_mm, 100.0);
            assert_eq!(project.workspace.bed_height_mm, 100.0);
            let plan = build_plan(&project).unwrap();
            let config = super::super::output::build_gcode_config(&project.optimization, &profile);
            let gcode = generate_gcode(&plan, &config).unwrap();

            let mode = gcode
                .iter()
                .position(|line| line == "$nano/work/mode=1")
                .unwrap_or_else(|| panic!("{preset_id}: no engraving mode line in {gcode:?}"));
            let first_output = gcode
                .iter()
                .position(|line| {
                    line.starts_with("M3") || line.starts_with("G0") || line.starts_with("G1")
                })
                .unwrap();
            assert!(mode < first_output, "{preset_id}: {gcode:?}");
            assert_eq!(
                gcode
                    .iter()
                    .filter(|line| line.starts_with("$nano"))
                    .count(),
                1,
                "{preset_id}: {gcode:?}"
            );
            assert!(
                gcode.iter().any(|line| line.starts_with("M3 S250")),
                "{preset_id}: {gcode:?}"
            );
            assert!(
                gcode.iter().all(|line| !line.starts_with("M4")),
                "{preset_id}: {gcode:?}"
            );
            assert!(
                gcode.iter().any(|line| line.contains("Y10.000")),
                "{preset_id}: {gcode:?}"
            );
            assert!(
                gcode.iter().any(|line| line.contains("Y20.000")),
                "{preset_id}: {gcode:?}"
            );
            assert!(gcode.iter().any(|line| line == "M5"));
            assert!(
                gcode
                    .iter()
                    .all(|line| !matches!(line.as_str(), "M7" | "M8" | "M9" | "$H"))
            );
        }
    }

    #[test]
    fn applying_laserpecker_preset_sets_top_left_origin_and_job_commands() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();

        let result = apply_profile_preset(&ctx, created.id, "laserpecker_lx2").unwrap();

        assert_eq!(result.profile.origin, WorkspaceOrigin::TopLeft);
        assert_eq!(result.profile.default_baud_rate, 115_200);
        assert_eq!(result.profile.job_header_gcode, "START_PRINT");
        assert_eq!(result.profile.s_value_max, 1000);
    }

    #[test]
    fn apply_active_preset_syncs_bound_project_bed_without_origin_hint() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();
        set_active_profile(&ctx, Some(created.id)).unwrap();
        let mut project = Project::new("bound");
        project.machine_profile_id = Some(created.id);
        project.machine_profile_snapshot = Some(created.snapshot());
        project.workspace = Workspace {
            bed_width_mm: created.bed_width_mm,
            bed_height_mm: created.bed_height_mm,
            origin: created.origin,
        };
        *ctx.project.lock().unwrap() = Some(project);

        apply_profile_preset(&ctx, created.id, "sculpfun_s30_pro_max_20w").unwrap();
        let project = ctx.project.lock().unwrap().as_ref().unwrap().clone();

        assert_eq!(project.workspace.bed_width_mm, 370.0);
        assert_eq!(project.workspace.bed_height_mm, 360.0);
        assert_eq!(project.workspace.origin, created.origin);
        assert!(project.dirty);
    }

    #[test]
    fn suggest_profile_preset_reports_not_connected_without_session() {
        let ctx = ServiceContext::with_settings(AppSettings::default());

        let suggestion = suggest_profile_preset(&ctx).unwrap();

        assert_eq!(
            suggestion,
            PresetSuggestion {
                suggestion: None,
                reason: "not_connected",
            }
        );
    }

    #[test]
    fn suggest_profile_preset_reports_unknown_firmware_without_build_info() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        install_grbl_session_with_info(&ctx, &[]);

        let suggestion = suggest_profile_preset(&ctx).unwrap();

        assert_eq!(
            suggestion,
            PresetSuggestion {
                suggestion: None,
                reason: "unknown_firmware",
            }
        );
    }

    #[test]
    fn suggest_profile_preset_matches_explicit_documented_model_identities() {
        for (identity, preset_id) in [
            ("Sculpfun S30 Pro Max 20W", "sculpfun_s30_pro_max_20w"),
            ("Sculpfun S30 Pro 10W", "sculpfun_s30_pro_10w"),
            ("SCULPFUN S 30 PRO 10W", "sculpfun_s30_pro_10w"),
            ("Creality Falcon2 Pro 22W", "creality_falcon2_pro_22w"),
            ("CREALITY FALCON 2 PRO 22W", "creality_falcon2_pro_22w"),
            ("Creality Falcon2 Pro 40W", "creality_falcon2_pro_40w"),
            ("CREALITY FALCON 2 PRO 40W", "creality_falcon2_pro_40w"),
            ("Creality Falcon2 Pro 60W", "creality_falcon2_pro_60w"),
            ("CREALITY FALCON 2 PRO 60W", "creality_falcon2_pro_60w"),
            ("Creality Falcon2 Pro(60W)", "creality_falcon2_pro_60w"),
            ("Two Trees TT-5.5S", "twotrees_tt_5_5s"),
            ("TWOTREES TT5.5S", "twotrees_tt_5_5s"),
        ] {
            let ctx = ServiceContext::with_settings(AppSettings::default());
            install_grbl_session_with_info(
                &ctx,
                &["Grbl 1.1h ['$' for help]", &format!("[VER:{identity}:]")],
            );

            let suggestion = suggest_profile_preset(&ctx).unwrap();

            assert_eq!(
                suggestion,
                PresetSuggestion {
                    suggestion: Some(preset_id),
                    reason: "matched",
                }
            );
        }
    }

    #[test]
    fn suggest_profile_preset_does_not_match_generic_or_other_firmware() {
        for lines in [
            vec![
                "MonPort",
                "Grbl 1.1f",
                "[VER:1.1f.20220618:]",
                "[OPT:VML,35,254]",
            ],
            vec!["Grbl 1.1h ['$' for help]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:FluidNC v3.7.0:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Smoothie compatible:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:garbage:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Sculpfun S30:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Sculpfun S30 Pro:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Sculpfun S30 Ultra 10W:]"],
            vec![
                "Grbl 1.1h ['$' for help]",
                "[VER:Sculpfun S30 Pro Max 10W:]",
            ],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Sculpfun S300 Pro 10W:]"],
            vec![
                "Grbl 1.1h ['$' for help]",
                "[VER:Creality Falcon2 Pro 12W:]",
            ],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Creality Falcon2 Pro:]"],
            vec!["Grbl 1.3a ['$' for help]", "[VER:CR-Laser Falcon:]"],
            vec![
                "Grbl 1.3a ['$' for help]",
                "[VER:Creality CR-Laser Falcon 10W:]",
            ],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Creality Falcon A1 10W:]"],
            vec![
                "Grbl 1.1h ['$' for help]",
                "[VER:Creality Falcon A1 Pro 20W:]",
            ],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Creality Falcon A1C 10W:]"],
            vec![
                "Grbl 1.1h ['$' for help]",
                "[VER:Creality Falcon2 Pro S 40W:]",
            ],
            vec![
                "Grbl 1.1h ['$' for help]",
                "[VER:Creality Falcon2 Pro S 22W:]",
            ],
            vec![
                "Grbl 1.1h ['$' for help]",
                "[VER:Creality Falcon2 Pro S 60W:]",
            ],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Creality Falcon2 22W:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Creality Falcon2 60W:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Falcon2 Pro 22W:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Falcon2 Pro 60W:]"],
            vec![
                "Grbl 1.1h ['$' for help]",
                "[VER:Creality Falcon2 Pro 22W; Falcon2 Pro 60W:]",
            ],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Creality Falcon2 40W:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Falcon2 Pro 40W:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Two Trees TTS-55:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Two Trees TT-50:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:TT-5.5S:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:MKS DLC32 V2.1:]"],
            vec!["Grbl 1.1h ['$' for help]", "[VER:Longer RAY5:]"],
        ] {
            let ctx = ServiceContext::with_settings(AppSettings::default());
            install_grbl_session_with_info(&ctx, &lines);

            let suggestion = suggest_profile_preset(&ctx).unwrap();

            assert_eq!(
                suggestion,
                PresetSuggestion {
                    suggestion: None,
                    reason: "no_match",
                }
            );
        }
    }

    #[test]
    fn unknown_preset_returns_not_found() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();
        let err = profile_preset_diff(&ctx, created.id, "missing-preset").unwrap_err();
        assert_eq!(err.code, crate::error::ServiceErrorCode::NotFound);
    }

    #[test]
    fn duplicate_id_updates_existing_profile() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();

        let mut update = sample_input();
        update.profile_id = Some(created.id);
        update.name = "Updated".to_string();
        save_profile(&ctx, update).unwrap();

        let profiles = list_profiles(&ctx).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "Updated");
    }

    #[test]
    fn delete_active_profile_clears_activation() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();
        set_active_profile(&ctx, Some(created.id)).unwrap();

        delete_profile(&ctx, created.id).unwrap();

        assert!(get_active_profile_id(&ctx).unwrap().is_none());
    }

    #[test]
    fn activate_missing_profile_fails() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let err = set_active_profile(&ctx, Some(MachineProfileId::new())).unwrap_err();
        assert_eq!(err.code, crate::error::ServiceErrorCode::NotFound);
    }

    #[test]
    fn profile_speed_units_can_be_cleared_without_rescaling_speeds() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut input = sample_input();
        let speed = input.max_speed_mm_min;
        input.speed_time_unit = Some(beambench_core::SpeedTimeUnit::Seconds);
        let created = save_profile(&ctx, input).unwrap();
        let saved = list_profiles(&ctx).unwrap().remove(0);
        assert_eq!(
            saved.speed_time_unit,
            Some(beambench_core::SpeedTimeUnit::Seconds)
        );
        assert_eq!(saved.max_speed_mm_min, speed);
        let mut update = sample_input();
        update.profile_id = Some(created.id);
        let restored = save_profile(&ctx, update).unwrap();
        assert_eq!(restored.speed_time_unit, None);
        assert_eq!(restored.max_speed_mm_min, speed);
    }

    #[test]
    fn save_profile_invalidates_plan_cache() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();
        set_active_profile(&ctx, Some(created.id)).unwrap();
        *ctx.plan_cache.lock().unwrap() = Some((dummy_plan()).into());

        let mut update = sample_input();
        update.profile_id = Some(created.id);
        update.name = "Renamed".to_string();
        save_profile(&ctx, update).unwrap();

        assert!(ctx.plan_cache.lock().unwrap().is_none());
    }

    #[test]
    fn save_inactive_profile_does_not_invalidate_plan_cache() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let active = save_profile(&ctx, sample_input()).unwrap();
        set_active_profile(&ctx, Some(active.id)).unwrap();
        *ctx.plan_cache.lock().unwrap() = Some((dummy_plan()).into());

        let mut inactive = sample_input();
        inactive.name = "Inactive".to_string();
        save_profile(&ctx, inactive).unwrap();

        assert!(ctx.plan_cache.lock().unwrap().is_some());
    }

    #[test]
    fn set_active_profile_invalidates_plan_cache() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();
        *ctx.plan_cache.lock().unwrap() = Some((dummy_plan()).into());

        set_active_profile(&ctx, Some(created.id)).unwrap();

        assert!(ctx.plan_cache.lock().unwrap().is_none());
    }

    #[test]
    fn delete_inactive_profile_does_not_invalidate_plan_cache() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let active = save_profile(&ctx, sample_input()).unwrap();
        let mut inactive_input = sample_input();
        inactive_input.name = "Inactive".to_string();
        let inactive = save_profile(&ctx, inactive_input).unwrap();
        set_active_profile(&ctx, Some(active.id)).unwrap();
        *ctx.plan_cache.lock().unwrap() = Some((dummy_plan()).into());

        delete_profile(&ctx, inactive.id).unwrap();

        assert!(ctx.plan_cache.lock().unwrap().is_some());
    }

    #[test]
    fn save_profile_clearing_or_changing_selected_camera_archives_old_without_copying_onto_new() {
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let cal_a = sample_camera_calibration();
        let align_a = sample_camera_alignment();
        let mut align_b = sample_camera_alignment();
        align_b.transform.translation_x = 99.0;

        let mut initial = sample_input();
        initial.selected_camera_id = Some("cam-a".to_string());
        initial.selected_camera_name = Some("Camera A".to_string());
        initial.camera_calibration = Some(cal_a.clone());
        initial.camera_alignment = Some(align_a.clone());
        let created = save_profile(&ctx, initial).unwrap();

        // Clearing selected_camera_id to None archives cam-a and clears top-level camera fields.
        let mut cleared_input = sample_input();
        cleared_input.profile_id = Some(created.id);
        cleared_input.selected_camera_id = None;
        cleared_input.selected_camera_name = Some("Camera A".to_string());
        cleared_input.camera_calibration = Some(cal_a.clone());
        cleared_input.camera_alignment = Some(align_a.clone());
        let cleared = save_profile(&ctx, cleared_input).unwrap();
        assert!(cleared.selected_camera_id.is_none());
        assert!(cleared.selected_camera_name.is_none());
        assert!(cleared.camera_calibration.is_none());
        assert!(cleared.camera_alignment.is_none());
        assert_eq!(
            cleared
                .camera_configs
                .get("cam-a")
                .and_then(|cfg| cfg.alignment.as_ref()),
            Some(&align_a)
        );

        // Re-select cam-a via save_profile (simulating dialog submit) -> restores archived cam-a config.
        let mut back_to_a = sample_input();
        back_to_a.profile_id = Some(created.id);
        back_to_a.selected_camera_id = Some("cam-a".to_string());
        let restored_a = save_profile(&ctx, back_to_a).unwrap();
        assert_eq!(restored_a.selected_camera_name.as_deref(), Some("Camera A"));
        assert_eq!(restored_a.camera_calibration, Some(cal_a.clone()));
        assert_eq!(restored_a.camera_alignment, Some(align_a.clone()));

        // Changing selected_camera_id from cam-a -> cam-b while form still carries cam-a's
        // name/calibration/alignment must archive cam-a and NOT copy cam-a's data onto cam-b.
        let mut switch_to_b = sample_input();
        switch_to_b.profile_id = Some(created.id);
        switch_to_b.selected_camera_id = Some("cam-b".to_string());
        switch_to_b.selected_camera_name = Some("Camera A".to_string());
        switch_to_b.camera_calibration = Some(cal_a.clone());
        switch_to_b.camera_alignment = Some(align_a.clone());
        let switched_b = save_profile(&ctx, switch_to_b).unwrap();
        assert_eq!(switched_b.selected_camera_id.as_deref(), Some("cam-b"));
        assert!(switched_b.selected_camera_name.is_none());
        assert!(switched_b.camera_calibration.is_none());
        assert!(switched_b.camera_alignment.is_none());
        assert!(!switched_b.camera_configs.contains_key("cam-b"));
        assert_eq!(
            switched_b
                .camera_configs
                .get("cam-a")
                .and_then(|cfg| cfg.alignment.as_ref()),
            Some(&align_a)
        );

        // Give cam-b its own archived config, then switch cam-b -> cam-a -> cam-b via save_profile.
        {
            let mut settings = ctx.settings.lock().unwrap();
            let stored = settings
                .machine_profiles
                .iter_mut()
                .find(|p| p.id == created.id)
                .unwrap();
            stored.camera_configs.insert(
                "cam-b".to_string(),
                SavedCameraConfig {
                    display_name: Some("Camera B".to_string()),
                    calibration: None,
                    alignment: Some(align_b.clone()),
                },
            );
            stored.selected_camera_id = Some("cam-a".to_string());
            stored.selected_camera_name = Some("Camera A".to_string());
            stored.camera_calibration = Some(cal_a.clone());
            stored.camera_alignment = Some(align_a.clone());
        }
        let mut switch_to_archived_b = sample_input();
        switch_to_archived_b.profile_id = Some(created.id);
        switch_to_archived_b.selected_camera_id = Some("cam-b".to_string());
        switch_to_archived_b.selected_camera_name = Some("Camera A".to_string());
        switch_to_archived_b.camera_calibration = Some(cal_a);
        switch_to_archived_b.camera_alignment = Some(align_a);
        let restored_b = save_profile(&ctx, switch_to_archived_b).unwrap();
        assert_eq!(restored_b.selected_camera_name.as_deref(), Some("Camera B"));
        assert!(restored_b.camera_calibration.is_none());
        assert_eq!(restored_b.camera_alignment, Some(align_b));
    }

    fn sample_declarative(id: &str) -> DeclarativeMachineProfile {
        beambench_common::laser_catalog::parse_declarative_profile(
            serde_json::json!({
                "id": id,
                "version": 2,
                "name": "Catalog Example Diode 20W",
                "manufacturer": "Example Laser",
                "model": "Diode 20W",
                "description": { "en": "Documentation-based GRBL diode profile from catalog." },
                "advisory": { "en": "410 x 400 mm, front-left origin, S1000." },
                "controller_family": "grbl",
                "default_baud_rate": 115_200,
                "bed_width_mm": 410.0,
                "bed_height_mm": 400.0,
                "max_speed_mm_min": 12_000.0,
                "max_power_percent": 100.0,
                "s_value_max": 1000,
                "homing_enabled": true,
                "origin": "bottom_left",
                "preferred_default_origin": "bottom_left",
                "use_constant_power": false,
                "emit_s_every_g1": false,
                "use_g0_for_overscan": true,
                "transfer_mode": "buffered",
                "gcode": {
                    "air_assist_on": "M8",
                    "air_assist_off": "M9",
                    "air_assist_on_delay_ms": 250,
                    "job_header": "G21\nG90",
                    "job_footer": "M5"
                },
                "source_capabilities": { "source_kind": "diode" },
                "evidence": {
                    "level": "documentation_based",
                    "sources": ["https://example.invalid/diode-20w"]
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn declarative_profiles_merge_with_builtin_precedence_and_deduplication() {
        let builtins = builtin_profile_presets();
        let builtin_count = builtins.len();
        let colliding = sample_declarative("acmer_s2");
        let unique = sample_declarative("catalog_example_diode_20w");
        let duplicate = sample_declarative("catalog_example_diode_20w");

        let merged = merge_profile_presets(builtins, vec![colliding, unique, duplicate]);
        assert_eq!(merged.len(), builtin_count + 1);

        // Built-in preset keeps precedence on ID collision.
        let acmer = merged.iter().find(|p| p.id == "acmer_s2").unwrap();
        assert_eq!(acmer.name, "ACMER S2 (4W / 7W / 12W / 20W)");
        assert_eq!(acmer.bed_width_mm, 300.0);

        // Catalog-supplied declarative profile is appended and serializes with identical JSON shape.
        let added = merged
            .iter()
            .find(|p| p.id == "catalog_example_diode_20w")
            .unwrap();
        assert_eq!(added.name, "Catalog Example Diode 20W");
        assert_eq!(added.version, 2);
        assert_eq!(added.bed_width_mm, 410.0);
        assert_eq!(added.air_assist_on_gcode, "M8");
        assert_eq!(added.air_assist_off_gcode, "M9");
        assert_eq!(added.air_assist_on_delay_ms, 250);
        assert_eq!(added.job_header_gcode, "G21\nG90");
        assert_eq!(added.job_footer_gcode, "M5");
        assert_eq!(
            added.advisory_text.as_deref(),
            Some("410 x 400 mm, front-left origin, S1000.")
        );

        let serialized = serde_json::to_value(added).unwrap();
        assert_eq!(serialized["id"], "catalog_example_diode_20w");
        assert_eq!(serialized["firmware_type"], "grbl");
        assert!(serialized.get("guidance_key").is_none());
        assert_eq!(serialized["source_capabilities"]["source_kind"], "diode");
        assert_eq!(
            added
                .source_capabilities
                .as_ref()
                .map(|c| c.source_kind.as_str()),
            Some("diode")
        );

        // Built-in presets omit source_capabilities when absent.
        let builtin_serialized = serde_json::to_value(acmer).unwrap();
        assert!(builtin_serialized.get("source_capabilities").is_none());
    }

    #[test]
    fn declarative_profile_to_preset_preserves_source_capabilities_and_aliencell_wifi() {
        let mopa = beambench_common::laser_catalog::parse_declarative_profile(
            serde_json::json!({
                "id": "catalog_mopa_freq_test",
                "version": 1,
                "name": "Catalog MOPA 60W",
                "manufacturer": "Example Laser",
                "model": "MOPA 60W",
                "description": { "en": "Documentation-based JCZ MOPA profile." },
                "controller_family": "jcz",
                "default_baud_rate": 0,
                "bed_width_mm": 150.0,
                "bed_height_mm": 150.0,
                "max_speed_mm_min": 600_000.0,
                "max_power_percent": 100.0,
                "s_value_max": 0,
                "origin": "top_left",
                "source_capabilities": {
                    "source_kind": "mopa",
                    "frequency_min_khz": 1.0,
                    "frequency_max_khz": 4000.0
                },
                "evidence": {
                    "level": "documentation_based"
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let mopa_preset = declarative_profile_to_preset(mopa).unwrap();
        let caps = mopa_preset.source_capabilities.as_ref().unwrap();
        assert_eq!(caps.source_kind, "mopa");
        assert_eq!(caps.frequency_min_khz, Some(1.0));
        assert_eq!(caps.frequency_max_khz, Some(4000.0));

        let aliencell = beambench_common::laser_catalog::parse_declarative_profile(
            serde_json::json!({
                "id": "catalog_aliencell_wifi_test",
                "version": 1,
                "name": "Catalog Aliencell Wi-Fi",
                "manufacturer": "Aliencell",
                "model": "Test",
                "description": { "en": "Documentation-based Aliencell Wi-Fi profile." },
                "controller_family": "aliencell_wifi",
                "default_baud_rate": 0,
                "bed_width_mm": 305.0,
                "bed_height_mm": 305.0,
                "max_speed_mm_min": 24_000.0,
                "max_power_percent": 100.0,
                "s_value_max": 0,
                "origin": "top_left",
                "evidence": {
                    "level": "documentation_based"
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let aliencell_preset = declarative_profile_to_preset(aliencell).unwrap();
        assert_eq!(aliencell_preset.firmware_type, "aliencell_wifi");
        assert_eq!(aliencell_preset.default_baud_rate, 115_200);
        assert_eq!(aliencell_preset.s_value_max, 1000);
        assert!(aliencell_preset.source_capabilities.is_none());
    }

    #[test]
    fn declarative_profile_diff_and_apply_work_for_grbl_and_zero_baud_galvo() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let created = save_profile(&ctx, sample_input()).unwrap();

        let galvo = beambench_common::laser_catalog::parse_declarative_profile(
            serde_json::json!({
                "id": "catalog_example_galvo_60w",
                "version": 1,
                "name": "Catalog Galvo MOPA 60W",
                "manufacturer": "Example Laser",
                "model": "Galvo 60W",
                "description": { "en": "Documentation-based BSL galvo profile." },
                "controller_family": "bsl",
                "default_baud_rate": 0,
                "bed_width_mm": 150.0,
                "bed_height_mm": 150.0,
                "max_speed_mm_min": 600_000.0,
                "max_power_percent": 100.0,
                "s_value_max": 0,
                "origin": "top_left",
                "preferred_default_origin": "top_left",
                "source_capabilities": {
                    "source_kind": "mopa",
                    "frequency_min_khz": 1.0,
                    "frequency_max_khz": 4000.0
                },
                "evidence": {
                    "level": "community_tested",
                    "tested_operations": ["connect", "frame_laser_off"]
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();

        let presets = merge_profile_presets(
            builtin_profile_presets(),
            vec![sample_declarative("catalog_example_diode_20w"), galvo],
        );

        let diff = profile_preset_diff_with(
            &ctx,
            created.id,
            "catalog_example_diode_20w",
            presets.clone(),
        )
        .unwrap();
        assert!(
            diff.iter()
                .any(|d| d.field == "bed_width_mm" && d.new == 410.0)
        );
        assert!(
            diff.iter()
                .any(|d| d.field == "air_assist_on_gcode" && d.new == "M8")
        );

        let applied = apply_profile_preset_with(
            &ctx,
            created.id,
            "catalog_example_diode_20w",
            presets.clone(),
        )
        .unwrap();
        assert!(applied.applied);
        assert_eq!(
            applied.profile.preset_id.as_deref(),
            Some("catalog_example_diode_20w")
        );
        assert_eq!(applied.profile.preset_version, Some(2));
        assert_eq!(applied.profile.bed_width_mm, 410.0);
        assert_eq!(applied.profile.air_assist_on_gcode, "M8");
        validate_profile(&applied.profile).unwrap();

        let empty_diff = profile_preset_diff_with(
            &ctx,
            created.id,
            "catalog_example_diode_20w",
            presets.clone(),
        )
        .unwrap();
        assert!(empty_diff.is_empty());

        let applied_galvo = apply_profile_preset_with(
            &ctx,
            created.id,
            "catalog_example_galvo_60w",
            presets.clone(),
        )
        .unwrap();
        assert_eq!(applied_galvo.profile.firmware_type, "bsl");
        assert_eq!(applied_galvo.profile.bed_width_mm, 150.0);
        let reloaded = get_profile(&ctx, ProfileLookup::Id(created.id)).unwrap();
        let settings = reloaded.galvo.as_ref().unwrap();
        assert_eq!(settings.field_width_mm, 150.);
        assert!(settings.other_bsl_machine && settings.sources[0].adjustable_pulse_width);
        assert_eq!(settings.sources[0].frequency_khz_max, 4000.);
        assert_eq!(applied_galvo.profile.origin, WorkspaceOrigin::TopLeft);
        // Zero baud / S-value normalized so MachineProfile validation passes cleanly.
        validate_profile(&applied_galvo.profile).unwrap();
        let gantry =
            apply_profile_preset_with(&ctx, created.id, "catalog_example_diode_20w", presets)
                .unwrap();
        assert!(gantry.profile.galvo.is_none());
        assert!(gantry.diff.iter().any(|d| d.field == "galvo_sources"));
    }

    #[test]
    fn xtool_v2_gantry_presets_clear_galvo_settings_and_show_the_change() {
        let presets = profile_presets();
        for id in ["xtool_v2_p2", "xtool_v2_p2s", "xtool_v2_p3", "xtool_v2_x1"] {
            let preset = presets.iter().find(|preset| preset.id == id).unwrap();
            let mut profile = MachineProfile {
                firmware_type: "jcz".into(),
                galvo: Some(Default::default()),
                swap_xy: true,
                ..Default::default()
            };
            let diff = diff_for_profile(&profile, preset);
            assert!(diff.iter().any(|d| d.field == "galvo_sources"));
            assert!(diff.iter().any(|d| d.field == "swap_xy"));
            apply_preset_fields(&mut profile, preset);
            assert!(profile.galvo.is_none(), "{id}");
            assert!(!profile.swap_xy);
        }
    }

    #[test]
    fn aliencell_usb_and_wifi_presets_match_documented_specs() {
        let presets = profile_presets();
        let find = |id: &str| {
            presets
                .iter()
                .find(|preset| preset.id == id)
                .unwrap_or_else(|| panic!("missing preset {id}"))
        };

        for (id, bed_w, bed_h) in [
            ("aliencell_x1_usb", 610.0, 465.0),
            ("aliencell_x1_60w_usb", 595.0, 455.0),
        ] {
            let preset = find(id);
            assert_eq!(preset.firmware_type, "grbl", "{id}");
            assert_eq!(preset.default_baud_rate, 115200, "{id}");
            assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (bed_w, bed_h));
            assert_eq!(preset.origin, WorkspaceOrigin::TopLeft, "{id}");
            assert_eq!(
                preset.job_footer_gcode, "G90\nG28 Z0\nG0 Z1\nG28\nM84",
                "{id}"
            );
        }

        for (id, width, height, lite) in [
            ("aliencell_x1_20_40w_usb_1074", 593., 465., false),
            ("aliencell_x1_60w_usb_1074", 581., 455., false),
            ("aliencell_x1_lite_usb", 593., 465., true),
            ("aliencell_x1_lite_60w_usb", 581., 455., true),
        ] {
            let p = find(id);
            assert_eq!((p.bed_width_mm, p.bed_height_mm), (width, height));
            assert!(p.job_header_gcode.starts_with("JOB_START\nSET_PIN"));
            assert!(!p.use_g0_for_overscan);
            assert_eq!(p.description.starts_with("Experimental"), lite);
            assert_eq!(p.name.contains("1.0.74"), !lite);
            assert_eq!(p.description.contains("1.0.74"), !lite);
            assert_eq!(p.job_footer_gcode.ends_with("G0Z0F1800"), !lite);
            assert!(safe_frame_defaults(p));
        }
        assert!(find("aliencell_e1_usb").job_footer_gcode.is_empty());
        for id in [
            "aliencell_x1_wifi",
            "aliencell_x1_lite_wifi",
            "aliencell_e1_wifi",
        ] {
            let preset = find(id);
            assert_eq!(preset.firmware_type, "aliencell_wifi", "{id}");
            assert_eq!(
                preset.description.starts_with("Experimental"),
                id == "aliencell_e1_wifi",
                "{id}"
            );
            assert!(
                preset
                    .advisory_text
                    .as_deref()
                    .unwrap_or("")
                    .contains("Software Stop, Pause, and Jog are NOT supported over Wi-Fi"),
                "{id}"
            );
        }
    }

    #[test]
    fn embedded_declarative_profiles_convert_validate_and_plan_vector_and_raster_without_builtin_collisions()
     {
        use beambench_common::RasterMode;
        use beambench_common::laser_catalog::{ProfileEvidenceLevel, parse_laser_catalog};
        use beambench_core::asset::{Asset, AssetMediaType};
        use beambench_core::layer::{Layer, OperationType};
        use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
        use beambench_core::workspace::Workspace;
        use beambench_grbl::generate_gcode;
        use beambench_planner::{PlanSegment, build_plan};

        let raw_catalog = include_bytes!("../../assets/laser-catalog.json");
        let catalog = parse_laser_catalog(raw_catalog).expect("embedded catalog parses");
        assert!(
            catalog.skipped.is_empty(),
            "embedded catalog skipped entries: {:?}",
            catalog.skipped
        );
        assert!(
            !catalog.declarative_profiles.is_empty(),
            "embedded catalog must contain declarative_profiles"
        );

        let builtin_ids: HashSet<String> = builtin_profile_presets()
            .into_iter()
            .map(|p| p.id.to_string())
            .collect();

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(
            image::GrayImage::from_raw(4, 4, vec![0, 64, 192, 255].repeat(4)).unwrap(),
        )
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        let png = png.into_inner();

        let mut seen_catalog_ids = HashSet::new();
        for entry in catalog.declarative_profiles {
            let id = entry.id.clone();
            assert!(
                seen_catalog_ids.insert(id.clone()),
                "duplicate declarative profile id in embedded catalog: {id}"
            );
            assert!(
                !builtin_ids.contains(&id),
                "declarative profile id '{id}' collides with a built-in preset"
            );
            assert_eq!(
                entry.evidence.level,
                ProfileEvidenceLevel::DocumentationBased,
                "embedded declarative profile '{id}' must have documentation_based evidence"
            );

            let preset = declarative_profile_to_preset(entry).unwrap_or_else(|| {
                panic!("declarative_profile_to_preset returned None for '{id}'")
            });

            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, &preset);
            validate_profile(&profile)
                .unwrap_or_else(|e| panic!("invalid MachineProfile for '{id}': {}", e.message));

            if matches!(preset.firmware_type.as_ref(), "bsl" | "jcz") {
                let galvo = profile.galvo.as_ref().expect("catalog galvo settings");
                let caps = preset.source_capabilities.as_ref().unwrap();
                assert_eq!(
                    (galvo.field_width_mm, galvo.field_height_mm),
                    (preset.bed_width_mm, preset.bed_height_mm)
                );
                let source = &galvo.sources[0];
                assert_eq!(Some(source.frequency_khz_min), caps.frequency_min_khz);
                assert_eq!(Some(source.frequency_khz_max), caps.frequency_max_khz);
                assert_eq!(source.id, caps.source_kind);
                if preset
                    .advisory_text
                    .as_deref()
                    .is_some_and(|a| a.contains("galvo 2 on X"))
                {
                    assert!(galvo.swap_xy && profile.swap_xy);
                }
                galvo.validate().unwrap();
            }
            let mut project = Project::new("Embedded catalog smoke plan");
            project.machine_profile_id = Some(profile.id);
            project.machine_profile_snapshot = Some(profile.snapshot());
            project.workspace = Workspace {
                bed_width_mm: profile.bed_width_mm,
                bed_height_mm: profile.bed_height_mm,
                origin: profile.origin,
            };

            let box_size =
                (profile.bed_width_mm.min(profile.bed_height_mm) * 0.25).clamp(2.0, 20.0);
            let margin = 2.0_f64
                .min((profile.bed_width_mm - box_size) / 2.0)
                .max(0.0);

            // Vector layer + rectangle
            let mut vec_layer = Layer::new("Vector", OperationType::Line);
            vec_layer.primary_entry_mut().power_percent = 30.0;
            vec_layer.primary_entry_mut().speed_mm_min = 1200.0_f64.min(profile.max_speed_mm_min);
            let vec_layer_id = vec_layer.id;
            project.add_layer(vec_layer);
            project.add_object(ProjectObject::new(
                "Sample Rect",
                vec_layer_id,
                Bounds::new(
                    Point2D::new(margin, margin),
                    Point2D::new(margin + box_size, margin + box_size),
                ),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: box_size,
                    height: box_size,
                    corner_radius: 0.0,
                },
            ));

            // Raster layer + sample image
            let mut raster_layer = Layer::new("Raster", OperationType::Image);
            raster_layer.primary_entry_mut().power_percent = 25.0;
            raster_layer.primary_entry_mut().speed_mm_min =
                1200.0_f64.min(profile.max_speed_mm_min);
            let raster_settings = raster_layer
                .primary_entry_mut()
                .raster_settings
                .as_mut()
                .unwrap();
            raster_settings.dpi = 127;
            raster_settings.mode = RasterMode::Threshold;
            let raster_layer_id = raster_layer.id;
            project.add_layer(raster_layer);

            let asset = Asset::new(
                "sample.png",
                AssetMediaType::Png,
                png.len() as u64,
                Some(4),
                Some(4),
            );
            let asset_key = asset.id.to_string();
            project.add_asset(asset, png.clone());
            project.add_object(ProjectObject::new(
                "Sample Image",
                raster_layer_id,
                Bounds::new(
                    Point2D::new(margin, margin),
                    Point2D::new(margin + 2.0, margin + 2.0),
                ),
                ObjectData::RasterImage {
                    asset_key,
                    original_width_px: 4,
                    original_height_px: 4,
                    adjustments: None,
                    masks: Vec::new(),
                },
            ));

            let plan = build_plan(&project)
                .unwrap_or_else(|e| panic!("build_plan failed for '{id}': {e}"));
            assert!(
                plan.segments
                    .iter()
                    .any(|s| matches!(s, PlanSegment::Vector { .. })),
                "'{id}': expected vector segments in plan"
            );
            assert!(
                plan.segments
                    .iter()
                    .any(|s| matches!(s, PlanSegment::Raster { .. })),
                "'{id}': expected raster segments in plan"
            );

            if profile.firmware_type == "grbl" {
                let mut config =
                    super::super::output::build_gcode_config(&project.optimization, &profile);
                super::super::output::apply_project_gcode_metadata(&mut config, &project);
                let gcode = generate_gcode(&plan, &config)
                    .unwrap_or_else(|e| panic!("generate_gcode failed for '{id}': {e}"));
                assert!(gcode.iter().any(|line| line == "M5"), "'{id}': missing M5");
            }
        }
    }

    #[test]
    fn parse_declarative_origin_supports_top_right_and_rear_right() {
        assert_eq!(
            parse_declarative_origin("bottom_left"),
            Some(WorkspaceOrigin::BottomLeft)
        );
        assert_eq!(
            parse_declarative_origin("front_left"),
            Some(WorkspaceOrigin::BottomLeft)
        );
        assert_eq!(
            parse_declarative_origin("top_left"),
            Some(WorkspaceOrigin::TopLeft)
        );
        assert_eq!(
            parse_declarative_origin("rear_left"),
            Some(WorkspaceOrigin::TopLeft)
        );
        assert_eq!(
            parse_declarative_origin("top_right"),
            Some(WorkspaceOrigin::TopRight)
        );
        assert_eq!(
            parse_declarative_origin("rear_right"),
            Some(WorkspaceOrigin::TopRight)
        );
        assert_eq!(parse_declarative_origin("bottom_right"), None);
    }

    #[test]
    fn unified_dual_source_presets_switch_sources_and_keep_legacy_ids_intact() {
        use beambench_common::geometry::{Bounds, Point2D};
        use beambench_core::layer::{Layer, OperationType};
        use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
        use beambench_grbl::generate_gcode;
        use beambench_planner::build_plan;

        let catalog = profile_presets();
        // Legacy single-source preset IDs remain untouched for 100% backward compatibility.
        for legacy_id in [
            "creality_falcon_t1c_450nm",
            "creality_falcon_t1c_1030nm",
            "laserpecker_lp4_450nm",
            "laserpecker_lp4_1064nm",
            "laserpecker_lp5_450nm",
            "laserpecker_lp5_1064nm",
            "wecreat_lumos_455nm",
            "wecreat_lumos_1064nm",
        ] {
            let legacy = catalog
                .iter()
                .find(|p| p.id == legacy_id)
                .unwrap_or_else(|| panic!("legacy preset '{legacy_id}' missing"));
            assert!(
                legacy.gcode_sources.is_empty(),
                "legacy preset '{legacy_id}' should keep single-source schema"
            );
        }

        let ctx = ServiceContext::new();
        for (preset_id, expected_prefix, blue_id, blue_cmd, ir_id, ir_cmd) in [
            (
                "creality_falcon_t1c",
                "",
                "diode_450nm",
                "M500 D12",
                "ir_1030nm",
                "M500 D11",
            ),
            (
                "laserpecker_lp4",
                "M3030",
                "diode_450nm",
                "M3010",
                "ir_1064nm",
                "M3011",
            ),
            (
                "laserpecker_lp5",
                "M3030",
                "diode_450nm",
                "M3010",
                "ir_1064nm",
                "M3011",
            ),
            (
                "wecreat_lumos",
                WECREAT_LUMOS_COMMON_HEADER,
                "diode_455nm",
                "M18S1",
                "ir_1064nm",
                "M18S0",
            ),
        ] {
            let created = save_profile(&ctx, sample_input()).unwrap();
            let applied = apply_profile_preset(&ctx, created.id, preset_id).unwrap();
            let profile = applied.profile;
            assert_eq!(profile.gcode_sources.len(), 2, "{preset_id}");
            assert_eq!(profile.job_header_gcode, expected_prefix, "{preset_id}");

            let mut project = beambench_core::Project::new("Mixed Dual Source");
            project.workspace.bed_width_mm = profile.bed_width_mm;
            project.workspace.bed_height_mm = profile.bed_height_mm;
            project.workspace.origin = profile.origin;

            let mut blue_layer = Layer::new("Blue", OperationType::Line);
            blue_layer.primary_entry_mut().gcode_source_id = Some(blue_id.to_string());
            let blue_layer_id = blue_layer.id;
            project.layers.push(blue_layer);
            project.add_object(ProjectObject::new(
                "blue-rect",
                blue_layer_id,
                Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 10.0,
                    height: 10.0,
                    corner_radius: 0.0,
                },
            ));

            let mut ir_layer = Layer::new("IR", OperationType::Line);
            ir_layer.primary_entry_mut().gcode_source_id = Some(ir_id.to_string());
            let ir_layer_id = ir_layer.id;
            project.layers.push(ir_layer);
            project.add_object(ProjectObject::new(
                "ir-rect",
                ir_layer_id,
                Bounds::new(Point2D::new(30.0, 10.0), Point2D::new(40.0, 20.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 10.0,
                    height: 10.0,
                    corner_radius: 0.0,
                },
            ));

            let plan = build_plan(&project).unwrap();
            let mut config =
                super::super::output::build_gcode_config(&project.optimization, &profile);
            super::super::output::apply_project_gcode_metadata(&mut config, &project);
            let gcode = generate_gcode(&plan, &config).unwrap();

            let blue_pos = gcode.iter().position(|l| l == blue_cmd).unwrap();
            let ir_pos = gcode.iter().position(|l| l == ir_cmd).unwrap();
            assert_eq!(gcode[blue_pos - 1], "M5", "{preset_id}: {gcode:?}");
            assert_eq!(gcode[ir_pos - 1], "M5", "{preset_id}: {gcode:?}");
            assert!(blue_pos < ir_pos, "{preset_id}: {gcode:?}");
            for prefix_line in expected_prefix.lines().filter(|l| !l.trim().is_empty()) {
                let prefix_pos = gcode.iter().position(|l| l == prefix_line).unwrap();
                assert!(
                    prefix_pos < blue_pos,
                    "{preset_id}: expected {prefix_line} before {blue_cmd} in {gcode:?}"
                );
            }
        }
    }

    #[test]
    fn unified_wecreat_lumos_remains_experimental_and_frames_ir_with_visible_455nm() {
        use beambench_common::geometry::{Bounds, Point2D};
        use beambench_core::layer::{Layer, OperationType};
        use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
        use beambench_grbl::generate_gcode;
        use beambench_planner::build_frame_plan;

        let preset = find_preset("wecreat_lumos").unwrap();
        assert_eq!(preset.name, "WeCreat Lumos (455 nm Blue + 1064 nm IR)");
        assert!(preset.description.starts_with("Experimental"));
        assert_eq!(preset.transfer_mode, TransferMode::Synchronous);
        assert_eq!(preset.default_baud_rate, 1_000_000);
        assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (116.0, 116.0));
        assert_eq!(preset.origin, WorkspaceOrigin::TopLeft);
        assert_eq!(preset.gcode_sources.len(), 2);
        assert_eq!(preset.gcode_sources[0].id, "diode_455nm");
        assert!(preset.gcode_sources[0].visible_for_framing);
        assert_eq!(preset.gcode_sources[1].id, "ir_1064nm");
        assert!(!preset.gcode_sources[1].visible_for_framing);

        let ctx = ServiceContext::new();
        let created = save_profile(&ctx, sample_input()).unwrap();
        let profile = apply_profile_preset(&ctx, created.id, "wecreat_lumos")
            .unwrap()
            .profile;

        let mut project = beambench_core::Project::new("Lumos IR Only");
        project.workspace.bed_width_mm = profile.bed_width_mm;
        project.workspace.bed_height_mm = profile.bed_height_mm;
        project.workspace.origin = profile.origin;
        let mut ir_layer = Layer::new("IR Only", OperationType::Line);
        ir_layer.primary_entry_mut().gcode_source_id = Some("ir_1064nm".to_string());
        let ir_layer_id = ir_layer.id;
        project.layers.push(ir_layer);
        project.add_object(ProjectObject::new(
            "ir-rect",
            ir_layer_id,
            Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(40.0, 40.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 20.0,
                height: 20.0,
                corner_radius: 0.0,
            },
        ));

        let frame_plan = build_frame_plan(
            &Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(40.0, 40.0)),
            1.0,
            1200.0,
        );
        let mut frame_config =
            super::super::output::build_gcode_config(&project.optimization, &profile);
        super::super::output::apply_frame_gcode_source(&mut frame_config, &profile, &project, true);
        assert_eq!(
            frame_config.frame_gcode_source_id.as_deref(),
            Some("diode_455nm")
        );
        let frame_gcode = generate_gcode(&frame_plan, &frame_config).unwrap();
        assert!(
            frame_gcode.iter().any(|l| l == "M18S1"),
            "expected visible 455 nm M18S1 for framing IR layer: {frame_gcode:?}"
        );
        assert!(
            frame_gcode.iter().all(|l| l != "M18S0"),
            "framing must not fire invisible 1064 nm M18S0: {frame_gcode:?}"
        );
    }

    /// Sizes and speeds published by the makers. Every one is listed as
    /// documentation-based until somebody runs it.
    #[test]
    fn wizmaker_onelaser_and_hansmaker_lasers_are_listed_with_their_published_sizes() {
        use WorkspaceOrigin::{BottomLeft, TopLeft};
        let presets = release_presets();
        for (id, firmware, width, height, speed_mm_s, origin) in [
            (
                "wizmaker_wand_mini",
                "grbl",
                155.0,
                135.0,
                200.0,
                BottomLeft,
            ),
            (
                "wizmaker_wand_7w",
                "grbl",
                300.0,
                300.0,
                10000.0 / 60.0,
                BottomLeft,
            ),
            (
                "wizmaker_wand_12w",
                "grbl",
                300.0,
                300.0,
                10000.0 / 60.0,
                BottomLeft,
            ),
            ("wizmaker_l1", "grbl", 400.0, 400.0, 400.0, BottomLeft),
            ("onelaser_xrf", "ruida", 600.0, 300.0, 1200.0, TopLeft),
            ("onelaser_xt", "ruida", 600.0, 300.0, 1000.0, TopLeft),
            ("onelaser_hydra_7", "ruida", 700.0, 500.0, 1200.0, TopLeft),
            ("onelaser_hydra_9", "ruida", 900.0, 600.0, 1200.0, TopLeft),
            ("onelaser_hydra_13", "ruida", 1300.0, 900.0, 1200.0, TopLeft),
            (
                "onelaser_hydra_16",
                "ruida",
                1600.0,
                1000.0,
                1200.0,
                TopLeft,
            ),
            (
                "onelaser_hydra_7_gen2",
                "ruida",
                700.0,
                500.0,
                2000.0,
                TopLeft,
            ),
            (
                "onelaser_hydra_9_gen2",
                "ruida",
                900.0,
                600.0,
                2000.0,
                TopLeft,
            ),
            (
                "onelaser_hydra_13_gen2",
                "ruida",
                1300.0,
                900.0,
                2000.0,
                TopLeft,
            ),
            (
                "onelaser_hydra_16_gen2",
                "ruida",
                1600.0,
                1000.0,
                2000.0,
                TopLeft,
            ),
            ("onelaser_cobra_8", "ruida", 800.0, 500.0, 1200.0, TopLeft),
            ("onelaser_cobra_10", "ruida", 1000.0, 600.0, 1200.0, TopLeft),
            ("onelaser_cobra_14", "ruida", 1400.0, 900.0, 1200.0, TopLeft),
            (
                "hansmaker_f1_pro_110mm",
                "bsl",
                110.0,
                110.0,
                10000.0,
                TopLeft,
            ),
            (
                "hansmaker_f1_pro_175mm",
                "bsl",
                175.0,
                175.0,
                10000.0,
                TopLeft,
            ),
        ] {
            let preset = presets
                .iter()
                .find(|preset| preset.id == id)
                .unwrap_or_else(|| panic!("missing laser {id}"));
            assert_eq!(preset.firmware_type, firmware, "{id}");
            assert_eq!(
                (preset.bed_width_mm, preset.bed_height_mm),
                (width, height),
                "{id}"
            );
            assert!(
                (preset.max_speed_mm_min - speed_mm_s * 60.0).abs() < 1e-6,
                "{id}: {}",
                preset.max_speed_mm_min
            );
            assert_eq!(preset.origin, origin, "{id}");
            assert_eq!(preset.preferred_default_origin, Some(origin), "{id}");
            let prefix = if id == "onelaser_xrf" {
                "Beta. Ruida USB"
            } else {
                "Documentation-based"
            };
            assert!(preset.description.starts_with(prefix), "{id}");
            assert!(!preset.homing_enabled, "{id}");
        }
    }

    #[test]
    fn hansmaker_f1_pro_leaves_its_crossed_mirrors_to_the_lasers_own_settings() {
        // Its galvo 2 is on X. A BSL laser's own settings, read during setup,
        // say so already: saying it here too would turn the artwork.
        for id in ["hansmaker_f1_pro_110mm", "hansmaker_f1_pro_175mm"] {
            let presets = release_presets();
            let preset = presets.iter().find(|preset| preset.id == id).unwrap();
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, preset);
            let galvo = profile.galvo.expect("galvo settings");
            assert!(!galvo.swap_xy && !profile.swap_xy, "{id}");
            assert!(galvo.other_bsl_machine, "{id}");
            assert_eq!(
                (
                    galvo.sources[0].frequency_khz_min,
                    galvo.sources[0].frequency_khz_max
                ),
                (5.0, 150.0),
                "{id}"
            );
        }
    }

    #[test]
    fn v5_lenses_do_not_share_scale_or_mirror_corrections() {
        let (wide, swap) = standard_mirrors("sculpfun_v5");
        assert!(swap && wide.crossed);
        assert_eq!(wide.scale_percent, 91.);
        let (short, swap) = standard_mirrors("sculpfun_v5_70mm");
        assert!(!swap && !short.crossed);
        assert_eq!(short.scale_percent, 100.);
    }

    #[test]
    fn galvo_presets_use_their_published_field_and_source_settings() {
        let presets = release_presets();
        for (id, firmware, lens_mm, frequency_khz, crossed_mirrors, pulsed) in [
            ("monport_gq20", "jcz", 110.0, (30.0, 60.0), true, false),
            ("monport_gq30", "jcz", 150.0, (40.0, 60.0), true, false),
            ("monport_gq50", "jcz", 200.0, (50.0, 100.0), true, false),
            // A BSL laser's own settings already say how its mirrors sit.
            ("xlaserlab_e3", "bsl", 150.0, (40.0, 200.0), false, true),
            ("sculpfun_v5", "bsl", 150.0, (30.0, 100.0), true, true),
            (
                "commarker_omni_xe_150mm",
                "bsl",
                150.0,
                (20.0, 200.0),
                true,
                true,
            ),
            ("sculpfun_v5_70mm", "bsl", 70.0, (30.0, 100.0), false, true),
        ] {
            let preset = presets
                .iter()
                .find(|preset| preset.id == id)
                .unwrap_or_else(|| panic!("missing laser {id}"));
            assert_eq!(preset.firmware_type, firmware, "{id}");
            assert_eq!(
                (preset.bed_width_mm, preset.bed_height_mm),
                (lens_mm, lens_mm),
                "{id}"
            );
            assert!(
                preset
                    .description
                    .starts_with(if id == "commarker_omni_xe_150mm" {
                        "Beta."
                    } else {
                        "Documentation-based"
                    }),
                "{id}"
            );
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, preset);
            let galvo = profile.galvo.expect("galvo settings");
            assert_eq!(
                (
                    galvo.sources[0].frequency_khz_min,
                    galvo.sources[0].frequency_khz_max
                ),
                frequency_khz,
                "{id}"
            );
            let speed_mm_s = if firmware == "bsl" { 10_000.0 } else { 7_000.0 };
            assert_eq!(preset.max_speed_mm_min, speed_mm_s * 60.0, "{id}");
            assert_eq!(galvo.swap_xy, crossed_mirrors, "{id}");
            assert_eq!(profile.swap_xy, crossed_mirrors, "{id}");
            assert_eq!(galvo.other_bsl_machine, firmware == "bsl", "{id}");
            assert_eq!(bundled_bsl_pulse_preset(id), pulsed, "{id}");
        }
    }

    #[test]
    fn wecreat_vision_and_vista_start_and_end_with_the_makers_commands() {
        let presets = release_presets();
        for (id, width, height) in [
            ("wecreat_vision", 420.0, 290.0),
            ("wecreat_vision_pro", 500.0, 320.0),
            ("wecreat_vista", 415.0, 295.0),
        ] {
            let preset = presets
                .iter()
                .find(|preset| preset.id == id)
                .unwrap_or_else(|| panic!("missing laser {id}"));
            assert_eq!(preset.firmware_type, "grbl", "{id}");
            assert_eq!(preset.default_baud_rate, 500_000, "{id}");
            assert_eq!(
                (preset.bed_width_mm, preset.bed_height_mm),
                (width, height),
                "{id}"
            );
            assert_eq!(preset.max_speed_mm_min, 36_000.0, "{id}");
            assert_eq!(preset.origin, WorkspaceOrigin::TopLeft, "{id}");
            assert_eq!(preset.s_value_max, 1000, "{id}");
            assert_eq!(preset.job_header_gcode, "M14S1\nM15S1\nM16", "{id}");
            assert_eq!(preset.job_footer_gcode, "M6", "{id}");
            assert_eq!(preset.transfer_mode, TransferMode::Synchronous, "{id}");
            // Owners report that the lid does not stop a job sent this way.
            assert_eq!(
                preset.guidance_key.as_deref(),
                Some(if id == "wecreat_vision_pro" {
                    "wecreat_vision_pro"
                } else {
                    "usb_flatbed_rear_lid"
                }),
                "{id}"
            );
            assert!(
                preset
                    .advisory_text
                    .as_deref()
                    .unwrap()
                    .starts_with("Opening the lid may not stop the laser. Keep it closed and stay with the machine. "),
                "{id}"
            );
        }
    }

    /// An owner of a related model found that a frame without its own power
    /// burned at the power the last job left behind.
    #[test]
    fn wecreat_lumos_frames_always_say_that_the_laser_is_off() {
        use beambench_common::geometry::{Bounds, Point2D};
        use beambench_grbl::generate_gcode;
        use beambench_planner::build_frame_plan;

        let ctx = ServiceContext::new();
        for id in [
            "wecreat_lumos",
            "wecreat_lumos_flex",
            "wecreat_lumos_fiber_50w",
        ] {
            let created = save_profile(&ctx, sample_input()).unwrap();
            let profile = apply_profile_preset(&ctx, created.id, id)
                .unwrap_or_else(|error| panic!("{id}: {}", error.message))
                .profile;
            assert!(!profile.laser_on_when_framing, "{id}");
            let mut project = beambench_core::Project::new("Frame");
            project.workspace.bed_width_mm = profile.bed_width_mm;
            project.workspace.bed_height_mm = profile.bed_height_mm;
            project.workspace.origin = profile.origin;
            let plan = build_frame_plan(
                &Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(40.0, 40.0)),
                0.0,
                1200.0,
            );
            let mut config =
                super::super::output::build_gcode_config(&project.optimization, &profile);
            super::super::output::apply_frame_gcode_source(&mut config, &profile, &project, true);
            let gcode = generate_gcode(&plan, &config).unwrap();
            let header = profile.job_header_gcode.lines().count();
            assert!(header > 0, "{id}");
            let last_header = profile.job_header_gcode.lines().last().unwrap();
            let after_header = gcode.iter().position(|line| line == last_header).unwrap() + 1;
            let moves = &gcode[after_header..];
            let first_move = moves
                .iter()
                .position(|line| line.starts_with("G1"))
                .unwrap_or_else(|| panic!("{id}: no frame move in {gcode:?}"));
            assert!(
                moves[..=first_move]
                    .iter()
                    .any(|line| line == "M5" || line.split_whitespace().any(|word| word == "S0")),
                "{id}: the first frame move inherits its power: {gcode:?}"
            );
            for line in moves {
                for word in line.split_whitespace().filter(|word| word.starts_with('S')) {
                    assert_eq!(word, "S0", "{id}: {line} in {gcode:?}");
                }
            }
        }
    }

    #[test]
    fn wecreat_lumos_flex_and_fiber_start_with_the_makers_commands() {
        let presets = release_presets();
        let find = |id: &str| {
            presets
                .iter()
                .find(|preset| preset.id == id)
                .unwrap_or_else(|| panic!("missing laser {id}"))
        };
        let flex = find("wecreat_lumos_flex");
        let fiber = find("wecreat_lumos_fiber_50w");
        assert!(fiber.description.contains("Beta Wi-Fi job transfer"));
        assert!(!flex.description.contains("Beta"));
        for preset in [flex, fiber] {
            assert!(preset.description.starts_with("Experimental"));
            assert_eq!(preset.default_baud_rate, 1_000_000);
            assert_eq!((preset.bed_width_mm, preset.bed_height_mm), (116.0, 116.0));
            assert_eq!(preset.origin, WorkspaceOrigin::TopLeft);
            assert_eq!(preset.transfer_mode, TransferMode::Synchronous);
            assert!(preset.job_header_gcode.contains("M107X-58Y-58"));
            // The job sets its own power. The start commands must not.
            for line in preset.job_header_gcode.lines() {
                assert!(
                    !line.starts_with("M3S") && !line.starts_with("M4S") && !line.starts_with("G1"),
                    "{}: {line}",
                    preset.id
                );
            }
        }
        assert_eq!(flex.max_speed_mm_min, 600_000.0);
        assert_eq!(fiber.max_speed_mm_min, 900_000.0);
        assert!(!flex.job_header_gcode.contains("M18"));
        assert_eq!(
            flex.gcode_sources
                .iter()
                .map(|source| (source.select_gcode.as_str(), source.visible_for_framing))
                .collect::<Vec<_>>(),
            [("M18S1", true), ("M18S0", false)]
        );
        assert!(fiber.gcode_sources.is_empty());
        assert!(fiber.job_header_gcode.lines().any(|line| line == "M18S0"));
        assert!(fiber.job_header_gcode.lines().any(|line| line == "M38F48"));
    }

    #[test]
    fn custom_gcode_dialect_save_roundtrip_and_validation() {
        use beambench_core::{CustomGcodeBaseFlavor, CustomGcodeDialect};

        let ctx = ServiceContext::with_settings(beambench_core::AppSettings::default());
        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Marlin);
        dialect.enabled = true;
        dialect.laser_off = "M107".to_string();
        dialect.allow_live_streaming = false;

        let mut input = sample_input();
        input.custom_gcode_dialect = Some(dialect.clone());
        let saved = save_profile(&ctx, input).expect("valid custom dialect should save");
        assert_eq!(saved.custom_gcode_dialect, Some(dialect));

        let loaded = get_profile(&ctx, ProfileLookup::Id(saved.id)).expect("profile should load");
        assert_eq!(loaded.custom_gcode_dialect, saved.custom_gcode_dialect);

        // Enabled dialect with empty laser_off must fail closed on save.
        let mut bad_dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        bad_dialect.enabled = true;
        bad_dialect.laser_off.clear();
        let mut bad_input = sample_input();
        bad_input.name = "Bad Dialect".to_string();
        bad_input.custom_gcode_dialect = Some(bad_dialect);
        let err = save_profile(&ctx, bad_input).unwrap_err();
        assert!(
            err.message.contains("laser_off"),
            "expected laser_off validation error, got: {}",
            err.message
        );
    }
}

pub fn set_active_profile(
    ctx: &ServiceContext,
    profile_id: Option<MachineProfileId>,
) -> ServiceResult<()> {
    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    if let Some(id) = profile_id
        && !settings.machine_profiles.iter().any(|p| p.id == id)
    {
        return Err(ServiceError::not_found("Profile not found"));
    }
    settings.active_profile_id = profile_id;
    drop(settings);
    drop(settings_edit);
    super::machine::refresh_bsl_session(ctx);
    super::print_and_cut::clear_for_context_change(ctx, "profile_changed");
    super::planning::invalidate_plan_cache(ctx)?;
    persist_settings_to_disk(ctx);
    match profile_id {
        Some(profile_id) => ctx.emit_event(
            "profile.activated",
            json!({
                "profile_id": profile_id,
            }),
        ),
        None => {
            ctx.emit_event("profile.deactivated", json!({}));
            super::machine::restore_active_profile_from_connected_grbl(ctx);
        }
    }
    Ok(())
}
