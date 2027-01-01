//! Execution plan types for laser operations.

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::path::Polyline;
use beambench_core::layer::OperationType;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// A complete execution plan for a laser engraving job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub id: Uuid,
    pub project_id: Uuid,
    pub revision_hash: String, // SHA-256 of serialized project (cache key)
    pub created_at: DateTime<Utc>,
    pub bounds: Bounds,
    pub total_distance_mm: f64,
    pub estimated_duration_secs: f64,
    pub segments: Vec<PlanSegment>,
    pub layer_order: Vec<String>, // layer IDs in execution order
    pub warnings: Vec<PlanWarning>,
    #[serde(default)]
    pub failed_entries: Vec<PlanEntryFailure>,
}

/// A segment of the execution plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlanSegment {
    Travel {
        start: Point2D,
        end: Point2D,
    },
    Vector {
        polyline: Vec<Point2D>,
        closed: bool,
        power_percent: f64,
        speed_mm_min: f64,
        layer_id: String,
        #[serde(default)]
        cut_entry_id: String,
        /// Whether perforation mode is active for this segment.
        #[serde(default)]
        perforation_enabled: bool,
        /// Laser-on time per perforation pulse, in milliseconds.
        #[serde(default)]
        perforation_on_ms: f64,
        /// Laser-off (dwell) time per perforation gap, in milliseconds.
        #[serde(default)]
        perforation_off_ms: f64,
        /// Source object ID for tab application (set during plan building).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_object_id: Option<String>,
        /// Source subpath index for tab application.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_subpath_index: Option<usize>,
        /// Time a galvo holds still, beam off, around this segment.
        #[serde(default, skip_serializing_if = "PlanWait::is_none")]
        wait: PlanWait,
    },
    /// Stationary laser pulses fired at fixed arc-length positions along a path.
    Dot {
        points: Vec<Point2D>,
        /// Stationary pulse dwell duration per dot, in milliseconds.
        dot_time_ms: f64,
        power_percent: f64,
        speed_mm_min: f64,
        layer_id: String,
        #[serde(default)]
        cut_entry_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_object_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_subpath_index: Option<usize>,
        #[serde(default, skip_serializing_if = "PlanWait::is_none")]
        wait: PlanWait,
    },
    /// A scheduled galvo stroke. Repeated occurrences own only a placement,
    /// power and waits, and share the ordered contour and exact metrics.
    GalvoPath {
        path: crate::wobble::MotionPath,
        power_percent: f64,
        speed_mm_min: f64,
        layer_id: String,
        cut_entry_id: String,
        source_object_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_subpath_index: Option<usize>,
        /// Set on wobbled passes of a sliced depth engraving so progress,
        /// focus stepping, and cleanup pass resolution behave like raster slices.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth_pass: Option<DepthPassTag>,
        #[serde(default, skip_serializing_if = "PlanWait::is_none")]
        wait: PlanWait,
    },
    Raster {
        scanlines: Vec<Scanline>,
        line_interval_mm: f64,
        direction_mode: DirectionMode,
        power_mode: PowerMode,
        speed_mm_min: f64,
        layer_id: String,
        #[serde(default)]
        cut_entry_id: String,
        /// Scan angle in degrees (0=horizontal, 90=vertical, arbitrary supported).
        /// For non-orthogonal angles, scanline coordinates are in a local
        /// origin-centered frame; the G-code emitter and preview rotate them
        /// back to world space using scan_origin.
        #[serde(default)]
        scan_angle_deg: f64,
        /// World-space center of rotation (object center). Used by the G-code
        /// emitter to rotate local scanline coordinates to machine coordinates.
        /// Only meaningful when scan_angle_deg is non-orthogonal.
        #[serde(default)]
        scan_origin: Point2D,
        #[serde(default)]
        overscan_mm: f64,
        /// Source shape outlines for preview rendering (clip path).
        /// Empty for image-based rasters; populated for vector fill.
        #[serde(default)]
        outlines: Vec<Polyline>,
        /// Whether scanlines run horizontally (default) or vertically.
        #[serde(default)]
        scan_axis: ScanAxis,
        /// Layer max power percentage (0-100). Default 100.0.
        #[serde(default = "default_power_max")]
        power_max_percent: f64,
        /// Layer min power percentage for grayscale mapping (0-100). Default 0.0.
        #[serde(default)]
        power_min_percent: f64,
        /// Per-layer dot-width correction in mm. Composed with machine-level
        /// DWC at the planner's single correction pass — total trim per side
        /// is `(machine_dot_width + layer_dot_width) / 2`.
        #[serde(default)]
        dot_width_correction_mm: f64,
        /// Ramp length in mm. When non-zero, threshold runs are expanded
        /// into a ramp-in / constant / ramp-out profile by the G-code
        /// emitter and preview distiller.
        ///
        /// The planner zeroes this for any mode other than
        /// `RasterMode::Threshold` (and for pass-through) — dithered,
        /// halftone, newsprint, sketch, and pass-through binary output
        /// already encode tone through their bit pattern and would be
        /// destroyed by per-run ramping. Grayscale runs carry
        /// `power_values` and ignore ramp length.
        #[serde(default)]
        ramp_length_mm: f64,
        /// Pixel pitch along the scan axis (X), in mm. For normal
        /// modes this equals `line_interval_mm`; for pass-through it
        /// can differ (native pixel spacing). The preview distiller
        /// uses this to size the preview bitmap correctly for
        /// non-square pixels. 0.0 is a sentinel meaning "fall back to
        /// line_interval_mm" — used by vector-fill raster segments
        /// that have no source ProcessedRaster.
        #[serde(default)]
        x_pixel_mm: f64,
        /// Set on the passes of a sliced depth engraving so the preview,
        /// the galvo lowering and job progress can tell them apart.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth_pass: Option<DepthPassTag>,
        /// Time a galvo holds still, beam off, around this segment.
        #[serde(default, skip_serializing_if = "PlanWait::is_none")]
        wait: PlanWait,
    },
    Frame {
        path: Vec<Point2D>,
        power_percent: f64,
        speed_mm_min: f64,
    },
    OffsetFill {
        layer_id: String,
        object_id: String,
        offset_mm: f64,
        angle_deg: f64,
    },
}

