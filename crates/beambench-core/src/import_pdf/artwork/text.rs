//! PDF text objects, converted to filled outlines from embedded fonts.

use super::fonts::{self, FontError};
use super::*;
use lopdf::Dictionary;

/// Text settings that are part of the graphics state: they persist between
/// text objects and are saved and restored with it.
#[derive(Clone, Copy)]
pub(super) struct TextState<'a> {
    /// The chosen font, if the name was found in the resources.
    font: Option<&'a Dictionary>,
    size: f64,
    character_spacing: f64,
    word_spacing: f64,
    /// Horizontal scaling as a factor, not a percentage.
    scale: f64,
    leading: f64,
    rise: f64,
    render_mode: u8,
}

impl Default for TextState<'_> {
    fn default() -> Self {
        Self {
            font: None,
            size: 0.0,
            character_spacing: 0.0,
            word_spacing: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            render_mode: 0,
        }
    }
}

/// The matrices that exist only between `BT` and `ET`.
pub(super) struct TextObject {
    matrix: Transform2D,
    line: Transform2D,
    /// False after invisible text in a font whose widths are unknown, until
    /// the position is set again.
    position_known: bool,
    /// Outlines drawn so far, one path for each paint. They join the artwork
    /// when the text object or its layer ends, so a line set letter by letter
    /// is one shape.
    painted: Vec<PdfPaintedPath>,
    /// Where the paths that later glyphs may join begin.
    joinable: usize,
}

/// Where converted text goes, and what it is charged against.
pub(super) struct Sink<'s> {
    pub shared: &'s mut Shared,
    pub budget: &'s mut Budget,
    pub output: &'s mut PdfArtwork,
}

enum Item<'o> {
    Text(&'o [u8]),
    /// A position adjustment in thousandths of the font size.
    Adjust(f64),
}

fn within_limit(transform: Transform2D) -> Result<Transform2D, String> {
    let t = transform;
    if [t.a, t.b, t.c, t.d, t.tx, t.ty]
        .iter()
        .any(|v| !v.is_finite() || v.abs() > 10_000_000.0)
    {
        return Err("PDF text position exceeds coordinate limit".into());
    }
    Ok(transform)
}

impl TextObject {
    fn new() -> Self {
        Self {
            matrix: Transform2D::identity(),
            line: Transform2D::identity(),
            position_known: true,
            painted: Vec::new(),
            joinable: 0,
        }
    }

    /// Add glyph outlines to the shape of the same paint, or start one.
    fn join(&mut self, glyphs: Vec<PdfPaintedPath>) {
        for glyph in glyphs {
            match self.painted[self.joinable..].iter_mut().find(|path| {
                (path.paint_mode, path.fill_color, path.stroke_color)
                    == (glyph.paint_mode, glyph.fill_color, glyph.stroke_color)
            }) {
                Some(path) => path.path.subpaths.extend(glyph.path.subpaths),
                None => self.painted.push(glyph),
            }
        }
    }

    /// Add shapes that stay as they were painted, in order. Joining them
    /// with others could change what overlapping parts look like.
    fn keep_apart(&mut self, paths: Vec<PdfPaintedPath>) {
        self.painted.extend(paths);
        self.joinable = self.painted.len();
    }

    /// Hand over the outlines drawn so far. Later ones start new shapes.
    pub(super) fn finish(&mut self) -> Vec<PdfPaintedPath> {
        self.joinable = 0;
        std::mem::take(&mut self.painted)
    }

    fn set(&mut self, matrix: Transform2D) -> Result<(), String> {
        self.line = within_limit(matrix)?;
        self.matrix = self.line;
        self.position_known = true;
        Ok(())
    }

    fn next_line(&mut self, x: f64, y: f64) -> Result<(), String> {
        self.set(self.line.compose(&Transform2D::translate(x, y)))
    }

    fn advance(&mut self, x: f64) -> Result<(), String> {
        self.matrix = within_limit(self.matrix.compose(&Transform2D::translate(x, 0.0)))?;
        Ok(())
    }
}

fn string(value: &Object) -> Result<&[u8], String> {
    match value {
        Object::String(bytes, _) => Ok(bytes),
        _ => Err("Invalid PDF text string".into()),
    }
}

