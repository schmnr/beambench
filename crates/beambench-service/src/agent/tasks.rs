//! Short routes from a user's goal to the operations an agent can inspect.
use serde::Serialize;

#[derive(Serialize)]
pub struct Task {
    pub title: &'static str,
    pub discover: &'static str,
    pub steps: &'static [&'static str],
    pub aliases: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<&'static str>,
    #[serde(skip)]
    pub operations: &'static [&'static str],
    #[serde(skip)]
    pub commands: &'static [&'static str],
}

pub const TASKS: &[Task] = &[
    Task {
        title: "Find PrintCutCarve (PCC) designs",
        provider: Some("printcutcarve"),
        discover: "beambench-cli agent commands pcc --live --json",
        aliases: &["pcc", "printcutcarve", "print cut carve"],
        operations: &[
            "connected_library_search",
            "connected_library_collections",
            "connected_library_files",
            "connected_library_status",
            "connected_library_thumbnail",
            "connected_library_prepare_insert",
            "connected_library_insert",
            "connected_library_connect",
            "connected_library_open_website",
            "connected_library_cancel",
            "connected_library_disconnect",
        ],
        commands: &[],
        steps: &[
            "Set provider to printcutcarve. Check connected_library_status with restore set to false. If account.capabilities.search is true, use connected_library_search with a design description in q. PrintCutCarve sends search words to Google for image matching.",
            "Omit collection to search all accessible packs. Keep the website order. Results with matched set to false are suggestions.",
            "To browse or when design search is unavailable, use connected_library_collections. Pass a returned pack id as collection to connected_library_files. Use an empty q to browse or enter part of a name to filter.",
            "Pass nextCursor as cursor with the same query and pack. Check unavailableFiles. Preview a file with connected_library_thumbnail before inserting it into the project.",
        ],
    },
    Task {
        title: "Find Craftgineer files",
        provider: Some("craftgineer"),
        discover: "beambench-cli agent commands craftgineer --live --json",
        aliases: &["craftgineer", "craft gineer"],
        operations: &[
            "connected_library_files",
            "connected_library_status",
            "connected_library_thumbnail",
            "connected_library_prepare_insert",
            "connected_library_insert",
            "connected_library_connect",
            "connected_library_open_website",
            "connected_library_cancel",
            "connected_library_disconnect",
        ],
        commands: &[],
        steps: &[
            "Set provider to craftgineer. Check connected_library_status with restore set to false. Use connected_library_files with an empty q to browse, or set q to part of a filename. Omit collection.",
            "Pass nextCursor as cursor with the same query to continue. Use connected_library_thumbnail with the returned file for a WebP preview. Insertion edits the project.",
        ],
    },
    Task {
        title: "Vectorize a logo or line drawing",
        provider: None,
        discover: "beambench-cli agent commands vectorizer --live --json",
        aliases: &[
            "vectorizer",
            "vectorize",
            "vectorize image",
            "vectorize an image",
            "vectorization",
            "vectorise",
            "vectoriser",
            "bitmap to vector",
            "image to vector",
            "image trace",
            "line art",
            "tracing",
            "trace",
        ],
        operations: &["trace_image_preview", "trace_image", "trace_image_colors"],
        commands: &["project import-image", "design describe", "design render"],
        steps: &[
            "Use design describe and take the id of a raster_image object as object_id. To import a new image use project import-image with a layer and physical width. Existing vectors usually need no tracing.",
            "Use trace_image_preview to compare thresholds and inspect paths in source pixels. Check small gaps and openings in letters. Adjust turdsize to remove specks without losing detail.",
            "Use trace_image with delete_source set to false for editable paths, or trace_image_colors for color regions. Inspect the result with design render. Check that a retained source cannot also engrave.",
        ],
    },
    Task {
        title: "Prepare a photograph for raster engraving",
        provider: None,
        discover: "beambench-cli agent commands image-prep --live --json",
        aliases: &[
            "image prep",
            "image prep tools",
            "image preparation",
            "photo prep",
            "prepare image",
            "prepare an image",
            "prepare photo",
            "photo engraving",
            "engrave photo",
            "raster prep",
            "image adjustments",
            "dithering",
            "dither",
        ],
        operations: &[
            "auto_adjust_image",
            "adjust_image_preview",
            "render_dither_sample",
            "get_image_presets",
            "save_processed_bitmap",
        ],
        commands: &[
            "project import-image",
            "design describe",
            "project edit apply-adjust-image-dialog",
            "design render",
        ],
        steps: &[
            "Use design describe and take the id of a raster_image object as object_id. Run auto_adjust_image for suggested brightness, contrast, gamma and sharpen values. Copy those four values into the adjust_image_preview example.",
            "Preview the original and suggested values at the intended size and DPI. Decode png_base64 and inspect highlights and shadows. Compare dither modes from agent types RasterMode. Set pixel_sample to true to inspect fine detail.",
            "Previews leave the project unchanged. To apply a choice, inspect agent types RasterAdjustments and agent types RasterSettings. Preserve the other layer settings and use project edit apply-adjust-image-dialog.",
        ],
    },
];
