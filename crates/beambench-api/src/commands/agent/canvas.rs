//! Render a windowless host's own canvas with the desktop's CanvasRenderer.
//! The embedded engine can only draw on this request's in-memory surfaces.
mod graphics;
pub(super) use graphics::{expand_paths, install_editor};
mod text;
use super::{live, workspace_state};
use crate::commands::Integrations;
use beambench_common::{CameraArtifactInfo, CameraOverlayRenderView};
use beambench_core::{ObjectData, barcode_gen};
use beambench_service::{
    ServiceContext, ServiceError, ServiceResult,
    ops::{camera, planning, project, workflows::vector::resolve_tab_markers},
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

fn scene(
    ctx: &Arc<ServiceContext>,
    services: &Integrations,
    view: CameraOverlayRenderView,
    surfaces: &mut graphics::Surfaces,
    (width, height): (u32, u32),
) -> ServiceResult<Value> {
    let (project, state, tabs, cylinder, playback) = {
        let _guard = ctx
            .design_transaction_lock
            .try_lock()
            .map_err(|_| ServiceError::busy("Another design operation is running"))?;
        let state = workspace_state(ctx.clone(), services).map_err(ServiceError::internal)?;
        let project = project::require_project(ctx)?;
        let tabs: Vec<_> = project
            .objects
            .iter()
            .filter(|obj| !obj.tabs.is_empty())
            .filter_map(|obj| resolve_tab_markers(ctx, obj.id.to_string()).ok())
            .flatten()
            .map(|m| json!({"worldX":m.world_x,"worldY":m.world_y}))
            .collect();
        let cylinder = project.cylinder_correction.as_ref().and_then(|correction|{
            let status=planning::cylinder_status(ctx).ok()??;
            Some(json!({"axis":correction.axis,"centreMm":status.centre_line_mm,"halfWidthMm":status.reach_limit_mm}))
        });
        let playback = super::preview::frame(ctx, services, &project, &state)
            .map_err(ServiceError::invalid_state)?;
        (project, state, tabs, cylinder, playback)
    };
    let playback = if let Some((mut plan, mut display)) = playback {
        let mut images = json!({});
        for layer in &mut plan.layers {
            for raster in &mut layer.raster_regions {
                if let Some(bitmap) = &mut raster.preview_bitmap {
                    images[raster.sequence.to_string()] = surfaces
                        .decode(&bitmap.png_bytes, false)
                        .map_err(ServiceError::invalid_state)?;
                    bitmap.png_bytes.clear();
                }
            }
        }
        display["plan"] = json!(plan);
        display["images"] = images;
        display
    } else {
        Value::Null
    };
    let settings = {
        let s = ctx
            .settings
            .lock()
            .map_err(|e| ServiceError::internal(e.to_string()))?;
        let profile = s
            .machine_profiles
            .iter()
            .find(|p| Some(p.id) == s.active_profile_id);
        let galvo = profile.is_some_and(|p| {
            p.galvo.is_some()
                || matches!(
                    p.firmware_type.to_ascii_lowercase().as_str(),
                    "bsl" | "jcz" | "jcz_lmc" | "jcz_galvo" | "ezcad2" | "ezcad2_lite"
                )
        });
        json!({"theme":s.ui_theme,"dark":s.dark_mode,"spacing":s.grid_spacing_mm,"unit":s.display_unit,
            "mode":s.artwork_display_mode,"antialiasing":s.antialiasing,"galvo":galvo,"rotary":profile.is_some_and(|p|p.rotary_enabled)})
    };
    let isolation = services
        .session
        .settings
        .lock()
        .map_err(|e| ServiceError::internal(e.to_string()))?
        .prefs["isolation"]
        .as_array()
        .and_then(|a| a.last())
        .cloned();
    let mut images = json!({});
    let mut barcodes = json!({});
    let hidden: std::collections::HashSet<_> = project
        .layers
        .iter()
        .filter(|l| !l.visible)
        .map(|l| l.id)
        .collect();
    for obj in &project.objects {
        if !obj.visible || hidden.contains(&obj.layer_id) {
            continue;
        }
        // Preserve the clone's appearance, but generate its barcode at the
        // clone's own dimensions, matching CanvasRenderer's cache key.
        let resolved = project.resolve_clone(obj);
        let obj = resolved.as_ref().unwrap_or(obj);
        match &obj.data {
            ObjectData::RasterImage { asset_key, .. } if images.get(asset_key).is_none() => {
                let asset = project
                    .assets
                    .iter()
                    .find(|a| a.id.to_string() == *asset_key)
                    .ok_or_else(|| ServiceError::invalid_state("Missing artwork image"))?;
                let bytes = project
                    .asset_data
                    .get(&asset.id)
                    .ok_or_else(|| ServiceError::invalid_state("Missing artwork image data"))?;
                images[asset_key] = surfaces
                    .decode(bytes.as_slice(), asset.media_type.extension() == "svg")
                    .map_err(ServiceError::invalid_state)?;
            }
            ObjectData::Barcode {
                barcode_type,
                data,
                width,
                height,
                options,
                ..
            } => {
                let (w, h) = if barcode_gen::shows_text(*barcode_type, options) {
                    (obj.bounds.width(), obj.bounds.height())
                } else {
                    (*width, *height)
                };
                let path =
                    barcode_gen::generate_barcode_with_options(*barcode_type, data, w, h, options)
                        .map_err(ServiceError::invalid_input)?;
                barcodes[obj.id.to_string()] = json!({"data":obj.data, "path":path.to_svg_d()});
            }
            _ => {}
        }
    }
    let c = camera::get_camera_state(ctx)?;
    let mut camera = Value::Null;
    let measured = c.alignment.as_ref().and_then(|a| {
        a.pattern_fit
            .as_ref()
            .map(|fit| fit.measured_area_mm)
            .map(|area| json!({"areaMm":area,"centeredBedMm":a.centered_bed_mm}))
    });
    let laser = if state["show_last_position"] == true {
        ctx.session.try_lock().ok().and_then(|s| {
            use beambench_common::SessionState::{Alarm, Paused, Ready, Running};
            let machine = s.as_ref()?;
            let status = machine.machine_status();
            (!status.position_unavailable
                && !status.work_position_unavailable
                && machine.capabilities().reports_absolute_position
                && matches!(machine.session_state(), Ready | Running | Paused | Alarm))
            .then_some(status.work_position)
        })
    } else {
        None
    };
    if c.display.overlay_visible
        && c.display.overlay_opacity > 0.
        && c.display.effective_transform.is_some()
        && let Some(frame) = c.frame
    {
        let (exposure, shadows) = if beambench_service::persist::config_dir().is_some() {
            live::tone().map_err(ServiceError::internal)?
        } else {
            (0., 0.)
        };
        let bytes = std::fs::read(&frame.file_path)?;
        let url = surfaces
            .decode(&bytes, false)
            .map_err(ServiceError::invalid_state)?;
        let warp = c
            .alignment
            .filter(|_| c.overlay_ready)
            .and_then(|a| a.image_warp);
        camera = json!({"frame":frame,"display":c.display,"centered_bed_mm":c.centered_bed_mm,
            "tone":{"exposure":exposure,"shadows":shadows},"warp":warp,"url":url});
    }
    Ok(
        json!({"width":width,"height":height,"workspace":project.workspace,"layers":project.layers,
        "playback":playback,"measured":measured,"laser":laser,"objects":project.objects,"view":state,"tabs":tabs,"cylinder":cylinder,"fit":matches!(view,CameraOverlayRenderView::Fit),
        "settings":settings,"isolation":isolation,"camera":camera,"images":images,"barcodes":barcodes}),
    )
}

static PAINTER: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

pub async fn render(
    ctx: Arc<ServiceContext>,
    services: Arc<Integrations>,
    path: PathBuf,
    view: CameraOverlayRenderView,
    keep: bool,
    size: (u32, u32),
    frame_id: Option<String>,
) -> ServiceResult<Value> {
    if size.0 == 0
        || size.1 == 0
        || size.0 > 32767
        || size.1 > 32767
        || u64::from(size.0) * u64::from(size.1) > 40_000_000
    {
        return Err(ServiceError::invalid_input(
            "Canvas dimensions must be positive, at most 32767 per side and 40 million pixels total",
        ));
    }
    let permit = PAINTER
        .acquire()
        .await
        .map_err(|e| ServiceError::internal(e.to_string()))?;
    let svc = ctx.clone();
    let (bytes, drawn, captured_at) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut surfaces = graphics::Surfaces::default();
        let scene = scene(&svc, &services, view, &mut surfaces, size)?;
        let drawn = scene["camera"]["frame"]["handle_id"].clone();
        if frame_id.is_some_and(|id| drawn != id) {
            return Err(ServiceError::invalid_state(
                "Requested camera frame is hidden, unavailable or has been replaced.",
            ));
        }
        let captured_at = scene["camera"]["frame"]["captured_at"].clone();
        let bytes = graphics::paint(surfaces, scene).map_err(ServiceError::invalid_state)?;
        Ok::<_, ServiceError>((bytes, drawn, captured_at))
    })
    .await
    .map_err(|e| ServiceError::internal(e.to_string()))??;
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&path, &bytes).await?;
    camera::remember_render_artifact(
        &ctx,
        CameraArtifactInfo {
            path: path.to_string_lossy().into_owned(),
            bytes: bytes.len() as u64,
            temporary: !keep,
        },
    )?;
    Ok(json!({
        "schema_version": camera::CAMERA_AGENT_SCHEMA_VERSION,
        "path": path, "bytes": bytes.len(), "temporary": !keep,
        "view": view, "format": "png", "width": size.0, "height": size.1,
        "camera_drawn": drawn.is_string(), "frame_id": drawn, "captured_at": captured_at
    }))
}