/// Handle one text operator. `object` is the open text object, if any.
pub(super) fn operator<'a>(
    doc: &'a Document,
    resources: Option<&'a Object>,
    op: &Operation,
    state: &mut State<'a>,
    object: &mut Option<TextObject>,
    sink: Sink,
) -> Result<(), String> {
    let name = op.operator.as_str();
    let text = &mut state.text;
    match name {
        "BT" => {
            numbers(&op.operands, 0)?;
            if object.is_some() {
                return Err("Nested PDF text object".into());
            }
            *object = Some(TextObject::new());
        }
        "ET" => {
            numbers(&op.operands, 0)?;
            let mut finished = object.take().ok_or("Unbalanced PDF text object")?;
            sink.output.paths.append(&mut finished.finish());
        }
        "Tc" => text.character_spacing = numbers(&op.operands, 1)?[0],
        "Tw" => text.word_spacing = numbers(&op.operands, 1)?[0],
        "Tz" => text.scale = numbers(&op.operands, 1)?[0] / 100.0,
        "TL" => text.leading = numbers(&op.operands, 1)?[0],
        "Ts" => text.rise = numbers(&op.operands, 1)?[0],
        "Tr" => {
            let mode = numbers(&op.operands, 1)?[0];
            if mode.fract() != 0.0 || !(0.0..=7.0).contains(&mode) {
                return Err("Invalid PDF text rendering mode".into());
            }
            text.render_mode = mode as u8;
        }
        "Tf" => {
            let [Object::Name(font), size] = op.operands.as_slice() else {
                return Err("PDF Tf requires a font name and a size".into());
            };
            text.size = numbers(std::slice::from_ref(size), 1)?[0];
            // A name that cannot be resolved only matters if text is shown.
            text.font = resources
                .and_then(|resources| resources.as_dict().ok())
                .and_then(|resources| doc.get_dict_in_dict(resources, b"Font").ok())
                .and_then(|fonts| doc.dereference(fonts.get(font).ok()?).ok())
                .and_then(|(_, font)| font.as_dict().ok());
        }
        _ => {
            // Everything else positions or shows text, which is only
            // meaningful inside a text object.
            let Some(object) = object else {
                return Err(refusal(name));
            };
            match name {
                "Td" | "TD" => {
                    let v = numbers(&op.operands, 2)?;
                    if name == "TD" {
                        text.leading = -v[1];
                    }
                    object.next_line(v[0], v[1])?;
                }
                "Tm" => object.set(matrix(&op.operands)?)?,
                "T*" => {
                    numbers(&op.operands, 0)?;
                    object.next_line(0.0, -text.leading)?;
                }
                "Tj" => {
                    let [value] = op.operands.as_slice() else {
                        return Err("PDF Tj requires one string".into());
                    };
                    show(
                        doc,
                        resources,
                        &[Item::Text(string(value)?)],
                        name,
                        state,
                        object,
                        sink,
                    )?;
                }
                "TJ" => {
                    let [Object::Array(values)] = op.operands.as_slice() else {
                        return Err("PDF TJ requires one array".into());
                    };
                    let items = values
                        .iter()
                        .map(|value| match value {
                            Object::String(bytes, _) => Ok(Item::Text(bytes)),
                            value => Ok(Item::Adjust(numbers(std::slice::from_ref(value), 1)?[0])),
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    show(doc, resources, &items, name, state, object, sink)?;
                }
                "'" => {
                    let [value] = op.operands.as_slice() else {
                        return Err("PDF ' requires one string".into());
                    };
                    object.next_line(0.0, -text.leading)?;
                    show(
                        doc,
                        resources,
                        &[Item::Text(string(value)?)],
                        "Tj",
                        state,
                        object,
                        sink,
                    )?;
                }
                "\"" => {
                    let [word, character, value] = op.operands.as_slice() else {
                        return Err("PDF \" requires two numbers and a string".into());
                    };
                    let spacing = numbers(&[word.clone(), character.clone()], 2)?;
                    text.word_spacing = spacing[0];
                    text.character_spacing = spacing[1];
                    object.next_line(0.0, -text.leading)?;
                    show(
                        doc,
                        resources,
                        &[Item::Text(string(value)?)],
                        "Tj",
                        state,
                        object,
                        sink,
                    )?;
                }
                _ => return Err(refusal(name)),
            }
        }
    }
    Ok(())
}

/// Convert shown strings to outlines and move the text position past them.
fn show<'a>(
    doc: &'a Document,
    resources: Option<&'a Object>,
    items: &[Item],
    operator: &str,
    state: &State<'a>,
    object: &mut TextObject,
    sink: Sink,
) -> Result<(), String> {
    let text = state.text;
    let shows_text = items
        .iter()
        .any(|item| matches!(item, Item::Text(bytes) if !bytes.is_empty()));
    // Text on a hidden layer only moves what follows it. Ordinary invisible
    // text (often an OCR overlay) is not artwork, but Type 3 glyph procedures
    // can draw even in render mode 3.
    let visible_mode = text.render_mode != 3;
    let may_draw = visible_mode || text.font.is_some_and(|font| fonts::is_type3(doc, font));
    let left_out = shows_text && may_draw && sink.shared.layers.leave_out();
    let visible = visible_mode && !left_out;
    let needed = may_draw && !left_out;
    let font = if shows_text {
        // Modes 4 to 7 add the glyphs to the clipping path.
        if text.render_mode > 3 || (needed && !object.position_known) {
            return Err(refusal(operator));
        }
        let loaded = match text.font {
            Some(font) => sink.shared.fonts.load(doc, font, sink.budget),
            None => Err(FontError::Unsupported),
        };
        match loaded {
            Ok(font) => Some(font),
            Err(FontError::Other(error)) => return Err(error),
            Err(FontError::Unsupported) if needed => return Err(refusal(operator)),
            Err(FontError::Unsupported) => {
                // Hidden text draws nothing, but without the font its width
                // is unknown, so the position after it is too.
                object.position_known = false;
                return Ok(());
            }
        }
    } else {
        None
    };
    let (paint_mode, fill_color, stroke_color) = match text.render_mode {
        1 => (
            PdfPaintMode::Stroke,
            None,
            Some(state.graphics.stroke_color),
        ),
        2 => (
            PdfPaintMode::FillStroke,
            Some(state.graphics.fill_color),
            Some(state.graphics.stroke_color),
        ),
        _ => (PdfPaintMode::Fill, Some(state.graphics.fill_color), None),
    };
    let scratch = || PdfArtwork {
        page_to_canvas: Transform2D::identity(),
        paths: Vec::new(),
        images: Vec::new(),
        layer_names: Vec::new(),
        hidden_layers: 0,
    };
    // Glyphs are clipped one at a time, then gathered by paint.
    let mut glyphs = scratch();
    for item in items {
        let bytes = match item {
            Item::Adjust(amount) => {
                object.advance(-amount / 1000.0 * text.size * text.scale)?;
                continue;
            }
            Item::Text(bytes) => *bytes,
        };
        let Some(font) = &font else { continue };
        let procedures = font.procedures();
        for shown in font.glyphs(bytes) {
            // Glyph space to the page: font size, scaling and rise, then the
            // text matrix, then the current transform.
            let mut placement = state
                .graphics
                .ctm
                .compose(&object.matrix)
                .compose(&Transform2D {
                    a: text.size * text.scale,
                    b: 0.0,
                    c: 0.0,
                    d: text.size,
                    tx: 0.0,
                    ty: text.rise,
                });
            if let Some(procedures) = procedures {
                placement = placement.compose(&procedures.matrix);
            }
            // Text of no size draws nothing, like hidden text.
            let draws = placement.determinant() != 0.0 && !left_out;
            let found = shown.and_then(|shown| {
                let shape = if !draws {
                    Shape::Blank
                } else if let Some(procedures) = procedures {
                    Shape::Procedure(procedures.procedure(doc, shown.glyph, sink.budget)?)
                } else if visible {
                    Shape::Outline(font.outline(shown.glyph)?)
                } else {
                    Shape::Blank
                };
                Ok((shown, shape))
            });
            let (shown, shape) = match found {
                Ok(found) => found,
                Err(FontError::Other(error)) => return Err(error),
                Err(FontError::Unsupported) if needed => return Err(refusal(operator)),
                Err(FontError::Unsupported) => {
                    object.position_known = false;
                    return Ok(());
                }
            };
            match shape {
                Shape::Blank => {}
                Shape::Outline(outline) if outline.is_empty() => {}
                Shape::Outline(outline) => {
                    charge(
                        &mut sink.budget.text,
                        outline.command_count(),
                        "text outline",
                    )?;
                    within_limit(placement)?;
                    let painted = PdfPaintedPath {
                        path: crate::vector::transform::bake_transform(&outline, &placement),
                        stroke_color,
                        fill_color,
                        paint_mode,
                    };
                    append_path(
                        painted,
                        state.clip.as_ref(),
                        false,
                        sink.budget,
                        &mut glyphs,
                    )?;
                }
                Shape::Procedure(procedure) => {
                    // The procedure draws in glyph space with the colours of
                    // the text. The render mode does not change what it paints.
                    let glyph = State {
                        graphics: PdfGraphicsState {
                            ctm: within_limit(placement)?,
                            ..state.graphics
                        },
                        clip: state.clip.clone(),
                        text: TextState::default(),
                        glyph: Some(Glyph::Start),
                    };
                    let resources = text
                        .font
                        .and_then(|font| fonts::entry(doc, font, b"Resources"))
                        .or(resources);
                    let mut drawn = scratch();
                    walk(
                        doc,
                        resources,
                        &procedure,
                        glyph,
                        sink.shared,
                        sink.budget,
                        &mut drawn,
                    )?;
                    match drawn.paths.as_slice() {
                        [] => {}
                        _ if !visible => return Err(refusal(operator)),
                        // One filled shape, as an outline font would give.
                        [path] if path.paint_mode == PdfPaintMode::Fill => {
                            glyphs.paths.append(&mut drawn.paths);
                        }
                        _ => {
                            object.join(std::mem::take(&mut glyphs.paths));
                            object.keep_apart(drawn.paths);
                        }
                    }
                }
            }
            let mut advance = shown.advance * text.size + text.character_spacing;
            if shown.word_space {
                advance += text.word_spacing;
            }
            object.advance(advance * text.scale)?;
        }
    }
    object.join(glyphs.paths);
    Ok(())
}

/// What one shown character draws.
enum Shape {
    /// Nothing: hidden text, or text of no size.
    Blank,
    Outline(std::rc::Rc<VecPath>),
    /// A Type 3 glyph procedure.
    Procedure(std::rc::Rc<Vec<u8>>),
}
