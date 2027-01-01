//! Core application logic for Beam Bench.
//! Owns project model, app state, and business rules.

pub mod alignment;
pub mod app_state;
pub mod array_ops;
pub mod art_library;
pub mod asset;
pub mod barcode_gen;
pub mod custom_gcode;
pub mod diagnostics;
mod double_option;
pub mod export_bitmap;
mod export_common;
pub mod export_dxf;
pub mod export_eps;
pub mod export_pdf;
pub mod export_print;
pub mod export_svg;
pub mod galvo;
pub mod import;
pub mod import_clb;
pub mod import_dxf;
pub mod import_galvo_cfg;
pub mod import_gcode;
pub mod import_lbart;
pub mod import_lbdev;
pub mod import_lbrn;
pub mod import_pdf;
pub mod layer;
pub mod machine_profile;
pub mod macros;
pub mod material;
pub mod object;
pub mod operations;
pub mod optimization;
pub mod potrace;
pub mod print_and_cut;
pub mod project;
pub mod quality_test;
pub mod settings;
pub mod text_path;
pub mod trace;
pub mod variable_text;
pub mod vector;
pub mod workspace;

pub use app_state::{AppState, AppStatus, BuildInfo};
pub use array_ops::{
    CircularArrayConfig, GridArrayConfig, GridArraySizingMode, SpacingMode, circular_array,
    copy_along_path, copy_along_path_guide_length, fit_grid_array_counts, grid_array,
    grid_array_in_project, grid_array_layout_bounds, rubber_band_outline,
};
pub use art_library::{
    ART_LIBRARY_FORMAT_VERSION, ART_LIBRARY_SNAPSHOT_MEDIA_TYPE, ArtLibraryDocument,
    ArtLibraryItem, ArtLibraryItemKind, ArtLibrarySelectionSnapshot, ArtLibrarySnapshotAsset,
    ArtLibraryTextSourceMetadata,
};
pub use asset::{Asset, AssetId, AssetMediaType};
pub use barcode_gen::generate_barcode;
pub use custom_gcode::{
    ALLOWED_CUSTOM_GCODE_PLACEHOLDERS, CustomGcodeBaseFlavor, CustomGcodeDialect,
    MAX_COMMAND_TEMPLATE_BYTES, MAX_HEADER_FOOTER_TEMPLATE_BYTES,
};
pub use export_bitmap::save_processed_bitmap;
pub use export_dxf::export_dxf;
pub use export_eps::{export_ai, export_eps};
pub use export_pdf::export_pdf;
pub use export_print::{
    PrintAppearance, PrintDocument, PrintMode, render_print_document,
    render_print_document_with_options, render_print_document_with_selection, render_print_png,
    render_print_png_with_options,
};
pub use export_svg::export_svg;
pub use galvo::GalvoLensSlot;
pub use import::{ImportError, import_image, import_svg};
pub use import_dxf::{DxfEntity, DxfParseReport, parse_dxf, parse_dxf_with_report};
pub use import_gcode::{GcodeLine, import_gcode_as_vecpaths, parse_gcode};
pub use import_lbrn::{LbrnCutEntry, LbrnDocument, LbrnLayer, LbrnShape, parse_lbrn_project};
pub use import_pdf::{
    PdfArtwork, PdfImage, PdfPaintMode, PdfPaintedPath, PdfRgbColor, parse_eps_paths,
    parse_pdf_artwork, parse_pdf_painted_paths, parse_pdf_paths,
};
pub use layer::{
    CUT_PAUSE_MAX_MS, CutEntry, CutEntryId, CutEntryPatch, CutEntryTemplate,
    DEFAULT_DOT_SPACING_MM, DEFAULT_DOT_TIME_MS, DEFAULT_LEAD_ANGLE_DEG, DEPTH_LAYERS_MAX,
    DOT_SPACING_MAX_MM, DOT_SPACING_MIN_MM, DOT_TIME_MAX_MS, DOT_TIME_MIN_MS, DepthCleanup,
    FOCUS_STEP_MAX_MM, FOCUS_STEP_TOTAL_MAX_MM, FillGroupingMode, GLOBAL_PASSES_MAX,
    LEAD_ANGLE_MAX_DEG, LEAD_ANGLE_MIN_DEG, LEAD_LENGTH_MAX_MM, LaserTube, LaserTubeSettings,
    Layer, LayerBatchToggle, LayerId, LayerPatch, LayerPowerMode, OVERCUT_MAX_MM,
    OffsetFillGroupingMode, OperationType, PatternLayoutTag, RasterSettings, SecondTubePower,
    VectorSettings, focus_drop_mm, validate_focus_step, validate_focus_total,
    validate_focus_travel, validate_global_passes, validate_round_angle_step,
};
pub use machine_profile::{
    GcodeLaserSource, GcodeSourceKind, GrblJogMode, MachineConnectionPreference, MachineProfile,
    MachineProfileId, MachineProfileSnapshot, MarlinLaserCommandMode, RUIDA_KNOWN_MAGIC_KEYS,
    RotaryAxis, RotaryType, RuidaRotaryAxis, RuidaTableAxis, SavedCameraConfig,
    ScanningOffsetEntry, SerialDtrMode, TransferMode, XToolV2StoredCredentials, ZAxisMode,
    is_valid_ruida_magic_key,
};
pub use macros::MacroDefinition;
pub use material::{CutSettings, MaterialPreset};
pub use object::{
    ImageMaskPolarity, ImageMaskRef, LayerRef, ObjectData, ObjectId, ProjectObject, ShapeKind,
    TextAlignment, TextAlignmentV, TextCirclePlacement, TextFontSource, TextLayoutMode,
    TextTransformStyle,
};
pub use operations::{
    flip_objects, lock_objects, move_objects_in_outliner, move_objects_to_position,
    push_draw_order, reassign_layer, rotate_objects, select_all_in_layer, select_open_shapes,
    set_layer_air_assist, set_layer_visible, set_objects_visible, unlock_objects,
};
pub use optimization::{
    DirectionOrder, FinishPosition, OptimizationOrderKey, ProjectOptimization,
    ProjectOptimizationPatch,
};
pub use potrace::types::TurnPolicy;
pub use print_and_cut::{
    MAX_SCALE_FACTOR, MIN_SCALE_FACTOR, MIN_TARGET_SEPARATION_MM, PrintAndCutAlignment,
    PrintAndCutError, PrintAndCutMode,
};
pub use project::{Project, ProjectMetadata};
pub use quality_test::{
    FocusTestSettings, FocusTestZMode, IntervalTestSettings, MaterialTestAxis,
    MaterialTestAxisParam, MaterialTestRecipe, MaterialTestSettings, QualityTestError,
    QualityTestOrdering, QualityTestRequest, QualityTestSettings, QualityTestWarning,
};
pub use settings::{
    AppSettings, ArtworkDisplayMode, CursorSize, DisplayUnit, IconSize, ImagePreset, SavedPosition,
    SpeedTimeUnit, UiTheme,
};
pub use text_path::{apply_path_to_text, apply_path_to_text_with_options};
pub use trace::{TraceConfig, trace_image, trace_image_preview_fast};
pub use variable_text::{
    MergeField, MergeFieldInfo, VariableTextConfig, VariableTextMode, VariableTextSource,
    advance_sequence_value, parse_csv, parse_merge_fields, resolve_text, resolve_text_in_project,
    wrap_sequence_value,
};
pub use workspace::{Workspace, WorkspaceOrigin};