#[cfg(test)]
mod tests {
    use super::graphics::{Surfaces, paint};
    use serde_json::{Value, json};

    // At 100% one millimetre spans two pixels. The bed starts at (60, 60).
    fn example() -> Value {
        json!({
            "width":320,"height":240,"workspace":{"bed_width_mm":100,"bed_height_mm":60,"origin":"top_left"},
            "layers":[{"id":"red","color_tag":"#ed0000","visible":true,"entries":[],"order_index":0}],
            "objects":[{"id":"part","layer_id":"red","visible":true,"z_index":0,
                "bounds":{"min":{"x":20,"y":10},"max":{"x":80,"y":50}},
                "transform":{"a":1,"b":0,"c":0,"d":1,"tx":0,"ty":0},
                "data":{"type":"shape","kind":"rectangle","corner_radius":4,"width":60,"height":40}}],
            "images":{},"barcodes":{},
            "view":{"grid":false,"zoom":100,"offset":[50,30],"selected_ids":[]},
            "settings":{"theme":"light","dark":false,"mode":"filled","unit":"mm","spacing":10,"antialiasing":true}
        })
    }

    fn rgb(buffers: Surfaces, input: Value) -> image::RgbImage {
        let png = paint(buffers, input).unwrap();
        image::load_from_memory(&png).unwrap().into_rgb8()
    }

