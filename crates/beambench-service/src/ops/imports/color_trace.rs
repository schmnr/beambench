use super::*;
use std::collections::BTreeSet;

/// Split flat artwork without changing the bitmap or enabling extra passes.
pub fn trace_image_colors(
    ctx: &ServiceContext,
    object_id: ObjectId,
    boundary: Option<TraceBoundaryPx>,
) -> ServiceResult<Vec<ProjectObject>> {
    ctx.atomic_edit(|| separate(ctx, object_id, boundary))
}

fn separate(
    ctx: &ServiceContext,
    object_id: ObjectId,
    boundary: Option<TraceBoundaryPx>,
) -> ServiceResult<Vec<ProjectObject>> {
    let source = load_trace_source_snapshot(ctx, object_id)?;
    let (w, h) = (source.width_px, source.height_px);
    let region = normalize_trace_boundary(boundary, w, h)?.unwrap_or(NormalizedTraceBoundaryPx {
        x: 0,
        y: 0,
        width: w,
        height: h,
    });
    let area = u64::from(region.width) * u64::from(region.height);
    if area == 0 || area > 8_000_000 {
        return Err(ServiceError::invalid_input(
            "Select up to 8 million pixels to separate colors.",
        ));
    }
    let original = ctx.trace_preview_source_cache.lock()
            .map_err(|e| lock_err("trace_preview_source_cache", e))?
            .original_colors(&source.image_data)
            .ok_or_else(|| ServiceError::invalid_input("Reimport the original color bitmap (up to 32 MiB) to separate colors. Saved images contain grayscale only."))?;
    if u64::from(w) * u64::from(h) > 32_000_000 {
        return Err(ServiceError::invalid_input(
            "Use a source image up to 32 megapixels.",
        ));
    }
    let decoded = beambench_raster::decode::decode_image_oriented(&original)
        .map_err(|e| ServiceError::invalid_input(format!("Cannot read bitmap: {e}")))?;
    if (decoded.width(), decoded.height()) != (w, h) {
        return Err(ServiceError::invalid_input(
            "Bitmap size has changed. Reimport the image.",
        ));
    }
    let img = decoded
        .crop_imm(region.x, region.y, region.width, region.height)
        .into_rgba8();
    drop(decoded);
    drop(original);
    let mut colors = BTreeSet::new();
    let ink = |pixel: &image::Rgba<u8>| {
        let [r, g, b, a] = pixel.0;
        (a >= 128 && [r, g, b] != [255; 3]).then_some([r, g, b])
    };
    let mut transitions = 0;
    for row in img.rows() {
        let mut last = None;
        for pixel in row {
            let color = ink(pixel);
            if color == last {
                continue;
            }
            transitions += 1;
            last = color;
            if let Some(rgb) = color {
                colors.insert(rgb);
            }
            if colors.len() > MAX_AUTO_COLOR_LAYERS || transitions > 200_000 {
                return Err(ServiceError::invalid_input(
                    "Use simpler, flat artwork with up to 16 solid colors or select a smaller region.",
                ));
            }
        }
    }
    if area * colors.len() as u64 > 48_000_000 {
        return Err(ServiceError::invalid_input(
            "Select a smaller region to trace this many colors.",
        ));
    }
    let config = TraceConfig {
        supersample_factor: 1,
        turdsize: 0,
        ..Default::default()
    };
    let mut groups = Vec::new();
    let mut total = 0;
    for rgb @ [r, g, b] in colors {
        let mask = image::GrayImage::from_fn(region.width, region.height, |x, y| {
            image::Luma([if ink(img.get_pixel(x, y)) == Some(rgb) {
                0
            } else {
                255
            }])
        });
        let paths = beambench_core::trace::trace_image_preview_fast(&mask, &config);
        total += paths.len();
        if total > 5000 {
            return Err(ServiceError::invalid_input(
                "Too many contours. Select a smaller region.",
            ));
        }
        if !paths.is_empty() {
            groups.push((format!("#{r:02X}{g:02X}{b:02X}"), paths));
        }
    }
    if groups.is_empty() {
        return Err(ServiceError::invalid_input(
            "No solid nonwhite colors found.",
        ));
    }
    let mut guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
    let project = guard
        .as_mut()
        .ok_or_else(|| ServiceError::not_found("No project open"))?;
    let obj = project
        .find_object(object_id)
        .ok_or_else(|| ServiceError::not_found("Bitmap removed"))?;
    if !matches!(&obj.data, ObjectData::RasterImage {asset_key,original_width_px,original_height_px,..}
            if asset_key == &source.asset_key && (*original_width_px,*original_height_px) == (w,h))
    {
        return Err(ServiceError::invalid_state(
            "Image changed while tracing. Try again.",
        ));
    }
    let (width, height) = (obj.bounds.width(), obj.bounds.height());
    let cx = obj.bounds.min.x + width / 2.;
    let cy = obj.bounds.min.y + height / 2.;
    let transform = Transform2D::translate(cx, cy)
        .compose(&obj.transform)
        .compose(&Transform2D::translate(-width / 2., -height / 2.))
        .compose(&Transform2D::scale(
            width / f64::from(w),
            height / f64::from(h),
        ))
        .compose(&Transform2D::translate(
            f64::from(region.x),
            f64::from(region.y),
        ));
    ctx.push_project_undo_snapshot(project)
        .map_err(ServiceError::internal)?;
    let mut objects = Vec::with_capacity(total);
    let mut layer_ids = Vec::new();
    for (color, paths) in groups {
        let name = format!("{} {}", source.source_name, color);
        let mut layer = Layer::new(&name, OperationType::Fill);
        layer.color_tag = ColorTag(if beambench_common::is_tool_color(&color) {
            first_standard_color().to_string()
        } else {
            color
        });
        layer.primary_entry_mut().output_enabled = false;
        let id = project.add_layer(layer).id;
        layer_ids.push(id);
        let n = paths.len();
        for (index, path) in paths.into_iter().enumerate() {
            let obj = vecpath_to_project_object(
                id,
                vector_object_name(&name, index, n),
                bake_transform(&path, &transform),
            );
            objects.push(project.add_object(obj).clone());
        }
    }
    drop(guard);
    planning::invalidate_plan_cache(ctx)?;
    ctx.emit_event(
        "project.import.completed",
        json!({
            "layer_id": layer_ids[0], "resolved_layer_ids": layer_ids, "file_count":1,
            "source_object_id":object_id,
            "object_ids":objects.iter().map(|obj|obj.id).collect::<Vec<_>>(),
            "objects":objects.iter().map(events::object_summary).collect::<Vec<_>>(),
        }),
    );
    Ok(objects)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_trace_preserves_the_image_and_undoes_all_disabled_layers_together() {
        let ctx = ServiceContext::new();
        let mut project = beambench_core::Project::new("Colors");
        let layer = project
            .add_layer(Layer::new("Image", OperationType::Image))
            .id;
        *ctx.project.lock().unwrap() = Some(project);
        let image = image::RgbaImage::from_fn(64, 32, |x, _| {
            image::Rgba(match x / 16 {
                0 => [255, 255, 255, 255],
                1 => [255, 0, 0, 255],
                2 => [0, 0, 255, 255],
                _ => [0, 255, 0, 0],
            })
        });
        let mut data = std::io::Cursor::new(vec![]);
        image.write_to(&mut data, image::ImageFormat::Png).unwrap();
        let source =
            import_image_from_bytes(&ctx, "blocks.png".into(), data.into_inner(), layer).unwrap();
        let before = ctx.project.lock().unwrap().clone().unwrap();
        let traced = trace_image_colors(&ctx, source.id, None).unwrap();
        assert_eq!(traced.len(), 2);
        assert_ne!(traced[0].layer_id, traced[1].layer_id);
        {
            let guard = ctx.project.lock().unwrap();
            let project = guard.as_ref().unwrap();
            assert_eq!(project.find_object(source.id), Some(&source));
            for obj in traced {
                let layer = project.find_layer(obj.layer_id).unwrap();
                assert!(layer.name.contains("#FF0000") || layer.name.contains("#0000FF"));
                assert!(!layer.primary_entry().output_enabled);
            }
        }
        let restored = crate::ops::project::undo_project(&ctx).unwrap();
        assert_eq!(restored.objects, before.objects);
        assert_eq!(restored.layers, before.layers);
    }
}
