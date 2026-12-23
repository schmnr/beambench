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
pub(super) fn unsupported(target: &Target, id: &str) -> Option<&'static str> {
    use beambench_core::galvo::GalvoSourceKind;
    let d = target.driver;
    if d == "bsl"
        && target.profile.galvo.as_ref().is_some_and(|g| {
            !g.sources
                .iter()
                .any(|s| matches!(s.kind, GalvoSourceKind::Fiber | GalvoSourceKind::Diode))
        })
    {
        return Some("BSL marking pulses require a fiber or diode source.");
    }
    let gcode_axes = matches!(
        d,
        "grbl" | "grbl_hal" | "fluid_nc" | "generic_grbl" | "marlin" | "snapmaker" | "smoothieware"
    );
    let galvo = matches!(d, "jcz" | "bsl");
    match id {
        "rotary" if !gcode_axes && !galvo => {
            Some("This fixture needs G-code Y substitution or a galvo rotary.")
        }
        "focus" if !galvo && !gcode_axes => Some("This fixture needs independent Z stepping."),
        "dots" if d == "smoothieware" || (!gcode_axes && !matches!(d, "laserpecker" | "ruida")) => {
            Some("No powered dot fixture on this adapter.")
        }
        "grayscale" if matches!(d, "lihuiyu" | "trocen" | "topwisdom" | "hpgl") => {
            Some("No grayscale power modulation.")
        }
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
    if let Some(reason) = unsupported(target, id) {
        return Err(format!("unsupported: {reason}"));
    }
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
            profile.rotary_mm_per_rotation = 100.;
            profile.rotary_enabled = true;
            profile.rotary_axis = beambench_core::RotaryAxis::Y;
        }
        "focus" if !galvo => profile.supports_z_moves = true,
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
