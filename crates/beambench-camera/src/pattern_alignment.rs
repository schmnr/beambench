//! Turns a fitted camera model into the saved `CameraAlignment` the canvas draws.

use beambench_common::camera::{PatternFit, project_bed_point};
use beambench_common::{AlignmentPoint, AlignmentPointSet, CameraAlignment, CameraAlignmentSource};

use crate::camera_fit::CameraFit;
use crate::{quality_score, solve_warped_alignment_with_lens};

/// Bed points per side of the grid the picture correction is solved from.
const GRID: usize = 9;

/// Build the saved alignment for a fitted camera. A grid of bed points over
/// `measured_area_mm` (x, y, width, height) is projected into the picture
/// with the fit, and the picture correction is solved from those pairs with
/// the fitted lens, so the canvas draws the camera the way the fit sees it.
/// Grid points the camera does not see are left out: a tilted or wide camera
/// crops the corners of the box around the rings it measured. At least half
/// the grid must be in the picture.
/// `point_count` is the number of rings the fit was made from. An error is
/// the technical reason, for the log; the caller tells the user in plain words.
pub fn alignment_from_fit(
    fit: &CameraFit,
    measured_area_mm: [f64; 4],
    point_count: u32,
    image_size: (u32, u32),
    workspace_mm: (f64, f64),
) -> Result<CameraAlignment, String> {
    let [x, y, width, height] = measured_area_mm;
    let mut points = Vec::with_capacity(GRID * GRID);
    for row in 0..GRID {
        for column in 0..GRID {
            let bed = (
                x + width * column as f64 / (GRID - 1) as f64,
                y + height * row as f64 / (GRID - 1) as f64,
            );
            let Some(pixel) = project_bed_point(&fit.lens, &fit.pose, bed) else {
                continue;
            };
            if pixel.0 < 0.0
                || pixel.1 < 0.0
                || pixel.0 > f64::from(image_size.0)
                || pixel.1 > f64::from(image_size.1)
            {
                continue;
            }
            points.push(AlignmentPoint {
                camera_x: pixel.0,
                camera_y: pixel.1,
                workspace_x_mm: bed.0,
                workspace_y_mm: bed.1,
            });
        }
    }
    if points.len() * 2 < GRID * GRID {
        return Err("Measured area does not project into the camera picture".to_string());
    }
    let mut alignment = solve_warped_alignment_with_lens(
        &AlignmentPointSet { points },
        image_size.0,
        image_size.1,
        workspace_mm.0,
        workspace_mm.1,
        Some(fit.lens),
    )
    .map_err(|reason| format!("Picture correction could not be solved: {reason}"))?;
    alignment.source = CameraAlignmentSource::Pattern;
    alignment.image_width_px = Some(image_size.0);
    alignment.image_height_px = Some(image_size.1);
    alignment.rmse_mm = fit.typical_error_mm;
    alignment.quality_score = quality_score(fit.typical_error_mm);
    alignment.pattern_fit = Some(PatternFit {
        factory_lens: false,
        lens: fit.lens,
        pose: fit.pose,
        measured_area_mm,
        typical_error_mm: fit.typical_error_mm,
        worst_error_mm: fit.worst_error_mm,
        point_count,
        calibration_thickness_mm: 0.0,
        constant_working_distance: None,
        surface_height_mm: 0.0,
    });
    Ok(alignment)
}

