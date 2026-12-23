//! 2-point Print & Cut registration solver.
//!
//! Computes a rigid (`AlignNoScale`) or uniform similarity (`AlignWithScale`)
//! transform mapping two design target coordinates `(d1, d2)` in canvas/workspace
//! space onto two measured physical machine positions `(m1, m2)` (expressed in
//! the same canvas/workspace coordinate frame).

use beambench_common::geometry::{Point2D, Transform2D};
use beambench_common::path::Polyline;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};
use thiserror::Error;

/// Minimum allowed separation between target 1 and target 2 (in mm) in both
/// design space and measured machine space. Closer points magnify angle and
/// scale noise and are rejected fail-closed.
pub const MIN_TARGET_SEPARATION_MM: f64 = 5.0;

/// Minimum allowed uniform scale factor in `AlignWithScale` mode.
pub const MIN_SCALE_FACTOR: f64 = 0.85;

/// Maximum allowed uniform scale factor in `AlignWithScale` mode.
pub const MAX_SCALE_FACTOR: f64 = 1.15;

/// Registration transform mode for 2-point Print & Cut.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrintAndCutMode {
    /// Rigid transform: rotation and translation only (`scale = 1.0`).
    /// Anchors target 1 to measured position 1 and aligns the heading toward
    /// measured position 2, reporting any distance mismatch as residual error.
    #[default]
    AlignNoScale,
    /// Similarity transform: rotation, uniform scale, and translation.
    /// Maps both design targets onto their measured positions exactly, rejecting
    /// scale distortions outside `0.85..=1.15`.
    AlignWithScale,
}

/// Fail-closed validation and transform errors for Print & Cut registration.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum PrintAndCutError {
    #[error("Print & Cut coordinate '{label}' must be finite")]
    NonFiniteInput { label: &'static str },

    #[error(
        "Design targets are too close ({distance_mm:.2} mm); they must be at least {min_distance_mm:.1} mm apart"
    )]
    DegenerateDesignTargets {
        distance_mm: f64,
        min_distance_mm: f64,
    },

    #[error(
        "Measured machine positions are too close ({distance_mm:.2} mm); they must be at least {min_distance_mm:.1} mm apart"
    )]
    DegenerateMeasuredTargets {
        distance_mm: f64,
        min_distance_mm: f64,
    },

    #[error(
        "Computed scale factor {scale:.4} is outside the allowed range ({min_scale:.2}..={max_scale:.2}); verify your registration targets"
    )]
    ScaleOutOfRange {
        scale: f64,
        min_scale: f64,
        max_scale: f64,
    },

    #[error("Print & Cut cannot transform raster segment: {reason}")]
    UnsupportedRasterTransform { reason: String },
}

/// Solved 2-point Print & Cut registration alignment in canvas/workspace space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrintAndCutAlignment {
    #[serde(default)]
    pub mode: PrintAndCutMode,
    pub design_target_1: Point2D,
    pub design_target_2: Point2D,
    pub machine_position_1: Point2D,
    pub machine_position_2: Point2D,
    /// Counter-clockwise rotation in canvas space, in degrees (`(-180, 180]`).
    pub rotation_deg: f64,
    /// Uniform scale factor (`1.0` for `AlignNoScale`, `measured / design` for `AlignWithScale`).
    pub scale: f64,
    /// Translation component `(tx, ty)` of the affine matrix `p' = scale * R(theta) * p + t`.
    pub translation_mm: Point2D,
    /// Euclidean distance between `design_target_1` and `design_target_2`, in mm.
    pub design_distance_mm: f64,
    /// Euclidean distance between `machine_position_1` and `machine_position_2`, in mm.
    pub measured_distance_mm: f64,
    /// Residual distance error at target 2 (`|apply_point(d2) - m2|`), in mm.
    pub residual_error_mm: f64,
}

