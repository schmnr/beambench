use super::{MachineProfile, Project, Serialize, Target};
use crate::ops::project::new_project_workspace_from_machine_profile;
use beambench_common::{
    AnchorPoint, RasterMode, StartFromMode,
    geometry::{Bounds, Point2D},
};
use beambench_core::{
    Asset, AssetMediaType, Layer, OperationType, WorkspaceOrigin,
    object::{ObjectData, ProjectObject, ShapeKind},
};

#[derive(Debug, Serialize)]
pub struct Fixture {
    pub id: &'static str,
    pub name: &'static str,
}

pub(super) const FIXTURES: &[Fixture] = &[
    Fixture {
        id: "vector",
        name: "Vector · two power levels",
    },
    Fixture {
        id: "passes",
        name: "Two passes near bed edge",
    },
    Fixture {
        id: "raster",
        name: "Binary raster · overscan",
    },
    Fixture {
        id: "grayscale",
        name: "Grayscale ramp",
    },
    Fixture {
        id: "dots",
        name: "Dot dwell",
    },
    Fixture {
        id: "focus",
        name: "Two passes · Z step",
    },
    Fixture {
        id: "rotary",
        name: "Rotary motion",
    },
];

// A known limitation is different from a regression in an expected compiler.
// Keep eligibility independent of the result of the compilation itself.
pub(super) fn unsupported(
    target: &Target,
    id: &str,
) -> Option<(super::UnsupportedReason, &'static str)> {
    use super::UnsupportedReason::*;
    let d = target.driver;
    if target.status_only {
        return Some((DriverUnsupported, crate::bsl_runtime::NEEDS_OWN_SETTINGS));
    }
    let preset = target.profile.preset_id.as_deref().unwrap_or_default();
    match (d, id) {
        ("trocen", "dots" | "grayscale") => None,
        ("hpgl", "grayscale") => Some((
            ModeRestriction,
            "HPGL exports constant pen strokes. It cannot vary power to reproduce shades.",
        )),
        ("trocen" | "topwisdom" | "hpgl", "rotary" | "focus" | "dots" | "grayscale") => Some((
            ModeRestriction,
            "This offline exporter does not encode this operation.",
        )),
        ("xtool_d1", "focus") => Some((HardwareLimit, "Stock D1 and D1 Pro focus is manual.")),
        ("lihuiyu", "focus") => Some((HardwareLimit, "The stock Nano has no independent Z axis.")),
        ("lihuiyu", "grayscale") if preset == "k40_lihuiyu_m2_nano" => Some((
            HardwareLimit,
            "M2 Nano power is set on the panel. Binary dithering is available.",
        )),
        ("lihuiyu", "grayscale") => Some((
            ModeRestriction,
            "M2-compatible output is binary. M3 per-pixel modulation is unverified.",
        )),
        ("smoothieware", "dots") => Some((
            ModeRestriction,
            "Standard Smoothieware laser output requires movement.",
        )),
        ("xtool_d1" | "laserpecker", "rotary")
            if super::gcode::chuck_pitch(d, preset).is_some() =>
        {
            None
        }
        ("laserpecker", "rotary") if preset.contains("_slide") => Some((
            ModeRestriction,
            "Slide and rotary require different LaserPecker modes.",
        )),
        ("aliencell_wifi", "rotary" | "focus") if super::archive::is_x1(&target.profile) => None,
        ("xtool_d1" | "xtool_m1" | "xtool_v2" | "aliencell_wifi" | "laserpecker", "rotary") => {
            Some((
                DriverUnsupported,
                "This adapter lacks verified native rotary output. Generic axis substitution is unavailable.",
            ))
        }
        ("lihuiyu", "rotary") => Some((
            Unverified,
            "Rotary needs Current Position. The Nano cannot report it and has no verified rotary calibration.",
        )),
        ("xtool_v2", "focus") if super::archive::focus_supported(&target.profile) => None,
        ("xtool_m1" | "xtool_v2" | "aliencell_wifi" | "laserpecker", "focus") => Some((
            Unverified,
            "Per-pass Z stepping is unverified, including on machines with autofocus.",
        )),
        ("bsl", "focus") if target.profile.relative_lift_blocked() => Some((
            Unverified,
            "Relative Z steps are unavailable on this lift. Verify material height at the machine.",
        )),
        ("bsl", "dots") => Some((
            DriverUnsupported,
            "The galvo planner rejects stationary Dot Mode.",
        )),
        ("xtool_d1" | "xtool_m1" | "xtool_v2" | "aliencell_wifi" | "lihuiyu", "dots") => Some((
            Unverified,
            "No verified native 20 ms stationary marking command.",
        )),
        _ => None,
    }
}

