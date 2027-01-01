use super::{MachineProfile, Serialize};
use crate::ops::profiles::{MachineProfilePreset, apply_preset_fields};
use beambench_common::{ControllerDriverId as D, ControllerSelection};
use beambench_core::{
    MachineConnectionPreference as Connection,
    galvo::{GalvoProfileSettings, GalvoSource},
};

#[derive(Clone, Debug, Serialize)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub driver: &'static str,
    pub kind: &'static str,
    pub width: f64,
    pub height: f64,
    pub origin: beambench_core::WorkspaceOrigin,
    pub rotary: bool,
    /// Manual Z jogging in the simulator. Per-pass focus is tested separately.
    pub z: bool,
    pub galvo: bool,
    pub status_only: bool,
    pub model: Option<String>,
    /// A controller backed by a stock preset covers both catalog entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_name: Option<String>,
    #[serde(skip)]
    pub(super) profile: MachineProfile,
    #[serde(skip)]
    pub(super) depth_map_output: beambench_planner::DepthMapOutput,
}

// Keep the explicit driver match exhaustive so a new connection choice needs
// a decision here. A generic unknown profile must never pass as stock GRBL.
fn driver(profile: &MachineProfile) -> &'static str {
    let firmware = profile.firmware_type.trim().to_ascii_lowercase();
    let preset = profile.preset_id.as_deref().unwrap_or_default();
    // A USB board profile can retain a previous serial preference when
    // applying a preset. Never route its jobs through that old adapter.
    match firmware.as_str() {
        "topwisdom" => return "topwisdom",
        "bsl" => return "bsl",
        "jcz" | "jcz_lmc" | "jcz_galvo" | "ezcad2" | "ezcad2_lite" => return "jcz",
        "lihuiyu" => return "lihuiyu",
        _ => {}
    }
    // Match presetSerialDriver in the desktop. Regular LP profiles still
    // store "grbl", including when replacing a prior serial preference.
    if matches!(firmware.as_str(), "grbl" | "laser_pecker") && preset.starts_with("laserpecker_lp")
    {
        return "laserpecker";
    }
    if profile.uses_snapmaker_2_preset() {
        return "snapmaker";
    }
    if firmware == "smoothieware" && preset.starts_with("k40_") {
        return "smoothieware";
    }
    if profile.uses_ruida_rotary() {
        return "ruida";
    }
    if let Some(
        Connection::Serial {
            controller_selection,
            ..
        }
        | Connection::Network {
            controller_selection,
            ..
        },
    ) = &profile.connection_preference
    {
        match controller_selection {
            ControllerSelection::GenericGrblCompatible => return "generic_grbl",
            ControllerSelection::KnownDriver { driver } => {
                return match driver {
                    D::Grbl => "grbl",
                    D::GrblHal => "grbl_hal",
                    D::FluidNc => "fluid_nc",
                    D::LaserPecker => "laserpecker",
                    D::XToolM1 => "xtool_m1",
                    D::XToolD1 => "xtool_d1",
                    D::XToolV2 => "xtool_v2",
                    D::Marlin => "marlin",
                    D::Snapmaker => "snapmaker",
                    D::Smoothieware => "smoothieware",
                    D::Ruida => "ruida",
                    D::Lihuiyu => "lihuiyu",
                    D::JczGalvo => "jcz",
                    D::AliencellWifi => "aliencell_wifi",
                    D::Unknown => "unknown",
                };
            }
            ControllerSelection::Unknown => return "unknown",
            ControllerSelection::AutoDetect => {}
        }
    }
    match firmware.as_str() {
        // LX1/LX1 Max (serial) and LX2 (TCP) share the named adapter.
        // Keep an explicit connection choice on a saved LX profile.
        "grbl" if crate::ops::planning::is_laserpecker_lx_preset(preset) => "laserpecker",
        "grbl" => "grbl",
        "fluidnc" | "fluid_nc" | "fluid-nc" => "fluid_nc",
        "grbl_hal" | "grblhal" | "grbl-hal" => "grbl_hal",
        "laser_pecker" | "laserpecker" => "laserpecker",
        "xtool_d1" => "xtool_d1",
        "xtool_m1" => "xtool_m1",
        "xtool_v2" => "xtool_v2",
        "marlin" => "marlin",
        "snapmaker" => "snapmaker",
        "smoothieware" => "smoothieware",
        "ruida" => "ruida",
        "aliencell_wifi" => "aliencell_wifi",
        _ => "unknown",
    }
}

impl Target {
    pub(super) fn matches_id(&self, id: &str) -> bool {
        self.id == id
            || id
                .strip_prefix("preset:")
                .is_some_and(|p| self.preset_id.as_deref() == Some(p))
    }