    #[test]
    fn embedded_canvas_paints_workspace_layer_selection_and_view() {
        let mut input = example();
        let image = rgb(Surfaces::default(), input.clone());
        assert_eq!(image.dimensions(), (320, 240));
        assert_eq!(image.get_pixel(160, 120).0, [237, 0, 0]);
        assert_ne!(image.get_pixel(70, 70), image.get_pixel(160, 120));
        assert_eq!(image, rgb(Surfaces::default(), input.clone()));
        input["view"]["selected_ids"] = json!(["part"]);
        let selected = rgb(Surfaces::default(), input.clone());
        assert!(image != selected);
        input["view"]["offset"] = json!([100, 30]);
        let shifted = rgb(Surfaces::default(), input);
        assert_ne!(image.get_pixel(160, 120), shifted.get_pixel(160, 120));
        assert!(super::text::width("12px sans-serif".into(), "123".into()) > 0.);
    }

    #[test]
    fn vector_paths_use_the_desktop_parser_and_respect_layer_visibility() {
        let mut input = example();
        input["objects"][0]["data"] = json!({"type":"vector_path","closed":true,
            "path_data":"M0 0 H60 V40 H0 Z M20 10 H40 V30 H20 Z"});
        let image = rgb(Surfaces::default(), input.clone());
        assert_eq!(image.get_pixel(120, 120).0, [237, 0, 0]);
        assert_eq!(image.get_pixel(160, 120), image.get_pixel(80, 120));
        input["layers"][0]["visible"] = json!(false);
        let hidden = rgb(Surfaces::default(), input);
        assert_eq!(hidden.get_pixel(120, 120), hidden.get_pixel(80, 120));
    }