/// What a galvo does around a segment besides marking it. Other machines
/// ignore it.
///
/// A sub-layer's waits are carried by the first and last segment it marks:
/// the beam is off and the mirrors hold still for this long before the
/// segment starts and after it ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanWait {
    #[serde(default)]
    pub before_s: f64,
    #[serde(default)]
    pub after_s: f64,
    /// Which round of its layer's global passes the segment belongs to,
    /// counted from 0. Two segments that differ only in this still mark the
    /// same (see [`PlanSegment::marks_the_same_as`]).
    #[serde(default, skip_serializing_if = "is_first_round")]
    pub round: u32,
    /// Zero-based pass index within a cut entry's multi-pass loop, used for
    /// gantry `z_step_per_pass_mm` focus stepping between passes.
    #[serde(default, skip_serializing_if = "is_first_round")]
    pub pass: u32,
    /// Slice identity when a raster run becomes a gantry vector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector_depth_pass: Option<DepthPassTag>,
    /// Cut-through start pierce dwell before vector motion starts, in ms.
    #[serde(default, skip_serializing_if = "is_first_round")]
    pub start_pause_ms: u32,
    /// Cut-through end dwell before turning the beam off at vector end, in ms.
    #[serde(default, skip_serializing_if = "is_first_round")]
    pub end_pause_ms: u32,
}

fn is_first_round(round: &u32) -> bool {
    *round == 0
}

impl PlanWait {
    pub fn is_none(&self) -> bool {
        self.before_s == 0.0
            && self.after_s == 0.0
            && self.round == 0
            && self.pass == 0
            && self.vector_depth_pass.is_none()
            && self.start_pause_ms == 0
            && self.end_pause_ms == 0
    }

    pub fn total_secs(&self) -> f64 {
        self.before_s
            + self.after_s
            + (f64::from(self.start_pause_ms) + f64::from(self.end_pause_ms)) / 1000.0
    }
}

