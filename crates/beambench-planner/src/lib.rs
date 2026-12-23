//! Toolpath planning for Beam Bench.
//! Generates optimized laser paths from design objects.

pub mod builder;
pub mod cut_quality;
pub mod cylinder;
pub mod depth;
pub mod error;
pub mod extensions;
pub mod fill_raster;
pub mod galvo;
pub mod image_params;
pub mod optimize;
pub mod plan;
pub mod print_and_cut;
pub mod ramp;
pub mod runs;
pub mod scanline;
pub mod stats;
pub mod validate;
pub mod wobble;

pub use beambench_core::layer::OperationType;
pub use beambench_core::workspace::WorkspaceOrigin;
pub use builder::{
    build_frame_plan, build_hull_frame_plan, build_plan, build_plan_with_input,
    build_plan_with_input_and_cache, calculate_job_origin_bounds, calculate_plan_bounds,
    calculate_work_bounds, object_contributes_to_job, offset_fill_boolean_tolerances_mm,
};
pub use cylinder::{CylinderError, CylinderWarp};
pub use depth::DepthMapOutput;
pub use error::{BoundsAxis, BoundsBoundary, BoundsViolation, PlannerError};
pub use extensions::{
    air_assist_commands, anchor_segments_to_target, anchor_segments_to_target_for_origin,
    apply_tabs, apply_workspace_origin_transform, flip_bounds_y, job_anchor_point,
    job_anchor_point_for_origin, transform_bounds_for_origin, translate_segments, z_offset_command,
};
pub use galvo::{
    GalvoMarkParams, GalvoPassMarker, GalvoPlanError, GalvoProgram, GalvoStroke, GalvoStrokeKind,
    GalvoWait, estimate_galvo_duration_secs, lower_plan_to_galvo,
    lower_plan_to_galvo_with_grayscale, lower_plan_to_galvo_with_grayscale_buckets,
};
pub use image_params::build_image_raster_params;
pub use optimize::{OptimizationRuntime, PlannerCancellation, PlannerInput};
pub use plan::{
    DepthPassTag, DirectionMode, ExecutionPlan, PlanEntryFailure, PlanEntryFailureReason,
    PlanSegment, PlanStats, PlanWait, PlanWarning, PlannerCalibration, PowerMode, ScanAxis,
    ScanDirection, ScanRun, Scanline, raster_local_to_world, raster_scanline_motion_points,
};
pub use print_and_cut::{
    RasterRotationPolicy, apply_transform_to_segments, validate_transformed_canvas_bounds,
};
