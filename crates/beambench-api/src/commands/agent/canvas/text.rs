//! Shape canvas labels and live text. Rulers and missing fonts always work
//! with the same Liberation Sans fallback shipped for project geometry.
use fontdb::{Database, Family, Query, Style, Weight};
use rustybuzz::{Face, UnicodeBuffer, ttf_parser::OutlineBuilder};
use std::sync::OnceLock;
use tiny_skia::{Path, PathBuilder};

pub(super) const FALLBACK: &[u8] =
    include_bytes!("../../../../../fonts/LiberationSans-Regular.ttf");

#[derive(serde::Deserialize)]
pub(super) struct Label {
    value: String,
    font: String,
    x: f32,
    y: f32,
    align: String,
    baseline: String,
}

struct Outline {
    builder: PathBuilder,
    x: f32,
    y: f32,
    scale: f32,
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder
            .move_to(self.x + x * self.scale, self.y - y * self.scale);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.builder
            .line_to(self.x + x * self.scale, self.y - y * self.scale);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.builder.quad_to(
            self.x + a * self.scale,
            self.y - b * self.scale,
            self.x + x * self.scale,
            self.y - y * self.scale,
        );
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.builder.cubic_to(
            self.x + a * self.scale,
            self.y - b * self.scale,
            self.x + c * self.scale,
            self.y - d * self.scale,
            self.x + x * self.scale,
            self.y - y * self.scale,
        );
    }
    fn close(&mut self) {
        self.builder.close();
    }
}

fn with_font<T>(font: &str, f: impl Fn(&Face<'_>, f32) -> T) -> T {
    let (spec, family) = font.split_once("px").unwrap_or(("10", ""));
    let size = spec
        .split_whitespace()
        .next_back()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10.);
    let name = family
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(['"', '\'']);
    if !matches!(name, "" | "Geist Variable" | "sans-serif" | "system-ui") {
        static DB: OnceLock<Database> = OnceLock::new();
        let db = DB.get_or_init(|| {
            let mut fonts = Database::new();
            fonts.load_system_fonts();
            fonts
        });
        let query = Query {
            families: &[Family::Name(name)],
            weight: if spec.contains("bold") {
                Weight::BOLD
            } else {
                Weight::NORMAL
            },
            style: if spec.contains("italic") {
                Style::Italic
            } else {
                Style::Normal
            },
            ..Default::default()
        };
        if let Some(id) = db.query(&query)
            && let Some(Some(out)) = db.with_face_data(id, |data, index| {
                Face::from_slice(data, index).map(|face| f(&face, size))
            })
        {
            return out;
        }
    }
    f(
        &Face::from_slice(FALLBACK, 0).expect("bundled Liberation Sans"),
        size,
    )
}

fn shape(face: &Face<'_>, value: &str) -> rustybuzz::GlyphBuffer {
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(value);
    rustybuzz::shape(face, &[], buffer)
}
fn advance(glyphs: &rustybuzz::GlyphBuffer, scale: f32) -> f32 {
    glyphs
        .glyph_positions()
        .iter()
        .map(|p| p.x_advance as f32 * scale)
        .sum()
}
pub(super) fn width(font: String, value: String) -> f32 {
    with_font(&font, |face, size| {
        advance(&shape(face, &value), size / face.units_per_em() as f32)
    })
}
impl Label {
    pub(super) fn path(&self) -> Option<Path> {
        with_font(&self.font, |face, size| {
            let glyphs = shape(face, &self.value);
            let scale = size / face.units_per_em() as f32;
            let width = advance(&glyphs, scale);
            let mut x = self.x
                - match self.align.as_str() {
                    "center" => width / 2.,
                    "right" | "end" => width,
                    _ => 0.,
                };
            let ascent = face.ascender() as f32 * scale;
            let descent = face.descender() as f32 * scale;
            let y = self.y
                + match self.baseline.as_str() {
                    "top" => ascent,
                    "bottom" => descent,
                    "middle" => (ascent + descent) / 2.,
                    _ => 0.,
                };
            let mut pen = Outline {
                builder: PathBuilder::new(),
                x,
                y,
                scale,
            };
            for (glyph, pos) in glyphs.glyph_infos().iter().zip(glyphs.glyph_positions()) {
                pen.x = x + pos.x_offset as f32 * scale;
                pen.y = y - pos.y_offset as f32 * scale;
                face.outline_glyph(
                    glyph
                        .glyph_id
                        .try_into()
                        .ok()
                        .map(rustybuzz::ttf_parser::GlyphId)?,
                    &mut pen,
                );
                x += pos.x_advance as f32 * scale;
            }
            pen.builder.finish()
        })
    }
}