/// Which pass of a sliced depth engraving a raster segment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepthPassTag {
    /// Numbers each depth image of the plan from 0, in plan order.
    pub stack: u32,
    /// The pass, counted from 1. For a cleanup, the main pass it follows.
    pub pass: u32,
    /// Number of main passes the image is engraved in.
    pub total: u32,
    /// True for a cleanup pass.
    #[serde(default)]
    pub cleanup: bool,
    /// Which repeat of the layer this pass belongs to. Unset when the layer
    /// runs once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<beambench_common::DepthRound>,
}

/// A single scanline in a raster operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scanline {
    pub y_mm: f64,
    pub runs: crate::runs::ScanRuns,
    pub direction: ScanDirection,
}

/// A run of pixels within a scanline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanRun {
    pub start_x_mm: f64,
    pub end_x_mm: f64,
    pub power_values: Vec<u8>, // 1 value per pixel for grayscale, empty for binary (implied 100%)
}

/// Return the physical start and end points of one emitted raster row,
/// including overscan and all local-to-workspace coordinate transforms.
///
/// Raster runs always use canonical ascending X bounds. Direction changes
/// their traversal order; it does not reverse each run's stored endpoints.
pub fn raster_scanline_motion_points(
    scanline: &Scanline,
    scan_axis: ScanAxis,
    scan_angle_deg: f64,
    scan_origin: Point2D,
    overscan_mm: f64,
) -> Option<(Point2D, Point2D)> {
    let (row_min, row_max) = scanline.runs.x_extent()?;
    let (start, end, direction) = match scanline.direction {
        ScanDirection::LeftToRight => (row_min, row_max, 1.0),
        ScanDirection::RightToLeft => (row_max, row_min, -1.0),
    };
    let local_start = Point2D::new(start - direction * overscan_mm, scanline.y_mm);
    let local_end = Point2D::new(end + direction * overscan_mm, scanline.y_mm);
    Some((
        raster_local_to_world(local_start, scan_axis, scan_angle_deg, scan_origin),
        raster_local_to_world(local_end, scan_axis, scan_angle_deg, scan_origin),
    ))
}

/// Convert a raster point from the planner's scanline frame into workspace
/// coordinates. Cardinal vertical scans are transposed; arbitrary-angle
/// scans are rotated around their stored world-space origin.
pub fn raster_local_to_world(
    local: Point2D,
    scan_axis: ScanAxis,
    scan_angle_deg: f64,
    scan_origin: Point2D,
) -> Point2D {
    let absolute_angle = scan_angle_deg.abs();
    let is_cardinal = absolute_angle < 0.5
        || (absolute_angle - 90.0).abs() < 0.5
        || (absolute_angle - 180.0).abs() < 0.5
        || (absolute_angle - 270.0).abs() < 0.5
        || (absolute_angle - 360.0).abs() < 0.5;
    if !is_cardinal {
        let angle = scan_angle_deg.to_radians();
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        return Point2D::new(
            scan_origin.x + local.x * cos_a - local.y * sin_a,
            scan_origin.y + local.x * sin_a + local.y * cos_a,
        );
    }
    match scan_axis {
        ScanAxis::Horizontal => local,
        ScanAxis::Vertical => Point2D::new(local.y, local.x),
    }
}

