//! Preview generation for Beam Bench.
//! Distills ExecutionPlans into lightweight PreviewData for canvas rendering.

pub mod distill;
pub mod types;

pub use distill::{
    distill_preview, distill_preview_with_calibration, distill_with_offsets,
    segment_preview_sequences,
};
pub use types::{
    PreviewData, PreviewFrame, PreviewLayer, PreviewStats, RasterPreview, RasterPreviewBitmap,
    RasterRunExtent, TravelMove, VectorPreview,
};