    #[test]
    fn raster_color_and_masks_are_preserved_without_external_assets() {
        let mut input = example();
        let mut buffers = Surfaces::default();
        let source=br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="black"/></svg>"#;
        input["images"]["photo"] = buffers.decode(source, true).unwrap();
        let mut mask = input["objects"][0].clone();
        mask["id"] = json!("mask");
        mask["visible"] = json!(false);
        mask["bounds"]["max"]["x"] = json!(50);
        input["objects"][0]["data"] = json!({"type":"raster_image","asset_key":"photo","original_width_px":8,"original_height_px":8,
            "masks":[{"object_id":"mask","polarity":"keep_inside"}]});
        input["objects"].as_array_mut().unwrap().push(mask);
        let image = rgb(buffers, input);
        assert_eq!(image.get_pixel(120, 120).0, [237, 0, 0]);
        assert_eq!(image.get_pixel(200, 120), image.get_pixel(80, 120));
    }

    #[test]
    fn playback_paints_bitmap_rows_and_inverts_the_burn_in_dark_mode() {
        let render = |seconds: f64, invert: bool| {
            let mut input = example();
            let mut buffers = Surfaces::default();
            let source=br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="black"/></svg>"#;
            let img = buffers.decode(source, true).unwrap();
            let runs:Vec<_>=(0..8).map(|row|json!({"y_mm":12.5+row as f64*5.,"start_x_mm":20,"end_x_mm":80,"direction":"left_to_right"})).collect();
            input["playback"] = json!({
                "plan":{"travel_moves":[],"stats":{"estimated_duration_secs":10},
                "layers":[{"layer_id":"red","vector_paths":[],"raster_regions":[{
                    "bounds":input["objects"][0]["bounds"],"sequence":0,"duration_secs":10,
                    "line_count":8,"line_interval_mm":5,"speed_mm_min":600,
                    "scan_axis":"horizontal","scan_angle_deg":0,"direction_mode":"unidirectional",
                    "local_origin_mm":{"x":20,"y":10},"local_width_mm":60,"local_height_mm":40,
                    "run_extents":runs,"preview_bitmap":{"width_px":8,"height_px":8,"png_bytes":[]}
                }]}]},
                "display":{"invert":invert,"progress":true},"seconds":seconds,"images":{"0":img}
            });
            rgb(buffers, input)
        };
        let mid = render(5., false);
        let light = render(10., false);
        let dark = render(10., true);
        assert!(mid != light);
        assert!(light.get_pixel(155, 119)[0] < 32);
        assert!(dark.get_pixel(155, 119)[0] > 220);
    }

    #[test]
    fn embedded_photos_obey_exif_orientation() {
        use image::ImageEncoder;
        let mut jpeg = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new(&mut jpeg);
        // TIFF IFD0 with one orientation tag, 6 (90 degrees clockwise).
        encoder.set_exif_metadata(b"II*\x00\x08\x00\x00\x00\x01\x00\x12\x01\x03\x00\x01\x00\x00\x00\x06\x00\x00\x00\x00\x00\x00\x00".to_vec()).unwrap();
        encoder
            .write_image(&[230, 10], 2, 1, image::ExtendedColorType::L8)
            .unwrap();
        let handle = Surfaces::default().decode(&jpeg, false).unwrap();
        assert_eq!(
            (handle["width"].as_u64(), handle["height"].as_u64()),
            (Some(1), Some(2))
        );
    }

    #[test]
    fn camera_pixels_are_positioned_and_toned_by_the_canvas_renderer() {
        let mut input = example();
        input["objects"] = json!([]);
        let mut buffers = Surfaces::default();
        let mut pixmap = tiny_skia::Pixmap::new(80, 80).unwrap();
        pixmap.fill(tiny_skia::Color::from_rgba8(100, 60, 10, 255));
        let handle = buffers
            .decode(&pixmap.encode_png().unwrap(), false)
            .unwrap();
        input["camera"] = json!({"frame":{"handle_id":"cam","width_px":80,"height_px":80},
            "warp":{"output_width_px":80,"output_height_px":80,"radial_coefficient":0,
                "homography":[1,0,0,0,1,0,0,0,1]},
            "url":handle,"tone":{"exposure":0.5,"shadows":0},
            "display":{"overlay_opacity":1.0,"effective_transform":{"translation_x":45,"translation_y":25,"scale":0.125,"rotation_deg":90}}});
        let image = rgb(buffers, input);
        assert_eq!(image.get_pixel(140, 120).0, [200, 120, 20]);
        assert_eq!(image.get_pixel(160, 120), image.get_pixel(80, 120));
    }
}