impl PlanSegment {
    pub fn depth_pass(&self) -> Option<&DepthPassTag> {
        match self {
            Self::Raster { depth_pass, .. } | Self::GalvoPath { depth_pass, .. } => {
                depth_pass.as_ref()
            }
            Self::Vector { wait, .. } => wait.vector_depth_pass.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn depth_pass_mut(&mut self) -> Option<&mut DepthPassTag> {
        match self {
            Self::Raster { depth_pass, .. } | Self::GalvoPath { depth_pass, .. } => {
                depth_pass.as_mut()
            }
            Self::Vector { wait, .. } => wait.vector_depth_pass.as_mut(),
            _ => None,
        }
    }

    /// The galvo wait this segment carries. None for segments that mark nothing.
    pub fn wait(&self) -> PlanWait {
        match self {
            Self::GalvoPath { wait, .. }
            | Self::Vector { wait, .. }
            | Self::Dot { wait, .. }
            | Self::Raster { wait, .. } => *wait,
            Self::Travel { .. } | Self::Frame { .. } | Self::OffsetFill { .. } => {
                PlanWait::default()
            }
        }
    }

    /// The wait of a segment that can carry one.
    pub fn wait_mut(&mut self) -> Option<&mut PlanWait> {
        match self {
            Self::GalvoPath { wait, .. }
            | Self::Vector { wait, .. }
            | Self::Dot { wait, .. }
            | Self::Raster { wait, .. } => Some(wait),
            Self::Travel { .. } | Self::Frame { .. } | Self::OffsetFill { .. } => None,
        }
    }

    /// Whether a galvo would switch the beam on for this segment.
    pub fn marks_something(&self) -> bool {
        match self {
            Self::GalvoPath { power_percent, .. } => *power_percent > 0.,
            Self::Vector {
                polyline,
                power_percent,
                ..
            } => polyline.len() >= 2 && *power_percent > 0.0,
            Self::Dot {
                points,
                power_percent,
                ..
            } => !points.is_empty() && *power_percent > 0.0,
            Self::Raster {
                scanlines,
                power_max_percent,
                ..
            } => *power_max_percent != 0.0 && scanlines.iter().any(|line| !line.runs.is_empty()),
            Self::Travel { .. } | Self::Frame { .. } | Self::OffsetFill { .. } => false,
        }
    }

    /// Whether two segments mark exactly the same thing, whatever they wait
    /// before and after.
    pub fn marks_the_same_as(&self, other: &Self) -> bool {
        if self.wait() == other.wait() {
            return self == other;
        }
        let mut aligned = self.clone();
        if let Some(wait) = aligned.wait_mut() {
            *wait = other.wait();
        }
        aligned == *other
    }

    /// Physical point where this segment begins, matching emitted motion.
    pub fn motion_start(&self) -> Option<Point2D> {
        match self {
            Self::Travel { start, .. } => Some(*start),
            Self::GalvoPath { path, .. } => Some(path.ends()[0]),
            Self::Vector { polyline, .. } => polyline.first().copied(),
            Self::Dot { points, .. } => points.first().copied(),
            Self::Frame { path, .. } => path.first().copied(),
            Self::Raster {
                scanlines,
                scan_axis,
                scan_angle_deg,
                scan_origin,
                overscan_mm,
                ..
            } => scanlines.iter().find_map(|scanline| {
                raster_scanline_motion_points(
                    scanline,
                    *scan_axis,
                    *scan_angle_deg,
                    *scan_origin,
                    *overscan_mm,
                )
                .map(|points| points.0)
            }),
            Self::OffsetFill { .. } => None,
        }
    }

    /// Physical point where this segment ends, matching emitted motion.
    pub fn motion_end(&self) -> Option<Point2D> {
        match self {
            Self::Travel { end, .. } => Some(*end),
            Self::GalvoPath { path, .. } => Some(path.ends()[3]),
            // The emitter closes a closed contour back to its first point.
            Self::Vector {
                polyline, closed, ..
            } => {
                if *closed {
                    polyline.first().copied()
                } else {
                    polyline.last().copied()
                }
            }
            Self::Dot { points, .. } => points.last().copied(),
            Self::Frame { path, .. } => path.last().copied(),
            Self::Raster {
                scanlines,
                scan_axis,
                scan_angle_deg,
                scan_origin,
                overscan_mm,
                ..
            } => scanlines.iter().rev().find_map(|scanline| {
                raster_scanline_motion_points(
                    scanline,
                    *scan_axis,
                    *scan_angle_deg,
                    *scan_origin,
                    *overscan_mm,
                )
                .map(|points| points.1)
            }),
            Self::OffsetFill { .. } => None,
        }
    }
}

/// Direction of a scanline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanDirection {
    LeftToRight,
    RightToLeft,
}

/// Raster scanning direction mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectionMode {
    Bidirectional,
    Unidirectional,
}

/// Raster power mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerMode {
    Binary,
    Grayscale,
}

