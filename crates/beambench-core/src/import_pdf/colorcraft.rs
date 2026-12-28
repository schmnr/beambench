//! ColorCraft v1 keeps the names of the sheets and placement lines in
//! design.json. Only the visible PDF page supplies drawing geometry.

use super::{PdfArtwork, PdfPaintMode};
use lopdf::Document;
use serde::Deserialize;

#[derive(Deserialize)]
struct Design {
    app: String,
    version: u32,
    page: Page,
}

#[derive(Deserialize)]
struct Page {
    layers: Vec<Layer>,
}

#[derive(Deserialize)]
struct Layer {
    name: String,
    color: String,
    kind: String,
}

pub(super) fn labels(
    doc: &Document,
    artwork: &PdfArtwork,
    remaining: usize,
) -> Option<Vec<Option<String>>> {
    let catalog = doc.catalog().ok()?;
    if catalog.has(b"OCProperties")
        || artwork.hidden_layers != 0
        || artwork.layer_names.iter().any(Option::is_some)
        || !artwork.images.is_empty()
        || artwork.paths.len() > 256
    {
        return None;
    }
    let names = doc.get_dict_in_dict(catalog, b"Names").ok()?;
    let files = doc.get_dict_in_dict(names, b"EmbeddedFiles").ok()?;
    let entries = files.get(b"Names").ok()?.as_array().ok()?;
    if entries.len() > 32 || !entries.len().is_multiple_of(2) {
        return None;
    }
    let mut matching = entries
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|pair| pair[0].as_str().is_ok_and(|s| s == b"design.json"));
    let file = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    let spec = doc.dereference(&file[1]).ok()?.1.as_dict().ok()?;
    let ef = doc.get_dict_in_dict(spec, b"EF").ok()?;
    let stream = doc
        .dereference(ef.get(b"F").ok()?)
        .ok()?
        .1
        .as_stream()
        .ok()?;
    let limit = remaining.min(512 * 1024);
    if stream.content.len() > limit
        || !stream.dict.has_type(b"EmbeddedFile")
        || stream.dict.get(b"ColorCraft").ok()?.as_name().ok()? != b"design"
        || stream.dict.get(b"Subtype").ok()?.as_name().ok()? != b"application/json"
        || stream.dict.has(b"DecodeParms")
        || (stream.dict.has(b"Filter")
            && stream.dict.get(b"Filter").ok()?.as_name().ok()? != b"FlateDecode")
    {
        return None;
    }
    let bytes = stream.get_plain_content_with_limit(limit).ok()?;
    let data: Design = serde_json::from_slice(&bytes).ok()?;
    if data.app != "colorcraft" || data.version != 1 {
        return None;
    }
    let layers = data.page.layers;
    if layers.len() != artwork.paths.len() {
        return None;
    }

    // A resaved PDF can carry outdated metadata. Match the complete paint
    // sequence or leave the normal PDF color routing untouched.
    let mut result = Vec::with_capacity(layers.len());
    let mut seen = std::collections::HashMap::new();
    let sheets: std::collections::HashSet<_> = layers
        .iter()
        .filter(|layer| layer.kind == "cut")
        .map(|layer| layer.name.trim())
        .collect();
    for (layer, path) in layers.iter().zip(&artwork.paths) {
        let kind = layer.kind.as_str();
        let color = match (kind, path.paint_mode) {
            ("score", PdfPaintMode::Stroke) => path.stroke_color?,
            ("cut" | "art", PdfPaintMode::Fill) => path.fill_color?,
            ("art", PdfPaintMode::FillStroke) if path.fill_color == path.stroke_color => {
                path.fill_color?
            }
            _ => return None,
        };
        if !layer
            .color
            .eq_ignore_ascii_case(&format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b))
        {
            return None;
        }
        let name = layer.name.trim();
        if name.is_empty() || name.chars().count() > 200 || name.chars().any(char::is_control) {
            return None;
        }
        // Multiple parts can share a sheet, and large designs can share
        // one guide color. A color cannot describe two different layers.
        let identity = (kind, name);
        if seen
            .insert((color.r, color.g, color.b), identity)
            .is_some_and(|old| old != identity)
        {
            return None;
        }
        // Put the localized guide label first so a narrow tab still
        // distinguishes it from the sheet it belongs to.
        let name = if kind == "score"
            && let Some((prefix, guide)) = name.strip_suffix(')').and_then(|s| s.rsplit_once(" ("))
            && sheets.contains(prefix.trim())
            && !guide.trim().is_empty()
        {
            format!("{} · {}", guide.trim(), prefix.trim())
        } else {
            name.to_owned()
        };
        result.push(Some(name));
    }
    Some(result)
}
