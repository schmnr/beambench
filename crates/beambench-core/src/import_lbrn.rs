//! Lbrn project (`.lbrn2` and legacy `.lbrn`) import.
//!
//! Lbrn does not publish a formal project-file schema, so this parser is
//! deliberately tolerant: it reads the stable XML concepts shared by both
//! formats, preserves known artwork and cut settings, and reports unknown
//! elements without rejecting the rest of the project.

use std::collections::HashMap;

use base64::Engine;
use beambench_common::path::{PathCommand, SubPath, VecPath};
use beambench_common::{RasterAdjustments, RasterMode, Transform2D};
use roxmltree::Node;

use crate::OperationType;
use crate::layer::{LaserTubeSettings, SecondTubePower};

// The external XML format uses a product-specific root element. Keep the
// compatibility token out of user-facing names while still accepting genuine
// `.lbrn` and `.lbrn2` files.
const LBRN_PROJECT_ROOT: &str = concat!("Light", "BurnProject");

#[derive(Debug, Clone, PartialEq)]
pub struct LbrnDocument {
    pub app_version: String,
    pub format_version: String,
    pub material_height_mm: Option<f64>,
    pub mirror_x: bool,
    pub mirror_y: bool,
    pub notes: String,
    pub layers: Vec<LbrnLayer>,
    pub shapes: Vec<LbrnShape>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LbrnLayer {
    pub index: u32,
    pub name: String,
    pub priority: i32,
    pub entries: Vec<LbrnCutEntry>,
    pub is_tool_layer: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LbrnCutEntry {
    pub operation: OperationType,
    pub speed_mm_min: f64,
    pub power_percent: f64,
    pub power_min_percent: f64,
    pub passes: u32,
    pub air_assist: bool,
    pub output_enabled: bool,
    pub line_interval_mm: Option<f64>,
    pub scan_angle_deg: Option<f64>,
    pub crosshatch: bool,
    pub raster_mode: Option<RasterMode>,
    pub laser_tube: Option<LaserTubeSettings>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LbrnShape {
    Rectangle {
        layer_index: u32,
        transform: Transform2D,
        width_mm: f64,
        height_mm: f64,
        corner_radius_mm: f64,
    },
    Ellipse {
        layer_index: u32,
        transform: Transform2D,
        radius_x_mm: f64,
        radius_y_mm: f64,
    },
    Path {
        layer_index: u32,
        path: VecPath,
    },
    Text {
        layer_index: u32,
        transform: Transform2D,
        content: String,
        font_family: String,
        font_height_mm: f64,
        horizontal_alignment: i32,
        vertical_alignment: i32,
        bold: bool,
        italic: bool,
        welded: bool,
        letter_spacing_mm: f64,
        line_spacing_mm: f64,
    },
    Bitmap {
        layer_index: u32,
        power_scale: f64,
        transform: Transform2D,
        width_mm: f64,
        height_mm: f64,
        filename: String,
        data: Vec<u8>,
        adjustments: RasterAdjustments,
    },
    Group {
        children: Vec<LbrnShape>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Vertex {
    x: f64,
    y: f64,
    outgoing: Option<(f64, f64)>,
    incoming: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrimitiveKind {
    Line,
    Bezier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Primitive {
    kind: PrimitiveKind,
    from: usize,
    to: usize,
}

#[derive(Default)]
struct SharedPaths<'a, 'input> {
    vertices: HashMap<&'a str, Node<'a, 'input>>,
    primitives: HashMap<&'a str, Node<'a, 'input>>,
}

/// Parse either a Lbrn 2 (`FormatVersion="1"`) or legacy Lbrn
/// (`FormatVersion="0"`) project from XML bytes.
pub fn parse_lbrn_project(bytes: &[u8]) -> Result<LbrnDocument, String> {
    read_xml(bytes, false)
}

pub(crate) fn read_artwork(bytes: &[u8]) -> Result<LbrnDocument, String> {
    read_xml(bytes, true)
}

fn read_xml(bytes: &[u8], art: bool) -> Result<LbrnDocument, String> {
    let xml = std::str::from_utf8(bytes)
        .map_err(|e| format!("Lbrn project is not valid UTF-8 XML: {e}"))?;
    let document = roxmltree::Document::parse(xml)
        .map_err(|e| format!("Lbrn project XML could not be parsed: {e}"))?;
    let root = document.root_element();
    let expected = if art {
        concat!("Light", "BurnShapes")
    } else {
        LBRN_PROJECT_ROOT
    };
    if art
        && (root.descendants().take(100_001).count() > 100_000
            || root
                .descendants()
                .any(|n| n.ancestors().take(65).count() >= 65 || n.has_tag_name("BitmapSource")))
    {
        return Err("Unsupported or overly complex artwork".into());
    }
    if root.tag_name().name() != expected {
        return Err("File is not a Lbrn project".to_string());
    }

    let app_version = root
        .attribute("AppVersion")
        .unwrap_or("unknown")
        .to_string();
    let format_version = root
        .attribute("FormatVersion")
        .unwrap_or("unknown")
        .to_string();
    let material_height_mm = parse_attr_f64(root, "MaterialHeight").filter(|v| *v > 0.0);
    let mirror_x = root.attribute("MirrorX").is_some_and(parse_lbrn_bool);
    let mirror_y = root.attribute("MirrorY").is_some_and(parse_lbrn_bool);
    let notes = root
        .children()
        .find(|node| node.has_tag_name("Notes"))
        .and_then(|node| node.attribute("Notes"))
        .unwrap_or("")
        .to_string();

    let mut layer_warnings = Vec::new();
    let mut layers = root
        .children()
        .filter(|node| {
            let name = node.tag_name().name();
            !art && (name == "CutSetting" || name.starts_with("CutSetting_"))
        })
        .filter_map(|node| parse_cut_layer(node, &mut layer_warnings))
        .collect::<Vec<_>>();
    layers.sort_by_key(|layer| (layer.priority, layer.index));

    let shared_paths = collect_shared_paths(root);
    let shared_bitmaps = collect_shared_bitmaps(root);
    let mut warnings = Vec::new();
    let mut shapes = Vec::new();
    // Pages share one set of coordinates, so importing them all would stack
    // them. Take the page the project was saved on, or the first with artwork.
    let mut pages = collect_pages(root);
    let page_count = pages.len();
    let saved_page = parse_attr_u32(root, "CurrentPage").unwrap_or(0) as usize;
    if saved_page < page_count {
        pages[..=saved_page].rotate_right(1);
    }
    for page in pages {
        warnings.clear();
        for node in page.shapes {
            if let Some(shape) = parse_shape(
                node,
                page.transform,
                None,
                &shared_paths,
                &shared_bitmaps,
                &mut warnings,
            ) {
                shapes.push(shape);
            }
        }
        if !shapes.is_empty() {
            if page_count > 1 {
                warnings.push(format!(
                    "[project_pages_not_imported] This project has {page_count} pages. Only the page \"{}\" was imported.",
                    page.name
                ));
            }
            break;
        }
    }

    if shapes.is_empty() {
        return Err("Lbrn project contains no supported artwork".to_string());
    }

    warnings.extend(layer_warnings);
    Ok(LbrnDocument {
        app_version,
        format_version,
        material_height_mm,
        mirror_x,
        mirror_y,
        notes,
        layers,
        shapes,
        warnings,
    })
}

struct Page<'a, 'input> {
    name: String,
    transform: Transform2D,
    shapes: Vec<Node<'a, 'input>>,
}

/// The first page's shapes sit directly under the root. Each further page is
/// a group marked `SubType="Page"`.
fn collect_pages<'a, 'input>(root: Node<'a, 'input>) -> Vec<Page<'a, 'input>> {
    let page_name = |name: Option<&str>, number: usize| match name.map(str::trim) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => number.to_string(),
    };
    let mut pages = vec![Page {
        name: page_name(root.attribute("Page0Name"), 1),
        transform: Transform2D::identity(),
        shapes: Vec::new(),
    }];
    for node in root.children().filter(|node| node.has_tag_name("Shape")) {
        if node.attribute("Type") == Some("Group") && node.attribute("SubType") == Some("Page") {
            let name = page_name(node.attribute("Name"), pages.len() + 1);
            pages.push(Page {
                name,
                transform: parse_xform(node),
                shapes: node
                    .children()
                    .find(|child| child.has_tag_name("Children"))
                    .unwrap_or(node)
                    .children()
                    .filter(|child| child.has_tag_name("Shape"))
                    .collect(),
            });
        } else {
            pages[0].shapes.push(node);
        }
    }
    pages
}

/// The power a layer has when the file leaves it out.
const DEFAULT_MAX_POWER_PERCENT: f64 = 20.0;

fn parse_cut_layer(node: Node<'_, '_>, warnings: &mut Vec<String>) -> Option<LbrnLayer> {
    let index = child_value(node, &["index"])?.parse::<u32>().ok()?;
    let name = child_value(node, &["name"])
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| lbrn_layer_name(index));
    let priority = child_value(node, &["priority"])
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(index as i32);
    let is_tool_layer =
        index >= 30 || name.eq_ignore_ascii_case("T1") || name.eq_ignore_ascii_case("T2");

    if is_tool_layer {
        return Some(LbrnLayer {
            index,
            name,
            priority,
            entries: Vec::new(),
            is_tool_layer: true,
        });
    }

    let enabled = output_allowed(node);
    let mut entries = Vec::new();
    let mut has_galvo_settings = false;
    for setting in std::iter::once(node).chain(
        node.children()
            .filter(|child| child.has_tag_name("SubLayer")),
    ) {
        let operations = lbrn_operations(
            setting.attribute("type").unwrap_or_default(),
            setting.tag_name().name(),
        );
        if operations.is_empty() {
            warnings.push(format!("[unsupported_sublayer] Layer {index} has an unknown operation. Review the layer before running."));
            continue;
        }
        has_galvo_settings |= ["frequency", "frequencyKHz", "pulseWidth", "pulseWidthNs"]
            .iter()
            .any(|key| {
                child_value(setting, &[*key]).is_some_and(|value| {
                    !value.trim().is_empty() && value.trim().parse::<f64>() != Ok(0.0)
                })
            });
        entries.extend(cut_entries(setting, enabled, operations));
    }
    if has_galvo_settings {
        warnings.push(format!("[galvo_settings_not_imported] Check frequency and pulse width on layer {index} before marking."));
    }
    Some(LbrnLayer {
        index,
        name,
        priority,
        entries,
        is_tool_layer: false,
    })
}

fn output_allowed(node: Node<'_, '_>) -> bool {
    ["doOutput", "output", "outputEnabled"]
        .iter()
        .all(|key| child_value(node, &[*key]).is_none_or(parse_lbrn_bool))
}

fn cut_entries(
    node: Node<'_, '_>,
    layer_enabled: bool,
    operations: Vec<OperationType>,
) -> Vec<LbrnCutEntry> {
    let speed_mm_min = child_value(node, &["speed"])
        .and_then(|value| value.parse::<f64>().ok())
        // Lbrn stores speed in mm/s even when its UI displays mm/min.
        .map(|speed_mm_s| speed_mm_s * 60.0)
        .unwrap_or(1000.0);
    let power_percent = child_value(node, &["maxPower", "power"])
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(DEFAULT_MAX_POWER_PERCENT)
        .clamp(0.0, 100.0);
    let power_min_percent = child_value(node, &["minPower"])
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0)
        .clamp(0.0, 100.0);
    let second_tube = child_bool(node, &["enableLaser2"]).then(|| SecondTubePower {
        power_percent: child_value(node, &["maxPower2"])
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(DEFAULT_MAX_POWER_PERCENT)
            .clamp(0.0, 100.0),
        power_min_percent: child_value(node, &["minPower2"])
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(0.0)
            .clamp(0.0, 100.0),
    });
    let first_tube = child_value(node, &["enableLaser1"])
        .map(parse_lbrn_bool)
        .unwrap_or(true);
    let (power_percent, power_min_percent, laser_tube) =
        LaserTubeSettings::imported(first_tube, power_percent, power_min_percent, second_tube);
    let passes = child_value(node, &["numPasses", "passes", "passCount"])
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(1)
        .max(1);
    // Newer files leave out a setting that has its default value, and both of
    // these are on by default.
    let air_assist = child_value(node, &["runBlower", "airAssist", "air"])
        .map(parse_lbrn_bool)
        .unwrap_or(true);
    let output_enabled = layer_enabled
        && output_allowed(node)
        && child_value(node, &["suboutput"]).is_none_or(parse_lbrn_bool);
    let line_interval_mm = child_value(node, &["interval", "lineInterval"])
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| *value > 0.0);
    let scan_angle_deg =
        child_value(node, &["angle", "scanAngle"]).and_then(|value| value.parse::<f64>().ok());
    let crosshatch = child_bool(node, &["crossHatch", "crosshatch"]);
    let raster_mode = child_value(node, &["ditherMode", "imageMode"]).map(parse_raster_mode);

    operations
        .into_iter()
        .map(|operation| LbrnCutEntry {
            operation,
            speed_mm_min,
            power_percent,
            power_min_percent,
            passes,
            air_assist,
            output_enabled,
            line_interval_mm,
            scan_angle_deg,
            crosshatch,
            raster_mode,
            laser_tube,
        })
        .collect()
}

fn lbrn_operations(raw_type: &str, tag_name: &str) -> Vec<OperationType> {
    let normalized = raw_type
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    use OperationType::{Fill, Image, Line, OffsetFill};
    if tag_name == "CutSetting_Img" {
        return vec![Image];
    }
    match normalized.as_str() {
        "image" => vec![Image],
        "scan" | "fill" => vec![Fill],
        "line" | "cut" => vec![Line],
        "offset" | "offsetfill" => vec![OffsetFill],
        "cutscan" | "scancut" | "fillline" | "linefill" => vec![Fill, Line],
        // Never invent another pass for an unrecognized nested operation.
        _ if tag_name == "SubLayer" => Vec::new(),
        // Preserve legacy top-level names that include additional qualifiers.
        kind if kind.contains("scan") && kind.contains("cut") => vec![Fill, Line],
        kind if kind.contains("offset") => vec![OffsetFill],
        kind if kind.contains("scan") || kind.contains("fill") => vec![Fill],
        _ => vec![Line],
    }
}

fn parse_raster_mode(value: &str) -> RasterMode {
    let normalized = value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    match normalized.as_str() {
        "grayscale" | "greyscale" => RasterMode::Grayscale,
        "threshold" | "passthrough" => RasterMode::Threshold,
        "floydsteinberg" => RasterMode::FloydSteinberg,
        "ordered" | "ordereddither" => RasterMode::OrderedDither,
        "jarvis" => RasterMode::Jarvis,
        "sierra" => RasterMode::Sierra,
        "atkinson" => RasterMode::Atkinson,
        "halftone" => RasterMode::Halftone,
        "newsprint" => RasterMode::Newsprint,
        "sketch" => RasterMode::Sketch,
        _ => RasterMode::Stucki,
    }
}

fn parse_shape(
    node: Node<'_, '_>,
    parent_transform: Transform2D,
    inherited_layer_index: Option<u32>,
    shared_paths: &SharedPaths<'_, '_>,
    shared_bitmaps: &HashMap<(String, String), Vec<u8>>,
    warnings: &mut Vec<String>,
) -> Option<LbrnShape> {
    let shape_type = node.attribute("Type").unwrap_or("Unknown");
    let local_transform = parse_xform(node);
    let transform = parent_transform.compose(&local_transform);
    let layer_index = parse_attr_u32(node, "CutIndex")
        .or(inherited_layer_index)
        .unwrap_or(0);

    match shape_type {
        "Rect" | "Rectangle" => Some(LbrnShape::Rectangle {
            layer_index,
            transform,
            width_mm: parse_attr_f64(node, "W").unwrap_or(0.0).abs(),
            height_mm: parse_attr_f64(node, "H").unwrap_or(0.0).abs(),
            corner_radius_mm: parse_attr_f64(node, "Cr").unwrap_or(0.0),
        }),
        "Ellipse" => Some(LbrnShape::Ellipse {
            layer_index,
            transform,
            radius_x_mm: parse_attr_f64(node, "Rx").unwrap_or(0.0).abs(),
            radius_y_mm: parse_attr_f64(node, "Ry").unwrap_or(0.0).abs(),
        }),
        "Path" => match parse_path(node, transform, shared_paths) {
            Ok(path) if !path.is_empty() => Some(LbrnShape::Path { layer_index, path }),
            Ok(_) => {
                warnings.push("Skipped an empty Lbrn path".to_string());
                None
            }
            Err(error) => {
                warnings.push(format!("Skipped a Lbrn path: {error}"));
                None
            }
        },
        "Text" => {
            let content = node.attribute("Str").unwrap_or("").to_string();
            if content.is_empty() {
                warnings.push("Skipped an empty Lbrn text object".to_string());
                return None;
            }
            let font = node.attribute("Font").unwrap_or("Arial");
            let font_parts = font.split(',').collect::<Vec<_>>();
            let weight = font_parts
                .get(4)
                .and_then(|value| value.parse::<i32>().ok())
                .unwrap_or(50);
            let italic = font_parts
                .get(5)
                .is_some_and(|value| parse_lbrn_bool(value));
            Some(LbrnShape::Text {
                layer_index,
                transform,
                content,
                font_family: font_parts.first().copied().unwrap_or("Arial").to_string(),
                font_height_mm: parse_attr_f64(node, "H").unwrap_or(5.0).abs().max(0.1),
                horizontal_alignment: parse_attr_i32(node, "Ah").unwrap_or(0),
                vertical_alignment: parse_attr_i32(node, "Av").unwrap_or(0),
                bold: weight >= 75,
                italic,
                welded: node.attribute("Weld").is_some_and(parse_lbrn_bool),
                letter_spacing_mm: parse_attr_f64(node, "LS").unwrap_or(0.0),
                line_spacing_mm: parse_attr_f64(node, "LnS").unwrap_or(0.0),
            })
        }
        "Bitmap" => {
            let encoded = node.attribute("Data").unwrap_or("").trim();
            let data = if encoded.is_empty() {
                bitmap_data_key(node)
                    .and_then(|key| shared_bitmaps.get(&key))
                    .cloned()
                    .or_else(|| {
                        warnings.push(format!(
                            "Skipped bitmap {} because it has no embedded image data",
                            node.attribute("File").unwrap_or("image")
                        ));
                        None
                    })?
            } else {
                match base64::engine::general_purpose::STANDARD.decode(encoded) {
                    Ok(data) => data,
                    Err(error) => {
                        warnings.push(format!("Skipped a Lbrn bitmap with invalid data: {error}"));
                        return None;
                    }
                }
            };
            let adjustments = RasterAdjustments {
                gamma: parse_attr_f64(node, "Gamma").unwrap_or(1.0).clamp(0.1, 3.0),
                contrast: normalize_percent_adjustment(parse_attr_f64(node, "Contrast")),
                brightness: normalize_percent_adjustment(parse_attr_f64(node, "Brightness")),
                enhance_amount: parse_attr_f64(node, "EnhanceAmount")
                    .unwrap_or(0.0)
                    .max(0.0),
                enhance_radius: parse_attr_f64(node, "EnhanceRadius")
                    .unwrap_or(0.0)
                    .max(0.0),
                enhance_denoise: parse_attr_f64(node, "EnhanceDenoise")
                    .unwrap_or(0.0)
                    .max(0.0),
                ..Default::default()
            };
            let filename = node
                .attribute("File")
                .and_then(|path| std::path::Path::new(path).file_name())
                .and_then(|name| name.to_str())
                .filter(|name| !name.is_empty())
                .unwrap_or("Lbrn Bitmap.png")
                .to_string();
            Some(LbrnShape::Bitmap {
                layer_index,
                power_scale: parse_attr_f64(node, "PowerScale")
                    .unwrap_or(100.0)
                    .clamp(0.0, 100.0)
                    / 100.0,
                transform,
                width_mm: parse_attr_f64(node, "W").unwrap_or(0.0).abs(),
                height_mm: parse_attr_f64(node, "H").unwrap_or(0.0).abs(),
                filename,
                data,
                adjustments,
            })
        }
        "Group" => {
            let container = node
                .children()
                .find(|child| child.has_tag_name("Children"))
                .unwrap_or(node);
            let children = container
                .children()
                .filter(|child| child.has_tag_name("Shape"))
                .filter_map(|child| {
                    parse_shape(
                        child,
                        transform,
                        Some(layer_index),
                        shared_paths,
                        shared_bitmaps,
                        warnings,
                    )
                })
                .collect::<Vec<_>>();
            if children.is_empty() {
                warnings.push("Skipped an empty Lbrn group".to_string());
                None
            } else if children.len() == 1 {
                children.into_iter().next()
            } else {
                Some(LbrnShape::Group { children })
            }
        }
        other => {
            // Some Lbrn features retain an ordinary BackupPath. Prefer
            // that geometry over discarding the object outright.
            if let Some(backup) = node
                .children()
                .find(|child| child.has_tag_name("BackupPath"))
            {
                match parse_path(backup, transform, shared_paths) {
                    Ok(path) if !path.is_empty() => {
                        warnings.push(format!(
                            "Imported unsupported Lbrn {other} artwork from its backup path"
                        ));
                        return Some(LbrnShape::Path { layer_index, path });
                    }
                    _ => {}
                }
            }
            warnings.push(format!("Skipped unsupported Lbrn shape type: {other}"));
            None
        }
    }
}

fn bitmap_data_key(node: Node<'_, '_>) -> Option<(String, String)> {
    Some((
        node.attribute("File")?.to_string(),
        node.attribute("SourceHash").unwrap_or("").to_string(),
    ))
}

fn collect_shared_bitmaps(root: Node<'_, '_>) -> HashMap<(String, String), Vec<u8>> {
    let mut shared = HashMap::new();
    for node in root
        .descendants()
        .filter(|node| node.attribute("Type") == Some("Bitmap"))
    {
        let Some(key) = bitmap_data_key(node) else {
            continue;
        };
        let Some(encoded) = node
            .attribute("Data")
            .map(str::trim)
            .filter(|data| !data.is_empty())
        else {
            continue;
        };
        if let Ok(data) = base64::engine::general_purpose::STANDARD.decode(encoded) {
            shared.entry(key).or_insert(data);
        }
    }
    shared
}

fn normalize_percent_adjustment(value: Option<f64>) -> f64 {
    let value = value.unwrap_or(0.0);
    if value.abs() > 1.0 {
        (value / 100.0).clamp(-1.0, 1.0)
    } else {
        value.clamp(-1.0, 1.0)
    }
}

fn has_inline_vertices(node: Node<'_, '_>) -> bool {
    node.children()
        .any(|child| child.has_tag_name("V") || child.has_tag_name("VertList"))
}

fn has_inline_primitives(node: Node<'_, '_>) -> bool {
    node.children()
        .any(|child| child.has_tag_name("P") || child.has_tag_name("PrimList"))
}

fn collect_shared_paths<'a, 'input>(root: Node<'a, 'input>) -> SharedPaths<'a, 'input> {
    let mut shared = SharedPaths::default();
    for node in root
        .descendants()
        .filter(|node| node.attribute("Type") == Some("Path"))
    {
        // The two lists are deduplicated independently. Different outlines can
        // share the same curve/closure instructions while supplying new points.
        if has_inline_vertices(node)
            && let Some(id) = node.attribute("VertID")
        {
            shared.vertices.entry(id).or_insert(node);
        }
        if has_inline_primitives(node)
            && let Some(id) = node.attribute("PrimID")
        {
            shared.primitives.entry(id).or_insert(node);
        }
    }
    shared
}

fn parse_path(
    node: Node<'_, '_>,
    transform: Transform2D,
    shared_paths: &SharedPaths<'_, '_>,
) -> Result<VecPath, String> {
    let vertex_node = if has_inline_vertices(node) {
        node
    } else if let Some(id) = node.attribute("VertID") {
        *shared_paths
            .vertices
            .get(id)
            .ok_or_else(|| format!("path references missing shared vertices {id}"))?
    } else {
        node
    };
    let primitive_node = if has_inline_primitives(node) {
        node
    } else if let Some(id) = node.attribute("PrimID") {
        *shared_paths
            .primitives
            .get(id)
            .ok_or_else(|| format!("path references missing shared primitives {id}"))?
    } else {
        node
    };

    let vertices = parse_vertices(vertex_node)?;
    if vertices.is_empty() {
        return Err("path has no vertices".to_string());
    }

    if let Some(prim_list) = primitive_node
        .children()
        .find(|child| child.has_tag_name("PrimList"))
        .and_then(|child| child.text())
    {
        let trimmed = prim_list.trim();
        if trimmed.eq_ignore_ascii_case("LineClosed") {
            return Ok(line_path(&vertices, transform, true));
        }
        if trimmed.eq_ignore_ascii_case("LineOpen") {
            return Ok(line_path(&vertices, transform, false));
        }
    }

    let primitives = parse_primitives(primitive_node)?;
    if primitives.is_empty() {
        return Ok(line_path(&vertices, transform, false));
    }

    build_primitive_path(&vertices, &primitives, transform)
}

fn parse_vertices(node: Node<'_, '_>) -> Result<Vec<Vertex>, String> {
    let legacy = node
        .children()
        .filter(|child| child.has_tag_name("V"))
        .map(|child| {
            let x = parse_attr_f64(child, "vx").unwrap_or(0.0);
            let y = parse_attr_f64(child, "vy").unwrap_or(0.0);
            let outgoing =
                control_point(parse_attr_f64(child, "c0x"), parse_attr_f64(child, "c0y"));
            let incoming =
                control_point(parse_attr_f64(child, "c1x"), parse_attr_f64(child, "c1y"));
            Vertex {
                x,
                y,
                outgoing,
                incoming,
            }
        })
        .collect::<Vec<_>>();
    if !legacy.is_empty() {
        return Ok(legacy);
    }

    let compact = node
        .children()
        .find(|child| child.has_tag_name("VertList"))
        .and_then(|child| child.text())
        .unwrap_or("");
    let starts = compact
        .char_indices()
        .filter_map(|(index, ch)| (ch == 'V').then_some(index))
        .collect::<Vec<_>>();
    let mut vertices = Vec::with_capacity(starts.len());
    for (position, start) in starts.iter().copied().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(compact.len());
        // S marks a smooth node, not part of its last coordinate or handle.
        let segment = compact[start + 1..end].trim();
        let segment = segment.strip_suffix('S').unwrap_or(segment);
        let controls_start = segment.find('c').unwrap_or(segment.len());
        let coords = segment[..controls_start]
            .split_whitespace()
            .collect::<Vec<_>>();
        if coords.len() < 2 {
            return Err("invalid compact vertex list".to_string());
        }
        let x = coords[0]
            .parse::<f64>()
            .map_err(|_| "invalid compact vertex x coordinate".to_string())?;
        let y = coords[1]
            .parse::<f64>()
            .map_err(|_| "invalid compact vertex y coordinate".to_string())?;
        let controls = &segment[controls_start..];
        let outgoing = compact_control(controls, "c0x", "c0y");
        let incoming = compact_control(controls, "c1x", "c1y");
        vertices.push(Vertex {
            x,
            y,
            outgoing,
            incoming,
        });
    }
    Ok(vertices)
}

/// A coordinate that is exactly 0 is left out of the file, so one coordinate
/// alone is still a control point.
fn control_point(x: Option<f64>, y: Option<f64>) -> Option<(f64, f64)> {
    (x.is_some() || y.is_some()).then(|| (x.unwrap_or(0.0), y.unwrap_or(0.0)))
}

fn compact_control(segment: &str, x_key: &str, y_key: &str) -> Option<(f64, f64)> {
    match (
        compact_marker_value(segment, x_key),
        compact_marker_value(segment, y_key),
    ) {
        // The compact format writes `c0x1` alone for "no control point".
        (Some(1.0), None) => None,
        (x, y) => control_point(x, y),
    }
}

fn compact_marker_value(segment: &str, key: &str) -> Option<f64> {
    let start = segment.find(key)? + key.len();
    let rest = &segment[start..];
    let end = rest.find('c').unwrap_or(rest.len());
    rest[..end].trim().parse::<f64>().ok()
}

fn parse_primitives(node: Node<'_, '_>) -> Result<Vec<Primitive>, String> {
    let legacy = node
        .children()
        .filter(|child| child.has_tag_name("P"))
        .filter_map(|child| {
            let kind = match child.attribute("T").unwrap_or("L") {
                "B" => PrimitiveKind::Bezier,
                _ => PrimitiveKind::Line,
            };
            Some(Primitive {
                kind,
                from: child.attribute("p0")?.parse().ok()?,
                to: child.attribute("p1")?.parse().ok()?,
            })
        })
        .collect::<Vec<_>>();
    if !legacy.is_empty() {
        return Ok(legacy);
    }

    let compact = node
        .children()
        .find(|child| child.has_tag_name("PrimList"))
        .and_then(|child| child.text())
        .unwrap_or("")
        .trim();
    let mut primitives = Vec::new();
    let mut cursor = 0;
    let bytes = compact.as_bytes();
    while cursor < bytes.len() {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }
        let kind = match bytes[cursor] {
            b'B' => PrimitiveKind::Bezier,
            b'L' => PrimitiveKind::Line,
            _ => return Err("invalid compact primitive list".to_string()),
        };
        cursor += 1;
        let next = compact[cursor..]
            .find(['B', 'L'])
            .map(|offset| cursor + offset)
            .unwrap_or(bytes.len());
        let indices = compact[cursor..next].split_whitespace().collect::<Vec<_>>();
        if indices.len() != 2 {
            return Err("invalid compact primitive indices".to_string());
        }
        primitives.push(Primitive {
            kind,
            from: indices[0]
                .parse()
                .map_err(|_| "invalid primitive start index".to_string())?,
            to: indices[1]
                .parse()
                .map_err(|_| "invalid primitive end index".to_string())?,
        });
        cursor = next;
    }
    Ok(primitives)
}

fn line_path(vertices: &[Vertex], transform: Transform2D, closed: bool) -> VecPath {
    let mut subpath = SubPath::new();
    let first = transform.apply(&beambench_common::Point2D::new(
        vertices[0].x,
        vertices[0].y,
    ));
    subpath.commands.push(PathCommand::MoveTo {
        x: first.x,
        y: first.y,
    });
    for vertex in &vertices[1..] {
        let point = transform.apply(&beambench_common::Point2D::new(vertex.x, vertex.y));
        subpath.commands.push(PathCommand::LineTo {
            x: point.x,
            y: point.y,
        });
    }
    if closed {
        subpath.commands.push(PathCommand::Close);
        subpath.closed = true;
    }
    VecPath {
        subpaths: vec![subpath],
    }
}

fn build_primitive_path(
    vertices: &[Vertex],
    primitives: &[Primitive],
    transform: Transform2D,
) -> Result<VecPath, String> {
    let mut subpaths = Vec::new();
    let mut current = SubPath::new();
    let mut current_index = None;
    let mut start_index = None;

    for primitive in primitives {
        let from = *vertices
            .get(primitive.from)
            .ok_or_else(|| "primitive references a missing start vertex".to_string())?;
        let to = *vertices
            .get(primitive.to)
            .ok_or_else(|| "primitive references a missing end vertex".to_string())?;

        if current_index != Some(primitive.from) {
            if !current.commands.is_empty() {
                subpaths.push(current);
                current = SubPath::new();
            }
            let point = transformed_point(transform, from.x, from.y);
            current.commands.push(PathCommand::MoveTo {
                x: point.0,
                y: point.1,
            });
            start_index = Some(primitive.from);
        }

        let endpoint = transformed_point(transform, to.x, to.y);
        match primitive.kind {
            PrimitiveKind::Line => current.commands.push(PathCommand::LineTo {
                x: endpoint.0,
                y: endpoint.1,
            }),
            PrimitiveKind::Bezier => {
                let outgoing = from.outgoing.unwrap_or((from.x, from.y));
                let incoming = to.incoming.unwrap_or((to.x, to.y));
                let c1 = transformed_point(transform, outgoing.0, outgoing.1);
                let c2 = transformed_point(transform, incoming.0, incoming.1);
                current.commands.push(PathCommand::CubicTo {
                    c1x: c1.0,
                    c1y: c1.1,
                    c2x: c2.0,
                    c2y: c2.1,
                    x: endpoint.0,
                    y: endpoint.1,
                });
            }
        }
        current_index = Some(primitive.to);

        if start_index == Some(primitive.to) {
            current.commands.push(PathCommand::Close);
            current.closed = true;
            subpaths.push(current);
            current = SubPath::new();
            current_index = None;
            start_index = None;
        }
    }

    if !current.commands.is_empty() {
        subpaths.push(current);
    }
    Ok(VecPath { subpaths })
}

fn transformed_point(transform: Transform2D, x: f64, y: f64) -> (f64, f64) {
    let point = transform.apply(&beambench_common::Point2D::new(x, y));
    (point.x, point.y)
}

fn parse_xform(node: Node<'_, '_>) -> Transform2D {
    let values = node
        .children()
        .find(|child| child.has_tag_name("XForm"))
        .and_then(|child| child.text())
        .map(|text| {
            text.split_whitespace()
                .filter_map(|value| value.parse::<f64>().ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if values.len() == 6 {
        // Lbrn order: m11 m12 m21 m22 m31 m32.
        Transform2D {
            a: values[0],
            b: values[1],
            c: values[2],
            d: values[3],
            tx: values[4],
            ty: values[5],
        }
    } else {
        Transform2D::identity()
    }
}

fn child_value<'a>(node: Node<'a, 'a>, names: &[&str]) -> Option<&'a str> {
    node.children()
        .find(|child| {
            names
                .iter()
                .any(|name| child.tag_name().name().eq_ignore_ascii_case(name))
        })
        .and_then(|child| child.attribute("Value").or_else(|| child.text()))
}

fn child_bool(node: Node<'_, '_>, names: &[&str]) -> bool {
    child_value(node, names)
        .map(parse_lbrn_bool)
        .unwrap_or(false)
}

fn parse_lbrn_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on" | "-1"
    )
}

fn parse_attr_f64(node: Node<'_, '_>, name: &str) -> Option<f64> {
    node.attribute(name)?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn parse_attr_u32(node: Node<'_, '_>, name: &str) -> Option<u32> {
    node.attribute(name)?.parse::<u32>().ok()
}

fn parse_attr_i32(node: Node<'_, '_>, name: &str) -> Option<i32> {
    node.attribute(name)?.parse::<i32>().ok()
}

fn lbrn_layer_name(index: u32) -> String {
    match index {
        30 => "T1".to_string(),
        31 => "T2".to_string(),
        _ => format!("C{index:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layer::LaserTube;

    #[test]
    fn nested_cuts_preserve_order_settings_and_output_gates() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT CurrentPage="1">
          <CutSetting type="Scan"><index Value="1"/><suboutput Value="0"/>
            <SubLayer type="Cut"><speed Value="10"/><maxPower Value="38"/><numPasses Value="2"/><runBlower Value="0"/></SubLayer>
            <SubLayer type="Scan"><interval Value="0.2"/><suboutput Value="0"/></SubLayer>
            <SubLayer type="Unknown"/>
          </CutSetting>
          <Shape Type="Rect" CutIndex="1" W="3" H="2"/>
          <Shape Type="Group" SubType="Page"><Children/></Shape>
        </LBRN_PROJECT_ROOT>"#,
        );
        let doc = parse_lbrn_project(xml.as_bytes()).unwrap();
        let cuts = &doc.layers[0].entries;
        assert_eq!(cuts.len(), 3);
        assert_eq!(cuts[0].operation, OperationType::Fill);
        assert!(!cuts[0].output_enabled);
        assert_eq!(cuts[1].operation, OperationType::Line);
        assert!(cuts[1].output_enabled && !cuts[1].air_assist);
        assert_eq!(
            (cuts[1].speed_mm_min, cuts[1].power_percent, cuts[1].passes),
            (600., 38., 2)
        );
        assert_eq!(cuts[2].line_interval_mm, Some(0.2));
        assert!(!cuts[2].output_enabled);
        assert!(
            doc.warnings
                .iter()
                .any(|w| w.contains("unsupported_sublayer"))
        );
        let muted = xml.replace("<index", r#"<output Value="0"/><index"#);
        assert!(
            parse_lbrn_project(muted.as_bytes()).unwrap().layers[0]
                .entries
                .iter()
                .all(|cut| !cut.output_enabled)
        );
    }

    #[test]
    fn sublayer_variants_respect_parent_output_and_warn_once_for_active_galvo_values() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT>
          <CutSetting type="Cut"><index Value="1"/><doOutput Value="0"/><frequency Value="0"/>
            <SubLayer type=" Offset Fill "><pulseWidthNs Value="50"/></SubLayer>
            <SubLayer type="Line+Fill"><frequencyKHz Value="20"/></SubLayer>
          </CutSetting>
          <Shape Type="Rect" CutIndex="1" W="3" H="2"/>
        </LBRN_PROJECT_ROOT>"#,
        );
        let doc = parse_lbrn_project(xml.as_bytes()).unwrap();
        let cuts = &doc.layers[0].entries;
        assert_eq!(
            cuts.iter().map(|cut| cut.operation).collect::<Vec<_>>(),
            [
                OperationType::Line,
                OperationType::OffsetFill,
                OperationType::Fill,
                OperationType::Line
            ]
        );
        assert!(cuts.iter().all(|cut| !cut.output_enabled));
        assert_eq!(
            doc.warnings
                .iter()
                .filter(|w| w.contains("galvo_settings_not_imported"))
                .count(),
            1
        );
        let zeros = xml.replace("50", "0").replace("20", "0");
        assert!(
            !parse_lbrn_project(zeros.as_bytes())
                .unwrap()
                .warnings
                .iter()
                .any(|w| w.contains("galvo_settings_not_imported"))
        );
    }

    const PROJECT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<LBRN_PROJECT_ROOT AppVersion="1.6.03" FormatVersion="1" MaterialHeight="3" MirrorX="False" MirrorY="False">
  <CutSetting type="Cut"><index Value="1"/><name Value="C01"/><minPower Value="5"/><maxPower Value="20"/><speed Value="100"/><priority Value="1"/></CutSetting>
  <CutSetting_Img type="Image"><index Value="4"/><name Value="C04"/><maxPower Value="35"/><speed Value="50"/><priority Value="2"/><ditherMode Value="stucki"/></CutSetting_Img>
  <Shape Type="Group"><XForm>1 0 0 1 10 20</XForm><Children>
    <Shape Type="Rect" CutIndex="1" W="40" H="20" Cr="2"><XForm>1 0 0 1 30 40</XForm></Shape>
    <Shape Type="Path" CutIndex="1"><XForm>1 0 0 1 5 6</XForm><VertList>V0 0c0x1c1x1V10 0c0x1c1x1V10 10c0x1c1x1</VertList><PrimList>LineClosed</PrimList></Shape>
  </Children></Shape>
  <Shape Type="Text" CutIndex="1" Font="Arial,-1,100,5,75,1,0,0,0,0" Str="Beam Bench" H="12" LS="1" LnS="2" Ah="1" Av="1" Weld="1"><XForm>1 0 0 1 80 90</XForm></Shape>
  <Notes ShowOnLoad="0" Notes="Fixture notes"/>
</LBRN_PROJECT_ROOT>"#;

    fn project_xml(template: &str) -> String {
        template.replace("LBRN_PROJECT_ROOT", LBRN_PROJECT_ROOT)
    }

    #[test]
    fn parses_lbrn2_layers_shapes_and_settings() {
        let project = project_xml(PROJECT);
        let parsed = parse_lbrn_project(project.as_bytes()).unwrap();
        assert_eq!(parsed.app_version, "1.6.03");
        assert_eq!(parsed.format_version, "1");
        assert_eq!(parsed.material_height_mm, Some(3.0));
        assert!(!parsed.mirror_x);
        assert!(!parsed.mirror_y);
        assert_eq!(parsed.notes, "Fixture notes");
        assert_eq!(parsed.layers.len(), 2);
        assert_eq!(parsed.layers[0].entries[0].speed_mm_min, 6000.0);
        assert_eq!(parsed.layers[0].entries[0].power_min_percent, 5.0);
        assert_eq!(parsed.layers[1].entries[0].operation, OperationType::Image);
        assert_eq!(parsed.shapes.len(), 2);
        let LbrnShape::Group { children } = &parsed.shapes[0] else {
            panic!("expected group")
        };
        assert_eq!(children.len(), 2);
        let LbrnShape::Rectangle { transform, .. } = &children[0] else {
            panic!("expected rectangle")
        };
        assert_eq!(transform.tx, 40.0);
        assert_eq!(transform.ty, 60.0);
    }

    fn cut_layer_entries(cut_setting: &str) -> Vec<LbrnCutEntry> {
        let xml = project_xml(&format!(
            r#"<LBRN_PROJECT_ROOT AppVersion="1.6.00" FormatVersion="1">{cut_setting}<Shape Type="Rect" CutIndex="1" W="2" H="2"/></LBRN_PROJECT_ROOT>"#
        ));
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        parsed.layers.into_iter().next().unwrap().entries
    }

    #[test]
    fn a_switched_off_layer_imports_switched_off() {
        for (setting, expected) in [
            (r#"<doOutput Value="0"/>"#, false),
            (r#"<doOutput Value="1"/>"#, true),
            ("", true),
        ] {
            let entries = cut_layer_entries(&format!(
                r#"<CutSetting type="Cut"><index Value="1"/>{setting}</CutSetting>"#
            ));
            assert_eq!(entries[0].output_enabled, expected, "{setting}");
        }
    }

    #[test]
    fn a_layer_keeps_its_air_assist_and_is_on_when_unsaid() {
        for (setting, expected) in [
            (r#"<runBlower Value="1"/>"#, true),
            (r#"<runBlower Value="0"/>"#, false),
            ("", true),
        ] {
            let entries = cut_layer_entries(&format!(
                r#"<CutSetting type="Cut"><index Value="1"/>{setting}</CutSetting>"#
            ));
            assert_eq!(entries[0].air_assist, expected, "{setting}");
        }
    }

    #[test]
    fn a_layer_keeps_the_tube_it_was_made_for() {
        let both = LaserTubeSettings {
            tube: LaserTube::Both,
            second: Some(SecondTubePower {
                power_percent: 30.0,
                power_min_percent: 12.0,
            }),
        };
        let second = LaserTubeSettings {
            tube: LaserTube::Second,
            second: None,
        };
        for (switches, powers, tube) in [
            ("", (60.0, 10.0), None),
            (r#"<enableLaser2 Value="0"/>"#, (60.0, 10.0), None),
            (r#"<enableLaser2 Value="1"/>"#, (60.0, 10.0), Some(both)),
            (
                r#"<enableLaser1 Value="1"/><enableLaser2 Value="1"/>"#,
                (60.0, 10.0),
                Some(both),
            ),
            (
                r#"<enableLaser1 Value="0"/><enableLaser2 Value="1"/>"#,
                (30.0, 12.0),
                Some(second),
            ),
            // Both off: the layer burns nothing.
            (r#"<enableLaser1 Value="0"/>"#, (0.0, 0.0), None),
        ] {
            let entries = cut_layer_entries(&format!(
                r#"<CutSetting type="Cut"><index Value="1"/><minPower Value="10"/><maxPower Value="60"/><minPower2 Value="12"/><maxPower2 Value="30"/>{switches}</CutSetting>"#
            ));
            assert_eq!(
                (entries[0].power_percent, entries[0].power_min_percent),
                powers,
                "{switches}"
            );
            assert_eq!(entries[0].laser_tube, tube, "{switches}");
        }
        // A first tube at no power burns nothing, so only the second counts.
        let entries = cut_layer_entries(
            r#"<CutSetting type="Cut"><index Value="1"/><maxPower Value="0"/><maxPower2 Value="30"/><enableLaser2 Value="1"/></CutSetting>"#,
        );
        assert_eq!(entries[0].power_percent, 30.0);
        assert_eq!(entries[0].laser_tube, Some(second));
    }

    #[test]
    fn a_layer_without_a_power_gets_the_format_default() {
        let entries =
            cut_layer_entries(r#"<CutSetting type="Cut"><index Value="1"/></CutSetting>"#);
        assert_eq!(entries[0].power_percent, 20.0);
    }

    #[test]
    fn a_fill_and_cut_layer_keeps_its_cut() {
        let entries = cut_layer_entries(
            r#"<CutSetting type="Scan+Cut"><index Value="1"/><maxPower Value="35"/><doOutput Value="0"/></CutSetting>"#,
        );
        let operations: Vec<_> = entries.iter().map(|entry| entry.operation).collect();
        assert_eq!(operations, [OperationType::Fill, OperationType::Line]);
        assert!(entries.iter().all(|entry| entry.power_percent == 35.0));
        assert!(entries.iter().all(|entry| !entry.output_enabled));
    }

    #[test]
    fn parses_root_mirrors_and_inherits_group_cut_index() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT AppVersion="1.6.03" FormatVersion="1" MirrorX="True" MirrorY="False">
          <CutSetting type="Cut"><index Value="1"/><name Value="C01"/></CutSetting>
          <CutSetting type="Tool"><index Value="31"/><name Value="T2"/></CutSetting>
          <Shape Type="Group" CutIndex="31"><XForm>1 0 0 1 10 20</XForm><Children>
            <Shape Type="Rect" W="20" H="10"><XForm>1 0 0 1 5 6</XForm></Shape>
            <Shape Type="Group"><XForm>1 0 0 1 1 2</XForm><Children>
              <Shape Type="Ellipse" Rx="3" Ry="4"><XForm>1 0 0 1 7 8</XForm></Shape>
              <Shape Type="Rect" CutIndex="1" W="2" H="2"><XForm>1 0 0 1 9 10</XForm></Shape>
            </Children></Shape>
          </Children></Shape>
        </LBRN_PROJECT_ROOT>"#,
        );

        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        assert!(parsed.mirror_x);
        assert!(!parsed.mirror_y);

        let LbrnShape::Group { children } = &parsed.shapes[0] else {
            panic!("expected outer group")
        };
        let LbrnShape::Rectangle { layer_index, .. } = &children[0] else {
            panic!("expected inherited rectangle")
        };
        assert_eq!(*layer_index, 31);

        let LbrnShape::Group { children } = &children[1] else {
            panic!("expected nested group")
        };
        let LbrnShape::Ellipse { layer_index, .. } = &children[0] else {
            panic!("expected inherited ellipse")
        };
        assert_eq!(*layer_index, 31);
        let LbrnShape::Rectangle { layer_index, .. } = &children[1] else {
            panic!("expected explicit rectangle")
        };
        assert_eq!(*layer_index, 1);
    }

    #[test]
    fn parses_legacy_vertices_and_bezier_primitives() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT AppVersion="1.6.03" FormatVersion="0">
          <CutSetting type="Cut"><index Value="0"/><name Value="C00"/></CutSetting>
          <Shape Type="Path" CutIndex="0"><XForm>1 0 0 1 2 3</XForm>
            <V vx="0" vy="0" c0x="2" c0y="0"/>
            <V vx="10" vy="10" c1x="8" c1y="10"/>
            <P T="B" p0="0" p1="1"/>
          </Shape>
        </LBRN_PROJECT_ROOT>"#,
        );
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        let LbrnShape::Path { path, .. } = &parsed.shapes[0] else {
            panic!("expected path")
        };
        assert_eq!(
            path.subpaths[0].commands[1],
            PathCommand::CubicTo {
                c1x: 4.0,
                c1y: 3.0,
                c2x: 10.0,
                c2y: 13.0,
                x: 12.0,
                y: 13.0,
            }
        );
    }

    #[test]
    fn native_smooth_circle_matches_legacy_geometry() {
        let legacy =
            parse_lbrn_project(include_bytes!("../tests/fixtures/lbrn/smooth-circle.lbrn"))
                .unwrap();
        let compact =
            parse_lbrn_project(include_bytes!("../tests/fixtures/lbrn/smooth-circle.lbrn2"))
                .unwrap();
        assert!(legacy.warnings.is_empty());
        assert!(compact.warnings.is_empty());
        assert_eq!(compact.shapes, legacy.shapes);
        let LbrnShape::Path { path, .. } = &compact.shapes[0] else {
            panic!("expected circle path")
        };
        assert_eq!(path.subpaths.len(), 1);
        assert!(path.subpaths[0].closed);
        assert_eq!(path.subpaths[0].commands.len(), 6);
        for command in &path.subpaths[0].commands[1..5] {
            let PathCommand::CubicTo { c2x, c2y, x, y, .. } = command else {
                panic!("expected cubic arc")
            };
            assert_ne!((c2x, c2y), (x, y), "incoming handle was lost");
        }
    }

    #[test]
    fn smooth_marker_preserves_compact_vertex_numbers() {
        for compact in [
            "V1 2c0x3c0y4c1x5c1y6",
            "V1 2c0x3c0y4",
            "V1 2c1x5c1y6",
            "V1 2",
            "V1 2c0x1c1x1",
            "V-1.5 2.5c0x-3.25e-2c0y4E+2c1x5e-3c1y-6.125E-2",
        ] {
            let parse = |suffix: &str| {
                let xml = project_xml(&format!(
                    "<LBRN_PROJECT_ROOT><Shape Type=\"Path\"><VertList>{compact}{suffix}</VertList></Shape></LBRN_PROJECT_ROOT>"
                ));
                let doc = roxmltree::Document::parse(&xml).unwrap();
                parse_vertices(doc.root_element().first_element_child().unwrap()).unwrap()
            };
            for suffix in ["S", "S\n  "] {
                assert_eq!(parse(suffix), parse(""), "{compact}{suffix}");
            }
        }
    }

    #[test]
    fn smooth_markers_preserve_shared_transformed_curves() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT FormatVersion="1">
              <Shape Type="Group"><XForm>0 2 -3 0 40 50</XForm><Children>
                <Shape Type="Path" VertID="7" PrimID="9"><XForm>1 0 0 1 -5 6</XForm></Shape>
              </Children></Shape>
              <Shape Type="Path" VertID="7" PrimID="9">
                <VertList>V0 0c0x0c0y5c1x0c1y-5SV10 0c0x10c0y-5c1x10c1y5S</VertList>
                <PrimList>B0 1B1 0</PrimList>
              </Shape>
            </LBRN_PROJECT_ROOT>"#,
        );
        let marked = parse_lbrn_project(xml.as_bytes()).unwrap();
        let unmarked =
            parse_lbrn_project(xml.replace("-5S", "-5").replace("5S", "5").as_bytes()).unwrap();
        assert!(marked.warnings.is_empty());
        assert_eq!(marked.shapes.len(), 2);
        assert_eq!(marked.shapes, unmarked.shapes);
    }

    #[test]
    fn a_control_coordinate_left_out_because_it_is_zero_keeps_the_curve() {
        let parse = |shape: &str| {
            let xml = project_xml(&format!(
                "<LBRN_PROJECT_ROOT><Shape Type=\"Path\">{shape}</Shape></LBRN_PROJECT_ROOT>"
            ));
            parse_lbrn_project(xml.as_bytes()).unwrap().shapes
        };
        let compact = |vertices: &str| {
            parse(&format!(
                "<VertList>{vertices}</VertList><PrimList>B0 1B1 0</PrimList>"
            ))
        };
        // Two curves through x = 0, then two through y = 0.
        assert_eq!(
            compact("V0 0c0y5c1y-5SV10 0c0x10c0y-5c1x10c1y5S"),
            compact("V0 0c0x0c0y5c1x0c1y-5SV10 0c0x10c0y-5c1x10c1y5S"),
        );
        assert_eq!(
            compact("V0 0c0x5c1x-5V0 10c0x-5c0y10c1x5c1y10"),
            compact("V0 0c0x5c0y0c1x-5c1y0V0 10c0x-5c0y10c1x5c1y10"),
        );
        let legacy = |first: &str| {
            parse(&format!(
                "<V vx=\"0\" vy=\"0\" {first}/><V vx=\"10\" vy=\"0\" c0x=\"10\" c0y=\"-5\" c1x=\"10\" c1y=\"5\"/><P T=\"B\" p0=\"0\" p1=\"1\"/><P T=\"B\" p0=\"1\" p1=\"0\"/>"
            ))
        };
        assert_eq!(
            legacy("c0y=\"5\" c1y=\"-5\""),
            legacy("c0x=\"0\" c0y=\"5\" c1x=\"0\" c1y=\"-5\""),
        );
        // The compact marker for "no control point" stays a straight handle.
        assert_eq!(compact("V3 4c0x1c1x1V10 0c0x1c1x1"), compact("V3 4V10 0"),);
    }

    #[test]
    fn imports_only_the_page_a_project_was_saved_on() {
        let project = |current: &str, second: &str| {
            let xml = project_xml(&format!(
                r#"<LBRN_PROJECT_ROOT Page0Name="Lid" {current}>
                  <Shape Type="Rect" CutIndex="0" W="10" H="10"><XForm>1 0 0 1 1 2</XForm></Shape>
                  <Shape Type="Group" SubType="Page" Name="Base"><XForm>1 0 0 1 100 0</XForm><Children>{second}</Children></Shape>
                  <Shape Type="Group" SubType="Page"/>
                </LBRN_PROJECT_ROOT>"#
            ));
            parse_lbrn_project(xml.as_bytes()).unwrap()
        };
        let ellipse = r#"<Shape Type="Ellipse" CutIndex="0" Rx="5" Ry="6"><XForm>1 0 0 1 10 20</XForm></Shape>"#;

        for current in [
            "",
            r#"CurrentPage="0""#,
            r#"CurrentPage="2""#,
            r#"CurrentPage="9""#,
        ] {
            let parsed = project(current, ellipse);
            assert!(
                matches!(parsed.shapes[..], [LbrnShape::Rectangle { .. }]),
                "{current}"
            );
            assert_eq!(
                parsed.warnings,
                [
                    "[project_pages_not_imported] This project has 3 pages. Only the page \"Lid\" was imported."
                ]
            );
        }

        // Nothing on the saved page can be imported.
        let parsed = project(r#"CurrentPage="1""#, r#"<Shape Type="FutureShape"/>"#);
        assert!(matches!(parsed.shapes[..], [LbrnShape::Rectangle { .. }]));
        assert!(
            parsed.warnings[0].contains("\"Lid\""),
            "{:?}",
            parsed.warnings
        );

        let parsed = project(r#"CurrentPage="1""#, ellipse);
        let [LbrnShape::Ellipse { transform, .. }] = &parsed.shapes[..] else {
            panic!("expected the second page's ellipse")
        };
        assert_eq!((transform.tx, transform.ty), (110.0, 20.0));
        assert!(parsed.warnings[0].contains("\"Base\""));

        // An ordinary group is not a page.
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT><Shape Type="Group" Name="Base"><Children>
              <Shape Type="Rect" W="10" H="10"/><Shape Type="Rect" W="5" H="5"/>
            </Children></Shape></LBRN_PROJECT_ROOT>"#,
        );
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        assert!(matches!(parsed.shapes[..], [LbrnShape::Group { .. }]));
        assert!(parsed.warnings.is_empty());
    }

    #[test]
    fn skips_unknown_shapes_but_keeps_supported_artwork() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT AppVersion="2.0" FormatVersion="2">
          <CutSetting type="Cut"><index Value="0"/></CutSetting>
          <Shape Type="FutureShape" CutIndex="0"/>
          <Shape Type="Ellipse" CutIndex="0" Rx="5" Ry="6"><XForm>1 0 0 1 10 20</XForm></Shape>
        </LBRN_PROJECT_ROOT>"#,
        );
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        assert_eq!(parsed.shapes.len(), 1);
        assert_eq!(parsed.warnings.len(), 1);
    }

    #[test]
    fn resolves_reused_path_geometry_by_lbrn_ids() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT AppVersion="1.6.03" FormatVersion="1">
          <CutSetting type="Cut"><index Value="0"/><name Value="C00"/></CutSetting>
          <Shape Type="Path" CutIndex="0" VertID="7" PrimID="9">
            <XForm>1 0 0 1 0 0</XForm>
            <VertList>V0 0c0x1c1x1V10 0c0x1c1x1V10 10c0x1c1x1</VertList>
            <PrimList>LineClosed</PrimList>
          </Shape>
          <Shape Type="Path" CutIndex="0" VertID="7" PrimID="9">
            <XForm>1 0 0 1 12 34</XForm>
          </Shape>
        </LBRN_PROJECT_ROOT>"#,
        );
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        assert_eq!(parsed.shapes.len(), 2);
        assert!(parsed.warnings.is_empty());
        let LbrnShape::Path { path, .. } = &parsed.shapes[1] else {
            panic!("expected reused path")
        };
        assert_eq!(
            path.subpaths[0].commands[0],
            PathCommand::MoveTo { x: 12.0, y: 34.0 }
        );
    }

    #[test]
    fn preserves_curves_when_new_vertices_reuse_a_primitive_list() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT FormatVersion="1">
          <Shape Type="Path" VertID="1" PrimID="9">
            <VertList>V0 0c0x0c0y5c1x0c1y-5V10 0c0x10c0y-5c1x10c1y5</VertList>
            <PrimList>B0 1B1 0</PrimList>
          </Shape>
          <Shape Type="Group"><XForm>1 0 0 1 30 40</XForm><Children>
            <Shape Type="Path" VertID="2" PrimID="9">
              <XForm>0 1 -1 0 2 3</XForm>
              <VertList>V0 0c0x0c0y10c1x0c1y-10V20 0c0x20c0y-10c1x20c1y10</VertList>
            </Shape>
          </Children></Shape>
        </LBRN_PROJECT_ROOT>"#,
        );
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        assert!(parsed.warnings.is_empty());
        let LbrnShape::Path { path, .. } = &parsed.shapes[1] else {
            panic!("expected transformed leaf")
        };
        assert_eq!(
            path.subpaths,
            vec![SubPath {
                commands: vec![
                    PathCommand::MoveTo { x: 32.0, y: 43.0 },
                    PathCommand::CubicTo {
                        c1x: 22.0,
                        c1y: 43.0,
                        c2x: 22.0,
                        c2y: 63.0,
                        x: 32.0,
                        y: 63.0,
                    },
                    PathCommand::CubicTo {
                        c1x: 42.0,
                        c1y: 63.0,
                        c2x: 42.0,
                        c2y: 43.0,
                        x: 32.0,
                        y: 43.0,
                    },
                    PathCommand::Close,
                ],
                closed: true,
            }]
        );
    }

    #[test]
    fn resolves_vertex_and_primitive_ids_independently_in_any_order() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT FormatVersion="1">
          <Shape Type="Path" VertID="1" PrimID="2"/>
          <Shape Type="Path" VertID="1" PrimID="1">
            <VertList>V0 0V10 0V10 10</VertList><PrimList>LineClosed</PrimList>
          </Shape>
          <Shape Type="Path" VertID="1" PrimID="2">
            <PrimList>L0 2</PrimList>
          </Shape>
        </LBRN_PROJECT_ROOT>"#,
        );
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        assert_eq!(parsed.shapes.len(), 3);
        for index in [0, 2] {
            let LbrnShape::Path { path, .. } = &parsed.shapes[index] else {
                panic!("expected diagonal")
            };
            assert_eq!(
                path.subpaths[0].commands,
                vec![
                    PathCommand::MoveTo { x: 0.0, y: 0.0 },
                    PathCommand::LineTo { x: 10.0, y: 10.0 },
                ]
            );
            assert!(!path.subpaths[0].closed);
        }
    }

    #[test]
    fn preserves_shared_line_open_and_closed_primitives() {
        for (primitive_list, closed) in [("LineClosed", true), ("LineOpen", false)] {
            let xml = project_xml(&format!(
                r#"<LBRN_PROJECT_ROOT FormatVersion="1">
                  <Shape Type="Path" VertID="1" PrimID="9">
                    <VertList>V0 0V10 0V10 10</VertList><PrimList>{primitive_list}</PrimList>
                  </Shape>
                  <Shape Type="Path" VertID="2" PrimID="9">
                    <VertList>V20 0V40 0V40 20</VertList>
                  </Shape>
                </LBRN_PROJECT_ROOT>"#,
            ));
            let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
            assert!(parsed.warnings.is_empty());
            let LbrnShape::Path { path, .. } = &parsed.shapes[1] else {
                panic!("expected reused line primitives")
            };
            assert_eq!(path.subpaths[0].closed, closed, "{primitive_list}");
            assert_eq!(
                path.subpaths[0].commands[2],
                PathCommand::LineTo { x: 40.0, y: 20.0 }
            );
        }
    }

    #[test]
    fn warns_on_missing_shared_geometry_instead_of_importing_straight_lines() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT FormatVersion="1">
              <Shape Type="Ellipse" Rx="5" Ry="5"/>
              <Shape Type="Path" VertID="7" PrimID="99">
                <VertList>V0 0V10 10</VertList>
              </Shape>
              <Shape Type="Path" VertID="99" PrimID="7">
                <PrimList>LineClosed</PrimList>
              </Shape>
            </LBRN_PROJECT_ROOT>"#,
        );
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        assert_eq!(parsed.shapes.len(), 1);
        assert_eq!(parsed.warnings.len(), 2);
        assert!(parsed.warnings[0].contains("99"));
        assert!(parsed.warnings[1].contains("99"));
    }

    #[test]
    fn bitmap_power_scale_is_normalized_and_defaults_to_full_power() {
        for version in [0, 1] {
            for (attribute, expected) in [
                ("", 1.0),
                (r#"PowerScale="0""#, 0.0),
                (r#"PowerScale="68""#, 0.68),
                (r#"PowerScale="100""#, 1.0),
                (r#"PowerScale="-10""#, 0.0),
                (r#"PowerScale="120""#, 1.0),
            ] {
                let xml = project_xml(&format!(
                    r#"<LBRN_PROJECT_ROOT FormatVersion="{version}">
                      <Shape Type="Bitmap" {attribute} Data="AQID" W="10" H="10"/>
                    </LBRN_PROJECT_ROOT>"#
                ));
                let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
                let LbrnShape::Bitmap { power_scale, .. } = &parsed.shapes[0] else {
                    panic!("expected bitmap")
                };
                assert_eq!(*power_scale, expected, "{attribute}, version {version}");
            }
        }
    }

    #[test]
    fn resolves_reused_bitmap_data_by_source_identity() {
        let xml = project_xml(
            r#"<LBRN_PROJECT_ROOT AppVersion="1.6.03" FormatVersion="1">
          <CutSetting_Img type="Image"><index Value="0"/><name Value="C00"/></CutSetting_Img>
          <Shape Type="Bitmap" CutIndex="0" File="art.png" SourceHash="7" Data="AQID" W="10" H="20">
            <XForm>1 0 0 1 0 0</XForm>
          </Shape>
          <Shape Type="Bitmap" CutIndex="0" File="art.png" SourceHash="7" PowerScale="24" W="10" H="20">
            <XForm>1 0 0 1 30 40</XForm>
          </Shape>
        </LBRN_PROJECT_ROOT>"#,
        );
        let parsed = parse_lbrn_project(xml.as_bytes()).unwrap();
        assert_eq!(parsed.shapes.len(), 2);
        assert!(parsed.warnings.is_empty());
        let LbrnShape::Bitmap {
            data,
            transform,
            power_scale,
            ..
        } = &parsed.shapes[1]
        else {
            panic!("expected reused bitmap")
        };
        assert_eq!(data, &[1, 2, 3]);
        assert_eq!(transform.tx, 30.0);
        assert_eq!(transform.ty, 40.0);
        assert_eq!(*power_scale, 0.24);
    }
}