/// Raster scan axis — whether scanlines run horizontally or vertically.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanAxis {
    #[default]
    Horizontal,
    Vertical,
}

/// A warning message generated during planning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanWarning {
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanEntryFailure {
    pub layer_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_entry_id: Option<String>,
    pub operation: OperationType,
    pub reason: PlanEntryFailureReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlanEntryFailureReason {
    ImageMaskSkipped {
        object_id: String,
        message: String,
    },
    /// This controller cannot run a sliced depth image.
    #[serde(alias = "depth_map_needs_galvo")]
    DepthMapUnsupported,
    OffsetFillEmergencyCeiling {
        iterations: usize,
    },
    OffsetFillTimedOut {
        iterations: usize,
        elapsed_ms: u64,
    },
}

/// Stats summary for quick queries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanStats {
    pub distance_mm: f64,
    pub duration_secs: f64,
    pub segment_count: usize,
    pub warning_count: usize,
}

/// Calibration parameters passed from the machine profile to the planner.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlannerCalibration {
    /// Beam diameter in mm (0.0 = disabled).
    pub dot_width_mm: f64,
    /// Whether dot-width correction is active.
    pub enable_dot_width: bool,
    /// Effective machine rapid/feed limit in mm/min. Zero means unknown.
    pub max_speed_mm_min: f64,
    /// Effective XY acceleration in mm/s². Zero means unknown and disables
    /// acceleration modeling rather than inventing a machine value.
    pub acceleration_mm_s2: f64,
    /// Per-axis acceleration in mm/s², used only by duration estimates.
    pub acceleration_xy: Option<[f64; 2]>,
    /// GRBL cornering tolerance ($11). None keeps the existing motion model.
    pub junction_deviation_mm: Option<f64>,
    pub exhaust_direction: Option<beambench_core::machine_profile::ExhaustDirection>,
    /// True when overscan approach moves are emitted as engraving-speed G1
    /// instead of rapid G0 moves.
    pub slow_overscan_approach: bool,
    /// Pointer-to-beam X offset in controller coordinates (`H_beam - H_pointer`), in mm.
    pub laser_offset_x_mm: f64,
    /// Pointer-to-beam Y offset in controller coordinates (`H_beam - H_pointer`), in mm.
    pub laser_offset_y_mm: f64,
    /// Whether pointer-to-beam laser offset compensation is active.
    pub enable_laser_offset: bool,
}

fn default_power_max() -> f64 {
    100.0
}

impl ExecutionPlan {
    pub fn has_depth_passes(&self) -> bool {
        self.segments
            .iter()
            .any(|segment| segment.depth_pass().is_some())
    }

    /// Capabilities shared by the planar controller formats that cannot
    /// encode focus changes or a stack of depth slices.
    pub fn requires_z_or_depth_passes(&self) -> bool {
        self.segments
            .iter()
            .any(|segment| segment.wait().pass != 0 || segment.depth_pass().is_some())
    }

    pub fn has_pierce_pauses(&self) -> bool {
        self.segments.iter().any(|segment| {
            let wait = segment.wait();
            wait.start_pause_ms != 0 || wait.end_pause_ms != 0
        })
    }

    /// Get statistics summary for this plan.
    pub fn stats(&self) -> PlanStats {
        PlanStats {
            distance_mm: self.total_distance_mm,
            duration_secs: self.estimated_duration_secs,
            segment_count: self.segments.len(),
            warning_count: self.warnings.len(),
        }
    }