impl PrintAndCutAlignment {
    /// Solve a fail-closed 2-point rigid or similarity transform.
    ///
    /// Both design targets `(d1, d2)` and measured machine positions `(m1, m2)`
    /// are expressed in canvas/workspace coordinates (mm).
    pub fn solve(
        d1: Point2D,
        d2: Point2D,
        m1: Point2D,
        m2: Point2D,
        mode: PrintAndCutMode,
    ) -> Result<Self, PrintAndCutError> {
        check_point_finite(d1, "design_target_1")?;
        check_point_finite(d2, "design_target_2")?;
        check_point_finite(m1, "machine_position_1")?;
        check_point_finite(m2, "machine_position_2")?;

        let design_distance_mm = d1.distance_to(&d2);
        if !design_distance_mm.is_finite() || design_distance_mm < MIN_TARGET_SEPARATION_MM {
            return Err(PrintAndCutError::DegenerateDesignTargets {
                distance_mm: design_distance_mm,
                min_distance_mm: MIN_TARGET_SEPARATION_MM,
            });
        }

        let measured_distance_mm = m1.distance_to(&m2);
        if !measured_distance_mm.is_finite() || measured_distance_mm < MIN_TARGET_SEPARATION_MM {
            return Err(PrintAndCutError::DegenerateMeasuredTargets {
                distance_mm: measured_distance_mm,
                min_distance_mm: MIN_TARGET_SEPARATION_MM,
            });
        }

        let raw_scale = measured_distance_mm / design_distance_mm;
        let scale = match mode {
            PrintAndCutMode::AlignNoScale => 1.0,
            PrintAndCutMode::AlignWithScale => {
                if !raw_scale.is_finite()
                    || !(MIN_SCALE_FACTOR..=MAX_SCALE_FACTOR).contains(&raw_scale)
                {
                    return Err(PrintAndCutError::ScaleOutOfRange {
                        scale: raw_scale,
                        min_scale: MIN_SCALE_FACTOR,
                        max_scale: MAX_SCALE_FACTOR,
                    });
                }
                raw_scale
            }
        };

        let design_angle = (d2.y - d1.y).atan2(d2.x - d1.x);
        let measured_angle = (m2.y - m1.y).atan2(m2.x - m1.x);
        let theta_rad = normalize_angle_rad(measured_angle - design_angle);
        let rotation_deg = clean_zero(theta_rad.to_degrees());

        let (sin_t, cos_t) = theta_rad.sin_cos();
        let a = scale * cos_t;
        let b = scale * sin_t;
        let c = -scale * sin_t;
        let d = scale * cos_t;

        let tx = clean_zero(m1.x - (a * d1.x + c * d1.y));
        let ty = clean_zero(m1.y - (b * d1.x + d * d1.y));
        let translation_mm = Point2D::new(tx, ty);

        let alignment = Self {
            mode,
            design_target_1: d1,
            design_target_2: d2,
            machine_position_1: m1,
            machine_position_2: m2,
            rotation_deg,
            scale,
            translation_mm,
            design_distance_mm,
            measured_distance_mm,
            residual_error_mm: 0.0,
        };

        let mapped_d2 = alignment.apply_point(d2);
        let raw_residual = mapped_d2.distance_to(&m2);
        let residual_error_mm = if raw_residual < 1e-12 {
            0.0
        } else {
            raw_residual
        };

        Ok(Self {
            residual_error_mm,
            ..alignment
        })
    }

    /// Return the 2D affine matrix corresponding to this alignment.
    pub fn to_transform_2d(&self) -> Transform2D {
        let (sin_t, cos_t) = self.rotation_deg.to_radians().sin_cos();
        Transform2D {
            a: self.scale * cos_t,
            b: self.scale * sin_t,
            c: -self.scale * sin_t,
            d: self.scale * cos_t,
            tx: self.translation_mm.x,
            ty: self.translation_mm.y,
        }
    }

    /// Transform a single canvas/workspace point into its aligned coordinate.
    pub fn apply_point(&self, point: Point2D) -> Point2D {
        self.to_transform_2d().apply(&point)
    }

    /// Transform a slice of points in place.
    pub fn apply_points(&self, points: &mut [Point2D]) {
        let transform = self.to_transform_2d();
        for point in points.iter_mut() {
            *point = transform.apply(point);
        }
    }

    /// Transform a polyline in place.
    pub fn apply_polyline(&self, polyline: &mut Polyline) {
        self.apply_points(&mut polyline.points);
    }

    /// Measured-to-design distance ratio (`measured_distance_mm / design_distance_mm`).
    pub fn measured_scale_ratio(&self) -> f64 {
        self.measured_distance_mm / self.design_distance_mm
    }
}

