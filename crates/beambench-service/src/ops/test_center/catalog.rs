use super::{MachineProfile, Serialize};
use crate::ops::profiles::{MachineProfilePreset, apply_preset_fields};
use beambench_common::{ControllerDriverId as D, ControllerSelection};
use beambench_core::{
    MachineConnectionPreference as Connection,
    galvo::{GalvoProfileSettings, GalvoSource},
};

#[derive(Debug, Serialize)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub driver: &'static str,
    pub kind: &'static str,
    pub width: f64,
    pub height: f64,
    pub origin: beambench_core::WorkspaceOrigin,
    pub rotary: bool,
    pub z: bool,
    pub galvo: bool,
    pub model: Option<String>,
    #[serde(skip)]
    pub(super) profile: MachineProfile,
}

// Keep the explicit driver match exhaustive so a new connection choice needs
// a decision here. A generic unknown profile must never pass as stock GRBL.
fn driver(profile: &MachineProfile) -> &'static str {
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
    match profile.firmware_type.trim().to_ascii_lowercase().as_str() {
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
        "lihuiyu" => "lihuiyu",
        "jcz" | "jcz_lmc" | "jcz_galvo" => "jcz",
        "bsl" => "bsl",
        "aliencell_wifi" => "aliencell_wifi",
        _ => "unknown",
    }
}

impl Target {
    fn new(
        kind: &'static str,
        key: &str,
        name: &str,
        driver: &'static str,
        mut profile: MachineProfile,
    ) -> Self {
        // The descriptor is the only public data. Discard endpoint & pairing
        // information before handing an offline profile to an adapter.
        profile.connection_preference = None;
        profile.xtool_v2_credentials = None;
        let (width, height) = (profile.bed_width_mm, profile.bed_height_mm);
        let axes = matches!(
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
            galvo: profile.galvo.is_some(),
            rotary: axes,
            z: axes,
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
        ("lihuiyu", "Lihuiyu M2 / M3 Nano", "lihuiyu", ""),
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
        } else if let Some(preset) = presets.iter().find(|p| {
            if stock.is_empty() {
                adapter == "lihuiyu" && p.firmware_type == "lihuiyu"
            } else {
                p.id == stock
            }
        }) {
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
        if d == "xtool_v2" {
            result.push(Target::new(
                "controller",
                &preset.id,
                &preset.name,
                d,
                profile.clone(),
            ));
        }
        result.push(Target::new("preset", &preset.id, &preset.name, d, profile));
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