    /// Stable digest of emitted segments only.
    ///
    /// This intentionally excludes volatile plan envelope fields such as
    /// `revision_hash`, `id`, and `created_at` so single-entry regression tests
    /// can compare emitted work across schema refactors.
    pub fn segments_digest(&self) -> String {
        let encoded = serde_json::to_vec(&self.segments).expect("segments serialize");
        let mut hasher = Sha256::new();
        hasher.update(&encoded);
        format!("{:x}", hasher.finalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::geometry::Point2D;
    use beambench_core::FinishPosition;

    #[test]
    fn execution_plan_serialization_roundtrip() {
        let plan = ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "abc123".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 500.0,
            estimated_duration_secs: 120.0,
            segments: vec![],
            layer_order: vec!["layer1".to_string()],
            warnings: vec![],
            failed_entries: vec![],
        };

        let json = serde_json::to_string(&plan).unwrap();
        let restored: ExecutionPlan = serde_json::from_str(&json).unwrap();
        assert_eq!(plan, restored);
    }

    #[test]
    fn plan_segment_tagged_serialization_travel() {
        let segment = PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(10.0, 10.0),
        };

        let json = serde_json::to_string(&segment).unwrap();
        assert!(json.contains(r#""type":"travel"#));

        let restored: PlanSegment = serde_json::from_str(&json).unwrap();
        assert_eq!(segment, restored);
    }

    #[test]
    fn plan_segment_tagged_serialization_vector() {
        let segment = PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: "entry1".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };

        let json = serde_json::to_string(&segment).unwrap();
        assert!(json.contains(r#""type":"vector"#));

        let restored: PlanSegment = serde_json::from_str(&json).unwrap();
        assert_eq!(segment, restored);
    }

    #[test]
    fn plan_segment_tagged_serialization_raster() {
        let segment = PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: "entry1".to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 2.5,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        };

        let json = serde_json::to_string(&segment).unwrap();
        assert!(json.contains(r#""type":"raster"#));
        assert!(json.contains(r#""direction_mode":"bidirectional"#));
        assert!(json.contains(r#""power_mode":"binary"#));

        let restored: PlanSegment = serde_json::from_str(&json).unwrap();
        assert_eq!(segment, restored);
    }

    #[test]
    fn plan_stats_from_execution_plan() {
        let plan = ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 750.0,
            estimated_duration_secs: 180.0,
            segments: vec![
                PlanSegment::Travel {
                    start: Point2D::new(0.0, 0.0),
                    end: Point2D::new(10.0, 10.0),
                },
                PlanSegment::Vector {
                    wait: Default::default(),
                    polyline: vec![Point2D::new(0.0, 0.0)],
                    closed: false,
                    power_percent: 80.0,
                    speed_mm_min: 1000.0,
                    layer_id: "layer1".to_string(),
                    cut_entry_id: "entry1".to_string(),
                    perforation_enabled: false,
                    perforation_on_ms: 0.0,
                    perforation_off_ms: 0.0,
                    source_object_id: None,
                    source_subpath_index: None,
                },
            ],
            layer_order: vec!["layer1".to_string()],
            warnings: vec![
                PlanWarning {
                    message: "Test warning 1".to_string(),
                },
                PlanWarning {
                    message: "Test warning 2".to_string(),
                },
            ],
            failed_entries: vec![],
        };

        let stats = plan.stats();
        assert_eq!(stats.distance_mm, 750.0);
        assert_eq!(stats.duration_secs, 180.0);
        assert_eq!(stats.segment_count, 2);
        assert_eq!(stats.warning_count, 2);
    }

    #[test]
    fn scanline_serialization_roundtrip() {
        let scanline = Scanline {
            y_mm: 10.5,
            runs: vec![ScanRun {
                start_x_mm: 5.0,
                end_x_mm: 15.0,
                power_values: vec![100, 150, 200],
            }]
            .into(),
            direction: ScanDirection::LeftToRight,
        };

        let json = serde_json::to_string(&scanline).unwrap();
        let restored: Scanline = serde_json::from_str(&json).unwrap();
        assert_eq!(scanline, restored);
    }

    #[test]
    fn cut_entry_id_roundtrips_through_plan_segment_json() {
        let vector = PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(1.0, 2.0), Point2D::new(3.0, 4.0)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 900.0,
            layer_id: "layer-a".to_string(),
            cut_entry_id: "entry-a".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };

        let json = serde_json::to_string(&vector).unwrap();
        let restored: PlanSegment = serde_json::from_str(&json).unwrap();
        match restored {
            PlanSegment::Vector { cut_entry_id, .. } => assert_eq!(cut_entry_id, "entry-a"),
            _ => panic!("expected vector segment"),
        }
    }

    #[test]
    fn segments_digest_ignores_plan_metadata() {
        let mut plan = ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "hash-a".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            total_distance_mm: 10.0,
            estimated_duration_secs: 1.0,
            segments: vec![PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 1000.0,
                layer_id: "layer-1".to_string(),
                cut_entry_id: "entry-1".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            }],
            layer_order: vec!["layer-1".to_string()],
            warnings: vec![],
            failed_entries: vec![],
        };
        let original = plan.segments_digest();

        plan.id = Uuid::new_v4();
        plan.revision_hash = "hash-b".to_string();
        plan.created_at = Utc::now();
        assert_eq!(original, plan.segments_digest());
    }

    #[test]
    fn segments_digest_changes_when_emitted_segments_change() {
        let mut plan = ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "hash-a".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            total_distance_mm: 10.0,
            estimated_duration_secs: 1.0,
            segments: vec![PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 1000.0,
                layer_id: "layer-1".to_string(),
                cut_entry_id: "entry-1".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            }],
            layer_order: vec!["layer-1".to_string()],
            warnings: vec![],
            failed_entries: vec![],
        };
        let original = plan.segments_digest();

        if let PlanSegment::Vector {
            speed_mm_min,
            cut_entry_id,
            ..
        } = &mut plan.segments[0]
        {
            *speed_mm_min = 1200.0;
            *cut_entry_id = "entry-2".to_string();
        }

        assert_ne!(original, plan.segments_digest());
    }

    #[test]
    fn scan_direction_serialization() {
        let left = ScanDirection::LeftToRight;
        let json = serde_json::to_string(&left).unwrap();
        assert!(json.contains(r#""left_to_right"#));

        let right = ScanDirection::RightToLeft;
        let json = serde_json::to_string(&right).unwrap();
        assert!(json.contains(r#""right_to_left"#));
    }

    #[test]
    fn direction_mode_serialization() {
        let bi = DirectionMode::Bidirectional;
        let json = serde_json::to_string(&bi).unwrap();
        assert!(json.contains(r#""bidirectional"#));

        let uni = DirectionMode::Unidirectional;
        let json = serde_json::to_string(&uni).unwrap();
        assert!(json.contains(r#""unidirectional"#));
    }

    #[test]
    fn power_mode_serialization() {
        let binary = PowerMode::Binary;
        let json = serde_json::to_string(&binary).unwrap();
        assert!(json.contains(r#""binary"#));

        let grayscale = PowerMode::Grayscale;
        let json = serde_json::to_string(&grayscale).unwrap();
        assert!(json.contains(r#""grayscale"#));
    }

    // Pre-M1 `OptimizationSettings` / `CutOrderStrategy` tests removed
    // in Phase 5b along with the types themselves. The post-M1 equivalent
    // coverage lives in `beambench_core::optimization::tests` for the
    // persisted DTO round-trip + patch semantics, and in
    // `tests/phase4b_flag_effects.rs` / `tests/phase4c_flag_effects.rs`
    // for planner-level flag behavior.

    #[test]
    fn finish_position_default_is_origin() {
        assert_eq!(FinishPosition::default(), FinishPosition::Origin);
    }

    #[test]
    fn planner_calibration_default_is_disabled() {
        let cal = PlannerCalibration::default();
        assert_eq!(cal.dot_width_mm, 0.0);
        assert!(!cal.enable_dot_width);
        assert_eq!(cal.max_speed_mm_min, 0.0);
        assert_eq!(cal.acceleration_mm_s2, 0.0);
        assert!(!cal.slow_overscan_approach);
    }

    #[test]
    fn raster_motion_points_apply_direction_overscan_and_vertical_axis() {
        let scanline = Scanline {
            y_mm: 7.0,
            runs: vec![ScanRun {
                start_x_mm: 10.0,
                end_x_mm: 20.0,
                power_values: vec![],
            }]
            .into(),
            direction: ScanDirection::RightToLeft,
        };

        let (start, end) = raster_scanline_motion_points(
            &scanline,
            ScanAxis::Vertical,
            90.0,
            Point2D::zero(),
            2.0,
        )
        .unwrap();

        assert_eq!(start, Point2D::new(7.0, 22.0));
        assert_eq!(end, Point2D::new(7.0, 8.0));
    }

    #[test]
    fn raster_motion_points_rotate_about_scan_origin() {
        let scanline = Scanline {
            y_mm: 0.0,
            runs: vec![ScanRun {
                start_x_mm: 0.0,
                end_x_mm: 10.0,
                power_values: vec![],
            }]
            .into(),
            direction: ScanDirection::LeftToRight,
        };

        let (start, end) = raster_scanline_motion_points(
            &scanline,
            ScanAxis::Horizontal,
            45.0,
            Point2D::new(5.0, 6.0),
            0.0,
        )
        .unwrap();

        assert!((start.x - 5.0).abs() < 1e-10);
        assert!((start.y - 6.0).abs() < 1e-10);
        let diagonal = 10.0 / 2.0_f64.sqrt();
        assert!((end.x - (5.0 + diagonal)).abs() < 1e-10);
        assert!((end.y - (6.0 + diagonal)).abs() < 1e-10);
    }

    #[test]
    fn raster_power_fields_backward_compat_deserialization() {
        // Old JSON without power fields should deserialize with defaults
        let json = r#"{
            "type":"raster",
            "scanlines":[],
            "line_interval_mm":0.1,
            "direction_mode":"bidirectional",
            "power_mode":"binary",
            "speed_mm_min":2000.0,
            "layer_id":"layer1",
            "overscan_mm":0.0
        }"#;
        let segment: PlanSegment = serde_json::from_str(json).unwrap();
        if let PlanSegment::Raster {
            power_max_percent,
            power_min_percent,
            ..
        } = &segment
        {
            assert_eq!(*power_max_percent, 100.0);
            assert_eq!(*power_min_percent, 0.0);
        } else {
            panic!("Expected Raster variant");
        }
    }

    #[test]
    fn raster_power_fields_roundtrip_non_default() {
        let segment = PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: "entry1".to_string(),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            power_max_percent: 80.0,
            power_min_percent: 15.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        };

        let json = serde_json::to_string(&segment).unwrap();
        let restored: PlanSegment = serde_json::from_str(&json).unwrap();

        if let PlanSegment::Raster {
            power_max_percent,
            power_min_percent,
            ..
        } = &restored
        {
            assert_eq!(*power_max_percent, 80.0);
            assert_eq!(*power_min_percent, 15.0);
        } else {
            panic!("Expected Raster variant");
        }
    }

    #[test]
    fn offset_fill_segment_creation() {
        let segment = PlanSegment::OffsetFill {
            layer_id: "layer1".to_string(),
            object_id: "obj1".to_string(),
            offset_mm: 0.5,
            angle_deg: 45.0,
        };

        if let PlanSegment::OffsetFill {
            offset_mm,
            angle_deg,
            ..
        } = &segment
        {
            assert_eq!(*offset_mm, 0.5);
            assert_eq!(*angle_deg, 45.0);
        } else {
            panic!("Expected OffsetFill variant");
        }
    }

    #[test]
    fn offset_fill_segment_serialization_roundtrip() {
        let segment = PlanSegment::OffsetFill {
            layer_id: "layer1".to_string(),
            object_id: "obj1".to_string(),
            offset_mm: 1.0,
            angle_deg: 90.0,
        };

        let json = serde_json::to_string(&segment).unwrap();
        assert!(json.contains(r#""type":"offset_fill"#));

        let restored: PlanSegment = serde_json::from_str(&json).unwrap();
        assert_eq!(segment, restored);
    }
}

/// Length of a vector path as it is cut: a closed contour includes the edge
/// back to its first point, unless the points already repeat it (matching the
/// G-code emitter, which appends that closing move).
pub fn vector_path_length(points: &[Point2D], closed: bool) -> f64 {
    let open: f64 = points
        .windows(2)
        .map(|pair| pair[0].distance_to(&pair[1]))
        .sum();
    match (closed, points.first(), points.last()) {
        (true, Some(first), Some(last)) if points.len() > 1 => open + last.distance_to(first),
        _ => open,
    }
}