    fn new(
        kind: &'static str,
        key: &str,
        name: &str,
        driver: &'static str,
        mut profile: MachineProfile,
    ) -> Self {
        // Resolve driver-dependent planning before discarding the endpoint.
        let depth_map_output = crate::ops::planning::depth_map_output(&profile);
        if driver == "ruida" {
            profile.firmware_type = "ruida".into();
        }
        // The descriptor is the only public data. Discard endpoint & pairing
        // information before handing an offline profile to an adapter.
        profile.connection_preference = None;
        profile.xtool_v2_credentials = None;
        let (width, height) = (profile.bed_width_mm, profile.bed_height_mm);
        // The release runner must never read an installed catalog. Saved
        // profiles in the interactive tool also honor signed catalog updates.
        let status_only = driver == "bsl"
            && if kind == "profile" {
                !crate::bsl_runtime::marking_profile_supported(&profile)
            } else {
                profile
                    .galvo
                    .as_ref()
                    .is_none_or(|galvo| galvo.sources.is_empty())
            };
        let axes = !status_only
            && matches!(
                driver,
                "grbl"
                    | "grbl_hal"
                    | "fluid_nc"
                    | "generic_grbl"
                    | "marlin"
                    | "snapmaker"
                    | "smoothieware"
                    | "ruida"
                    | "jcz"
                    | "bsl"
            );
        Self {
            id: format!("{kind}:{key}"),
            name: name.into(),
            driver,
            kind,
            width,
            height,
            origin: profile.preferred_default_origin.unwrap_or(profile.origin),
            model: profile.xtool_v2_model.clone(),
            preset_id: None,
            preset_name: None,
            galvo: profile.galvo.is_some(),
            status_only,
            depth_map_output,
            rotary: axes,
            z: axes && !profile.relative_lift_blocked(),
            profile,
        }
    }
}

pub(super) fn targets(
    presets: Vec<MachineProfilePreset>,
    saved: Vec<MachineProfile>,
) -> Vec<Target> {
    let mut result = Vec::new();
    for (key, name, adapter, stock) in [
        ("grbl", "GRBL · USB", "grbl", ""),
        ("grbl_tcp", "GRBL · TCP", "grbl", ""),
        ("fluid_nc", "FluidNC", "fluid_nc", ""),
        ("grbl_hal", "grblHAL", "grbl_hal", ""),
        (
            "generic_grbl",
            "Generic GRBL-compatible",
            "generic_grbl",
            "",
        ),
        (
            "laserpecker",
            "LaserPecker",
            "laserpecker",
            "laserpecker_lx1",
        ),
        ("marlin", "Marlin", "marlin", ""),
        ("snapmaker", "Snapmaker 2.0", "snapmaker", ""),
        ("smoothieware", "Smoothieware", "smoothieware", ""),
        (
            "xtool_d1",
            "xTool D1 · USB",
            "xtool_d1",
            "xtool_d1_5w_10w_usb",
        ),
        (
            "xtool_d1_pro",
            "xTool D1 Pro · Wi-Fi",
            "xtool_d1",
            "xtool_d1_pro_20w_wifi",
        ),
        ("xtool_m1", "xTool M1", "xtool_m1", "xtool_m1_original"),
        (
            "aliencell_wifi",
            "Aliencell · Wi-Fi",
            "aliencell_wifi",
            "aliencell_x1_wifi",
        ),
        ("ruida", "Ruida RDC6442S", "ruida", ""),
        (
            "lihuiyu",
            "Lihuiyu M2 Nano",
            "lihuiyu",
            "k40_lihuiyu_m2_nano",
        ),
        ("jcz", "JCZ LMC", "jcz", ""),
        ("bsl", "BSL galvo", "bsl", ""),
        ("trocen", "Trocen (.ud5)", "trocen", ""),
        ("topwisdom", "TopWisdom (.out)", "topwisdom", ""),
        ("hpgl", "HPGL (.plt)", "hpgl", ""),
    ] {
        let mut profile = MachineProfile {
            firmware_type: adapter.into(),
            ..Default::default()
        };
        if matches!(adapter, "jcz" | "bsl") {
            profile.bed_width_mm = 110.;
            profile.bed_height_mm = 110.;
            profile.galvo = Some(GalvoProfileSettings {
                field_width_mm: 110.,
                field_height_mm: 110.,
                sources: vec![GalvoSource::default()],
                ..Default::default()
            });
        } else if let Some(preset) = presets.iter().find(|p| p.id == stock) {
            apply_preset_fields(&mut profile, preset);
        }
        let kind = if matches!(adapter, "trocen" | "topwisdom" | "hpgl") {
            "export"
        } else {
            "controller"
        };
        result.push(Target::new(kind, key, name, adapter, profile));
    }
    for preset in presets {
        let mut profile = MachineProfile::default();
        apply_preset_fields(&mut profile, &preset);
        let d = driver(&profile);
        // Keep a single target for the exact default configuration. The
        // eight V2 models also need controller fault and control coverage.
        // Never merge by display name, driver alone, or a user's preset ID.
        let covered = result.iter_mut().find(|target| {
            target.kind == "controller"
                && target.driver == d
                && target.profile.preset_id.as_deref() == Some(preset.id.as_ref())
        });
        let target = if let Some(existing) = covered {
            existing
        } else {
            let kind = if d == "xtool_v2" {
                "controller"
            } else {
                "preset"
            };
            result.push(Target::new(kind, &preset.id, &preset.name, d, profile));
            result.last_mut().unwrap()
        };
        target.preset_id = Some(preset.id.to_string());
        target.preset_name = Some(preset.name.to_string());
    }
    for profile in saved {
        let name = profile.name.clone();
        result.push(Target::new(
            "profile",
            &profile.id.to_string(),
            &name,
            driver(&profile),
            profile,
        ));
    }
    result
}