fn check_point_finite(point: Point2D, label: &'static str) -> Result<(), PrintAndCutError> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(PrintAndCutError::NonFiniteInput { label });
    }
    Ok(())
}

/// Normalize an angle in radians into `(-PI, PI]`.
fn normalize_angle_rad(mut rad: f64) -> f64 {
    rad = (rad + PI).rem_euclid(TAU) - PI;
    if rad <= -PI {
        rad += TAU;
    }
    rad
}

fn clean_zero(value: f64) -> f64 {
    if value.abs() < 1e-12 { 0.0 } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_translation_align_no_scale_maps_points_exactly() {
        let d1 = Point2D::new(10.0, 20.0);
        let d2 = Point2D::new(110.0, 20.0);
        let m1 = Point2D::new(35.0, 65.0);
        let m2 = Point2D::new(135.0, 65.0);

        let align =
            PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignNoScale).unwrap();

        assert!((align.rotation_deg - 0.0).abs() < 1e-9);
        assert!((align.scale - 1.0).abs() < 1e-9);
        assert!((align.translation_mm.x - 25.0).abs() < 1e-9);
        assert!((align.translation_mm.y - 45.0).abs() < 1e-9);
        assert!((align.residual_error_mm - 0.0).abs() < 1e-9);
        assert!(align.apply_point(d1).distance_to(&m1) < 1e-9);
        assert!(align.apply_point(d2).distance_to(&m2) < 1e-9);
        let p = Point2D::new(50.0, 80.0);
        assert!(align.apply_point(p).distance_to(&Point2D::new(75.0, 125.0)) < 1e-9);
    }

    #[test]
    fn rotation_and_translation_rigid_transform_preserves_geometry() {
        let d1 = Point2D::new(20.0, 30.0);
        let d2 = Point2D::new(120.0, 30.0);
        // Rotate by +30 degrees around d1 and shift d1 -> (40, 50)
        let angle = 30.0_f64.to_radians();
        let m1 = Point2D::new(40.0, 50.0);
        let m2 = Point2D::new(m1.x + 100.0 * angle.cos(), m1.y + 100.0 * angle.sin());

        let align =
            PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignNoScale).unwrap();

        assert!((align.rotation_deg - 30.0).abs() < 1e-9);
        assert!((align.scale - 1.0).abs() < 1e-9);
        assert!(align.residual_error_mm < 1e-9);
        assert!(align.apply_point(d1).distance_to(&m1) < 1e-9);
        assert!(align.apply_point(d2).distance_to(&m2) < 1e-9);

        // A third point perpendicular to (d2 - d1) rotates by +30 degrees too.
        let d3 = Point2D::new(20.0, 80.0);
        let expected_m3 = Point2D::new(m1.x - 50.0 * angle.sin(), m1.y + 50.0 * angle.cos());
        assert!(align.apply_point(d3).distance_to(&expected_m3) < 1e-9);
    }

    #[test]
    fn align_no_scale_reports_residual_distance_error_when_print_stretched() {
        let d1 = Point2D::new(10.0, 10.0);
        let d2 = Point2D::new(110.0, 10.0);
        let m1 = Point2D::new(10.0, 10.0);
        let m2 = Point2D::new(112.5, 10.0); // +2.5 mm stretch

        let align =
            PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignNoScale).unwrap();
        assert!((align.scale - 1.0).abs() < 1e-9);
        assert!((align.residual_error_mm - 2.5).abs() < 1e-9);
        assert!(align.apply_point(d1).distance_to(&m1) < 1e-9);
        assert!(
            align
                .apply_point(d2)
                .distance_to(&Point2D::new(110.0, 10.0))
                < 1e-9
        );
    }

    #[test]
    fn align_with_scale_maps_both_targets_exactly_within_bounds() {
        let d1 = Point2D::new(10.0, 10.0);
        let d2 = Point2D::new(110.0, 10.0);
        let m1 = Point2D::new(15.0, 20.0);
        // 5% scale + 90 degree rotation
        let m2 = Point2D::new(15.0, 20.0 + 105.0);

        let align =
            PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignWithScale).unwrap();
        assert!((align.scale - 1.05).abs() < 1e-9);
        assert!((align.rotation_deg - 90.0).abs() < 1e-9);
        assert!(align.residual_error_mm < 1e-9);
        assert!(align.apply_point(d1).distance_to(&m1) < 1e-9);
        assert!(align.apply_point(d2).distance_to(&m2) < 1e-9);
    }

    #[test]
    fn rejects_coincident_or_close_design_targets() {
        let d1 = Point2D::new(50.0, 50.0);
        let d2 = Point2D::new(53.0, 53.0); // ~4.24 mm < 5.0 mm
        let m1 = Point2D::new(50.0, 50.0);
        let m2 = Point2D::new(150.0, 50.0);

        let err =
            PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignNoScale).unwrap_err();
        assert!(matches!(
            err,
            PrintAndCutError::DegenerateDesignTargets { .. }
        ));
    }

    #[test]
    fn rejects_coincident_or_close_measured_positions() {
        let d1 = Point2D::new(10.0, 10.0);
        let d2 = Point2D::new(110.0, 10.0);
        let m1 = Point2D::new(50.0, 50.0);
        let m2 = Point2D::new(54.9, 50.0);

        let err = PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignWithScale)
            .unwrap_err();
        assert!(matches!(
            err,
            PrintAndCutError::DegenerateMeasuredTargets { .. }
        ));
    }

    #[test]
    fn rejects_wild_scale_distortions_in_align_with_scale_mode() {
        let d1 = Point2D::new(0.0, 0.0);
        let d2 = Point2D::new(100.0, 0.0);
        let m1 = Point2D::new(0.0, 0.0);

        // Below 0.85
        let err_low = PrintAndCutAlignment::solve(
            d1,
            d2,
            m1,
            Point2D::new(84.9, 0.0),
            PrintAndCutMode::AlignWithScale,
        )
        .unwrap_err();
        assert!(matches!(err_low, PrintAndCutError::ScaleOutOfRange { .. }));

        // Above 1.15
        let err_high = PrintAndCutAlignment::solve(
            d1,
            d2,
            m1,
            Point2D::new(115.1, 0.0),
            PrintAndCutMode::AlignWithScale,
        )
        .unwrap_err();
        assert!(matches!(err_high, PrintAndCutError::ScaleOutOfRange { .. }));

        // Exact boundary 0.85 and 1.15 succeed
        assert!(
            PrintAndCutAlignment::solve(
                d1,
                d2,
                m1,
                Point2D::new(85.0, 0.0),
                PrintAndCutMode::AlignWithScale,
            )
            .is_ok()
        );
        assert!(
            PrintAndCutAlignment::solve(
                d1,
                d2,
                m1,
                Point2D::new(115.0, 0.0),
                PrintAndCutMode::AlignWithScale,
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_non_finite_coordinates() {
        let valid = Point2D::new(10.0, 10.0);
        let far = Point2D::new(100.0, 10.0);
        let nan_pt = Point2D::new(f64::NAN, 10.0);

        assert!(matches!(
            PrintAndCutAlignment::solve(nan_pt, far, valid, far, PrintAndCutMode::AlignNoScale),
            Err(PrintAndCutError::NonFiniteInput {
                label: "design_target_1"
            })
        ));
        assert!(matches!(
            PrintAndCutAlignment::solve(
                valid,
                far,
                valid,
                Point2D::new(100.0, f64::INFINITY),
                PrintAndCutMode::AlignNoScale
            ),
            Err(PrintAndCutError::NonFiniteInput {
                label: "machine_position_2"
            })
        ));
    }

    #[test]
    fn rotation_angle_normalizes_to_minus_180_to_plus_180() {
        let d1 = Point2D::new(0.0, 0.0);
        let d2 = Point2D::new(100.0, 0.0);
        let m1 = Point2D::new(100.0, 100.0);
        let m2 = Point2D::new(0.0, 100.0); // 180 deg

        let align =
            PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignNoScale).unwrap();
        assert!((align.rotation_deg - 180.0).abs() < 1e-9);
        assert!(align.apply_point(d1).distance_to(&m1) < 1e-9);
        assert!(align.apply_point(d2).distance_to(&m2) < 1e-9);
    }
}