pub(super) fn build(
    target: &Target,
    profile: &mut MachineProfile,
    id: &str,
) -> Result<Project, String> {
    let fixture = FIXTURES
        .iter()
        .find(|f| f.id == id)
        .ok_or("Unknown test job")?;
    let d = target.driver;
    let galvo = matches!(d, "jcz" | "bsl");
    // All fixtures are independent of the owner's installed attachments.
    // The current-project path retains their saved axis and calibration.
    profile.rotary_enabled = false;
    match id {
        "rotary" if !galvo => {
            profile.rotary_type = beambench_core::RotaryType::Chuck;
            profile.rotary_reverse_direction = false;
            profile.rotary_object_diameter_mm = 100. / std::f64::consts::PI;
            profile.rotary_mm_per_rotation =
                super::gcode::chuck_pitch(d, profile.preset_id.as_deref().unwrap_or_default())
                    .unwrap_or(100.);
            profile.rotary_enabled = true;
            profile.rotary_axis = beambench_core::RotaryAxis::Y;
            if d == "ruida" {
                profile.ruida_rotary_steps_per_rotation = 10_000;
                profile.ruida_rotary_axis = beambench_core::RuidaRotaryAxis::Y;
            }
        }
        "focus" if !galvo => {
            profile.supports_z_moves = true;
            if d == "xtool_v2" && super::archive::relative_focus(profile) {
                // Virtual clearance only. Never replace a saved measurement.
                profile.xtool_v2_focus_v_mm = Some(12.);
            }
            if d == "ruida" {
                profile.ruida_table_axis = beambench_core::RuidaTableAxis::Z;
                profile.z_move_feed_mm_min = 300.;
            }
        }
        _ => {}
    }
    let mut job = Project::new(fixture.name);
    job.machine_profile_id = Some(profile.id);
    job.workspace = new_project_workspace_from_machine_profile(profile);
    if matches!(d, "xtool_m1" | "xtool_v2") {
        job.material_height_mm = Some(3.);
    }
    job.start_from = if d == "xtool_d1" || (profile.rotary_enabled && !target.galvo) {
        job.job_origin = match job.workspace.origin {
            WorkspaceOrigin::TopLeft => AnchorPoint::TopLeft,
            WorkspaceOrigin::TopRight => AnchorPoint::TopRight,
            WorkspaceOrigin::BottomLeft => AnchorPoint::BottomLeft,
        };
        StartFromMode::CurrentPosition
    } else {
        StartFromMode::AbsoluteCoords
    };
    let w = target.width;
    let h = target.height;
    let size = (w.min(h) * 0.12).min(if matches!(id, "raster" | "grayscale") {
        4.
    } else {
        16.
    });
    let (x, y) = if id == "passes" {
        (w - size - 2., h - size - 2.)
    } else {
        ((w - size) * 0.5, (h - size) * 0.5)
    };
    let image = matches!(id, "raster" | "grayscale");
    let mut layer = Layer::new(
        "Test",
        if image {
            OperationType::Image
        } else {
            OperationType::Line
        },
    );
    let entry = layer.primary_entry_mut();
    entry.power_percent = profile.max_power_percent.min(45.);
    entry.speed_mm_min = profile
        .max_speed_mm_min
        .min(if target.galvo { 12000. } else { 1200. });
    let object = if image {
        let settings = entry
            .raster_settings
            .as_mut()
            .ok_or("Missing raster settings")?;
        settings.mode = if id == "raster" {
            RasterMode::Threshold
        } else {
            RasterMode::Grayscale
        };
        settings.line_interval_mm = if profile
            .preset_id
            .as_deref()
            .is_some_and(|id| id.starts_with("longer_nano_"))
        {
            0.09
        } else {
            0.1
        };
        settings.dpi = settings.effective_dpi();
        settings.overscan_mm = 1.;
        let mut png = std::io::Cursor::new(Vec::new());
        let pixels = image::GrayImage::from_fn(8, 8, |x, y| {
            image::Luma([if id == "raster" {
                if (x / 2 + y / 2) % 2 == 0 { 0 } else { 255 }
            } else {
                (x * 32) as u8
            }])
        });
        image::DynamicImage::ImageLuma8(pixels)
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        let bytes = png.into_inner();
        let asset = Asset::new(
            "test.png",
            AssetMediaType::Png,
            bytes.len() as u64,
            Some(8),
            Some(8),
        );
        let asset_key = asset.id.to_string();
        job.add_asset(asset, bytes);
        ObjectData::RasterImage {
            asset_key,
            original_width_px: 8,
            original_height_px: 8,
            adjustments: None,
            masks: Vec::new(),
        }
    } else {
        let settings = entry
            .vector_settings
            .as_mut()
            .ok_or("Missing vector settings")?;
        if id == "passes" || (!galvo && id == "focus") {
            settings.passes = 2;
        }
        if !galvo && id == "focus" {
            entry.z_step_per_pass_mm = -0.5;
        }
        if id == "dots" {
            settings.dot_mode_enabled = true;
            settings.dot_time_ms = 20.;
            settings.dot_spacing_mm = 2.;
        }
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: size,
            height: size,
            corner_radius: 0.,
        }
    };
    job.add_object(ProjectObject::new(
        "Square",
        layer.id,
        Bounds::new(Point2D::new(x, y), Point2D::new(x + size, y + size)),
        object,
    ));
    job.add_layer(layer);
    if id == "vector" {
        let mut inner = Layer::new("Inner", OperationType::Line);
        inner.primary_entry_mut().speed_mm_min = job.layers[0].primary_entry().speed_mm_min;
        inner.primary_entry_mut().power_percent = job.layers[0].primary_entry().power_percent * 0.5;
        job.add_object(ProjectObject::new(
            "Inner",
            inner.id,
            Bounds::new(
                Point2D::new(x + size * 0.25, y + size * 0.25),
                Point2D::new(x + size * 0.75, y + size * 0.75),
            ),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: size / 2.,
                height: size / 2.,
                corner_radius: 0.,
            },
        ));
        job.add_layer(inner);
    }
    if galvo && matches!(id, "focus" | "rotary") {
        super::boards::configure_galvo_fixture(profile, &mut job, id)?;
    }
    Ok(job)
}