/// The saved pattern alignment redrawn for a surface `height_mm` above the
/// bare bed, even if the pattern was burned on thick stock. The measured
/// lens and pose stay, so any height can be worked out again later.
/// An error is the technical reason, for the log.
pub fn alignment_at_height(
    saved: &CameraAlignment,
    height_mm: f64,
    workspace_mm: (f64, f64),
) -> Result<CameraAlignment, String> {
    let measured = saved
        .pattern_fit
        .as_ref()
        .ok_or("Alignment has no camera model")?;
    if measured
        .constant_working_distance
        .unwrap_or(saved.centered_bed_mm.is_some())
    {
        return Err("Camera stays at a constant working distance".into());
    }
    let image_size = saved
        .image_width_px
        .zip(saved.image_height_px)
        .ok_or("Alignment has no picture size")?;
    let pose = measured
        .pose
        .at_material_height(measured.calibration_thickness_mm, height_mm)
        .ok_or("Surface height is out of the camera's range")?;
    let fit = CameraFit {
        lens: measured.lens,
        pose,
        typical_error_mm: measured.typical_error_mm,
        worst_error_mm: measured.worst_error_mm,
        dropped_points: 0,
    };
    let solved = alignment_from_fit(
        &fit,
        measured.measured_area_mm,
        measured.point_count,
        image_size,
        workspace_mm,
    )?;
    let mut alignment = saved.clone();
    alignment.transform = solved.transform;
    alignment.image_warp = solved.image_warp;
    // The correction is the pattern's again: a nudge made by hand was for
    // the old height and does not carry over.
    alignment.source = CameraAlignmentSource::Pattern;
    if let Some(fit) = alignment.pattern_fit.as_mut() {
        fit.surface_height_mm = height_mm;
    }
    Ok(alignment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_fit::CameraFit;
    use beambench_common::CameraAlignmentSource;
    use beambench_common::camera::{
        CameraPose, FisheyeLens, LensModel, PinholeLens, project_bed_point,
    };

    const IMAGE: (u32, u32) = (3264, 2448);
    const BED: (f64, f64) = (300.0, 200.0);
    const AREA: [f64; 4] = [40.0, 30.0, 220.0, 140.0];

    /// Camera at `centre` (bed mm) looking down, tipped by `tilt_deg`.
    fn pose_over_bed(tilt_deg: f64, centre: [f64; 3]) -> CameraPose {
        let mut pose = CameraPose {
            rotation: [std::f64::consts::PI + tilt_deg.to_radians(), 0.0, 0.0],
            translation_mm: [0.0; 3],
        };
        let r = pose.rotation_matrix();
        for row in 0..3 {
            pose.translation_mm[row] =
                -(r[row][0] * centre[0] + r[row][1] * centre[1] + r[row][2] * centre[2]);
        }
        pose
    }

    fn pinhole_fit() -> CameraFit {
        CameraFit {
            lens: LensModel::Pinhole(PinholeLens {
                focal_px: [1700.0, 1620.0],
                center_px: [1684.0, 1222.0],
                distortion: [-0.12, 0.04, 0.0008, -0.0005, -0.005],
            }),
            pose: pose_over_bed(12.0, [150.0, 100.0, 420.0]),
            typical_error_mm: 0.07,
            worst_error_mm: 0.2,
            dropped_points: 0,
        }
    }

    /// A strongly distorted camera, about 150 degrees across the picture.
    fn fisheye_fit() -> CameraFit {
        CameraFit {
            lens: LensModel::Fisheye(FisheyeLens {
                focal_px: [1500.0, 1500.0],
                center_px: [1632.0, 1224.0],
                distortion: [0.02, -0.01, 0.003, -0.001],
            }),
            pose: pose_over_bed(8.0, [150.0, 100.0, 110.0]),
            typical_error_mm: 0.1,
            worst_error_mm: 0.3,
            dropped_points: 0,
        }
    }

    /// The canvas mapping: undistort, normalize, radial division, homography,
    /// scale to output pixels, then `transform` to workspace mm.
    fn through_the_warp(alignment: &CameraAlignment, pixel: (f64, f64)) -> Option<(f64, f64)> {
        let warp = alignment.image_warp.as_ref()?;
        let (w, h) = (alignment.image_width_px?, alignment.image_height_px?);
        let pixel = match (warp.pinhole_lens, warp.fisheye_lens) {
            (Some(lens), None) => lens.undistort_pixel(pixel)?,
            (None, Some(lens)) => lens.undistort_pixel(pixel)?,
            _ => pixel,
        };
        let x = pixel.0 * 2.0 / f64::from(w) - 1.0;
        let y = pixel.1 * 2.0 / f64::from(h) - 1.0;
        let denominator = 1.0 + warp.radial_coefficient * (x * x + y * y);
        let (rx, ry) = (x / denominator, y / denominator);
        let m = &warp.homography;
        let d = m[6] * rx + m[7] * ry + m[8];
        let ox = (m[0] * rx + m[1] * ry + m[2]) / d;
        let oy = (m[3] * rx + m[4] * ry + m[5]) / d;
        let out = (
            (ox + 1.0) * f64::from(warp.output_width_px) / 2.0,
            (oy + 1.0) * f64::from(warp.output_height_px) / 2.0,
        );
        let t = &alignment.transform;
        let (sin, cos) = t.rotation_deg.to_radians().sin_cos();
        Some((
            t.scale * (cos * out.0 - sin * out.1) + t.translation_x,
            t.scale * (sin * out.0 + cos * out.1) + t.translation_y,
        ))
    }

    fn worst_ring_error(fit: &CameraFit) -> f64 {
        let alignment = alignment_from_fit(fit, AREA, 81, IMAGE, BED).unwrap();
        let mut worst = 0.0_f64;
        // A finer grid than the one solved from, edges included.
        for i in 0..=14 {
            for j in 0..=9 {
                let bed = (
                    AREA[0] + AREA[2] * f64::from(i) / 14.0,
                    AREA[1] + AREA[3] * f64::from(j) / 9.0,
                );
                let pixel = project_bed_point(&fit.lens, &fit.pose, bed).unwrap();
                let mapped = through_the_warp(&alignment, pixel).unwrap();
                worst = worst.max((mapped.0 - bed.0).hypot(mapped.1 - bed.1));
            }
        }
        worst
    }

    #[test]
    fn overlay_from_a_fit_lands_each_ring_where_it_was_burned() {
        let pinhole = worst_ring_error(&pinhole_fit());
        let fisheye = worst_ring_error(&fisheye_fit());
        println!("worst ring error mm: pinhole {pinhole:.9}, fisheye {fisheye:.9}");
        assert!(pinhole < 0.25, "pinhole {pinhole}");
        assert!(fisheye < 0.25, "fisheye {fisheye}");
    }

    #[test]
    fn alignment_records_the_picture_size_it_was_made_for() {
        let fit = pinhole_fit();
        let alignment = alignment_from_fit(&fit, AREA, 77, (3264, 2448), BED).unwrap();
        assert_eq!(alignment.image_width_px, Some(3264));
        assert_eq!(alignment.image_height_px, Some(2448));
        assert_eq!(alignment.source, CameraAlignmentSource::Pattern);
        assert_eq!(alignment.centered_bed_mm, None);
        assert_eq!(alignment.rmse_mm, fit.typical_error_mm);
        assert!((alignment.quality_score - 1.0 / (1.0 + 0.07)).abs() < 1e-12);
        let saved = alignment.pattern_fit.as_ref().unwrap();
        assert_eq!(saved.lens, fit.lens);
        assert_eq!(saved.pose, fit.pose);
        assert_eq!(saved.measured_area_mm, AREA);
        assert_eq!(saved.typical_error_mm, 0.07);
        assert_eq!(saved.worst_error_mm, 0.2);
        assert_eq!(saved.point_count, 77);
        let warp = alignment.image_warp.as_ref().unwrap();
        assert_eq!(warp.radial_coefficient, 0.0);
        assert!(warp.pinhole_lens.is_some() && warp.fisheye_lens.is_none());

        let fisheye = alignment_from_fit(&fisheye_fit(), AREA, 77, IMAGE, BED).unwrap();
        let warp = fisheye.image_warp.as_ref().unwrap();
        assert_eq!(warp.radial_coefficient, 0.0);
        assert!(warp.pinhole_lens.is_none() && warp.fisheye_lens.is_some());
    }

    #[test]
    fn a_grid_that_misses_the_picture_is_refused() {
        let mut fit = pinhole_fit();
        // Camera below the bed: every point is behind it.
        fit.pose = pose_over_bed(0.0, [150.0, 100.0, -420.0]);
        let message = alignment_from_fit(&fit, AREA, 77, IMAGE, BED).unwrap_err();
        assert!(!message.contains('\u{2014}') && !message.is_empty());
        // Camera so low the measured area lies outside the picture.
        let mut fit = pinhole_fit();
        fit.pose = pose_over_bed(0.0, [150.0, 100.0, 60.0]);
        let message = alignment_from_fit(&fit, AREA, 77, IMAGE, BED).unwrap_err();
        assert!(!message.contains('\u{2014}') && !message.is_empty());
    }

    #[test]
    fn a_measured_area_with_corners_out_of_the_picture_still_lines_up() {
        // A low, tipped camera: the box around the rings reaches past the
        // picture on some sides.
        let mut fit = pinhole_fit();
        fit.pose = pose_over_bed(20.0, [150.0, 100.0, 170.0]);
        let area = [0.0, 0.0, 300.0, 200.0];
        let in_picture = |bed: (f64, f64)| {
            project_bed_point(&fit.lens, &fit.pose, bed).filter(|pixel| {
                (0.0..=f64::from(IMAGE.0)).contains(&pixel.0)
                    && (0.0..=f64::from(IMAGE.1)).contains(&pixel.1)
            })
        };
        let alignment = alignment_from_fit(&fit, area, 81, IMAGE, BED).unwrap();
        let (mut seen, mut unseen, mut worst) = (0, 0, 0.0_f64);
        for i in 0..=12 {
            for j in 0..=8 {
                let bed = (300.0 * f64::from(i) / 12.0, 200.0 * f64::from(j) / 8.0);
                let Some(pixel) = in_picture(bed) else {
                    unseen += 1;
                    continue;
                };
                seen += 1;
                let mapped = through_the_warp(&alignment, pixel).unwrap();
                worst = worst.max((mapped.0 - bed.0).hypot(mapped.1 - bed.1));
            }
        }
        assert!(unseen > 0 && seen > unseen, "seen {seen}, unseen {unseen}");
        assert!(worst < 0.25, "worst {worst}");
    }

    /// Worst distance between where points `height` above the bed are
    /// drawn and their own bed position, over the measured area.
    fn worst_error_at_height(alignment: &CameraAlignment, fit: &CameraFit, height: f64) -> f64 {
        let seen_from = fit.pose.raised(height).unwrap();
        let mut worst = 0.0_f64;
        for i in 0..=10 {
            for j in 0..=8 {
                let bed = (
                    AREA[0] + AREA[2] * f64::from(i) / 10.0,
                    AREA[1] + AREA[3] * f64::from(j) / 8.0,
                );
                let pixel = project_bed_point(&fit.lens, &seen_from, bed).unwrap();
                let mapped = through_the_warp(alignment, pixel).unwrap();
                worst = worst.max((mapped.0 - bed.0).hypot(mapped.1 - bed.1));
            }
        }
        worst
    }

    #[test]
    fn a_raised_surface_maps_its_own_points() {
        let fit = pinhole_fit();
        let on_bed = alignment_from_fit(&fit, AREA, 81, IMAGE, BED).unwrap();
        // A 20 mm board drawn with the bed's correction is well off.
        assert!(worst_error_at_height(&on_bed, &fit, 20.0) > 1.0);
        let raised = alignment_at_height(&on_bed, 20.0, BED).unwrap();
        let worst = worst_error_at_height(&raised, &fit, 20.0);
        assert!(worst < 0.25, "worst {worst}");
        let saved = raised.pattern_fit.as_ref().unwrap();
        assert_eq!(saved.surface_height_mm, 20.0);
        // The measured camera stays, so another height starts from it.
        assert_eq!(saved.pose, fit.pose);
        assert_eq!(saved.lens, fit.lens);
        assert_eq!(raised.source, CameraAlignmentSource::Pattern);
        assert_eq!(raised.solved_at, on_bed.solved_at);
    }

    #[test]
    fn a_board_above_the_bed_supports_thinner_and_thicker_material() {
        let truth = pinhole_fit();
        let measured = CameraFit {
            pose: truth.pose.raised(12.7).unwrap(),
            ..truth
        };
        let mut saved = alignment_from_fit(&measured, AREA, 81, IMAGE, BED).unwrap();
        saved.pattern_fit.as_mut().unwrap().calibration_thickness_mm = 12.7;
        for thickness in [0.0, 6.35, 12.7, 19.05, 0.0] {
            saved = alignment_at_height(&saved, thickness, BED).unwrap();
            assert!(worst_error_at_height(&saved, &truth, thickness) < 0.25);
            let fit = saved.pattern_fit.as_ref().unwrap();
            assert_eq!(fit.pose, measured.pose);
            assert_eq!(fit.surface_height_mm, thickness);
        }
        for bad in [-1.0, f64::NAN, f64::INFINITY] {
            saved.pattern_fit.as_mut().unwrap().calibration_thickness_mm = bad;
            assert!(alignment_at_height(&saved, 0.0, BED).is_err());
        }
    }

    #[test]
    fn height_zero_gives_back_the_saved_correction() {
        let fit = pinhole_fit();
        let on_bed = alignment_from_fit(&fit, AREA, 81, IMAGE, BED).unwrap();
        let raised = alignment_at_height(&on_bed, 35.0, BED).unwrap();
        let back = alignment_at_height(&raised, 0.0, BED).unwrap();
        assert_eq!(back.pattern_fit, on_bed.pattern_fit);
        assert!(worst_error_at_height(&back, &fit, 0.0) < 0.25);
    }

    #[test]
    fn a_height_the_camera_cannot_see_is_refused() {
        let fit = pinhole_fit();
        let on_bed = alignment_from_fit(&fit, AREA, 81, IMAGE, BED).unwrap();
        let camera_height = fit.pose.height_above_bed_mm();
        assert!((camera_height - 420.0).abs() < 1e-6, "{camera_height}");
        for height in [-1.0, f64::NAN, f64::INFINITY, 0.8 * camera_height, 500.0] {
            assert!(
                alignment_at_height(&on_bed, height, BED).is_err(),
                "{height}"
            );
        }
    }

    #[test]
    fn an_alignment_without_a_camera_model_is_refused() {
        let mut clicked = alignment_from_fit(&pinhole_fit(), AREA, 81, IMAGE, BED).unwrap();
        clicked.pattern_fit = None;
        assert!(alignment_at_height(&clicked, 10.0, BED).is_err());
    }

    #[test]
    fn a_solver_refusal_keeps_only_its_reason_for_the_log() {
        // A measured area with no width: the picture correction cannot be solved.
        let reason = alignment_from_fit(&pinhole_fit(), [40.0, 30.0, 0.0, 140.0], 77, IMAGE, BED)
            .unwrap_err();
        assert!(
            reason.contains("Workspace points must span a non-zero area"),
            "{reason}"
        );
        // The service tells the user in its own words; this is only the reason.
        assert!(!reason.contains("could not be lined up"), "{reason}");
        assert!(!reason.contains(".."), "{reason}");
    }
}
