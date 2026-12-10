//! Fonts embedded in a PDF, resolved to glyph numbers, widths and outlines.
//!
//! Only font programs carried inside the file are used. A font that is not
//! embedded, or whose character codes cannot be mapped with certainty, is
//! reported as unsupported so the importer refuses the page instead of drawing
//! different letters.
//!
//! TrueType, OpenType and CFF programs are read with `ttf-parser`, Type 1
//! programs with `read-fonts`.
//!
//! A Type 3 font has no font program. Its glyphs are drawing procedures in
//! the document, which the caller runs like any other drawing.

use super::*;
use lopdf::Dictionary;
use read_fonts::model::glyph::outline::PathSink;
use read_fonts::ps::type1::Type1Font;
use std::cell::RefCell;
use std::collections::HashMap;
use std::num::NonZeroU16;
use std::rc::Rc;
use ttf_parser::{CFFError, Face, GlyphId, OutlineBuilder, PlatformId, Tag, cff, cmap, loca};

pub(super) enum FontError {
    /// The font cannot be converted. The caller reports the standard refusal.
    Unsupported,
    /// A size limit or malformed stream, reported as is.
    Other(String),
}

use FontError::Unsupported;

/// One character of a shown string.
pub(super) struct ShownGlyph {
    pub glyph: u16,
    /// Horizontal advance in text space for a font size of one.
    pub advance: f64,
    /// A single-byte space, which word spacing applies to.
    pub word_space: bool,
}

enum Codes {
    /// Simple fonts: one byte per character.
    Simple(Box<[Option<u16>; 256]>),
    /// Composite fonts: the two-byte character identifier is the glyph number.
    Identity,
    /// Composite fonts: glyph number for each character identifier.
    Table(Vec<u16>),
    /// Composite CFF fonts: character identifiers listed by the font program.
    Charset(HashMap<u16, u16>),
}

enum Widths {
    Simple {
        first: usize,
        widths: Vec<f64>,
        missing: f64,
    },
    Composite {
        default: f64,
        widths: HashMap<u16, f64>,
    },
}

pub(super) struct Font {
    shapes: Shapes,
    glyph_count: u16,
    codes: Codes,
    widths: Widths,
    /// Outlines in em units, with the font's own scale already applied.
    outlines: RefCell<HashMap<u16, Rc<VecPath>>>,
}

/// Where the glyphs of a font come from.
enum Shapes {
    /// An embedded TrueType, OpenType or CFF program.
    Program {
        bytes: Vec<u8>,
        bare_cff: bool,
    },
    /// An embedded Type 1 program, already decrypted and read.
    Type1(Box<Type1Font>),
    Procedures(Procedures),
}

/// The glyphs of a Type 3 font: drawing procedures kept in the document.
pub(super) struct Procedures {
    /// Glyph space to text space.
    pub matrix: Transform2D,
    streams: Vec<lopdf::ObjectId>,
    decoded: RefCell<HashMap<u16, Rc<Vec<u8>>>>,
}

impl Procedures {
    /// The content of one glyph's procedure.
    pub(super) fn procedure(
        &self,
        doc: &Document,
        glyph: u16,
        budget: &mut Budget,
    ) -> Result<Rc<Vec<u8>>, FontError> {
        if let Some(decoded) = self.decoded.borrow().get(&glyph) {
            return Ok(decoded.clone());
        }
        let stream = self
            .streams
            .get(usize::from(glyph))
            .and_then(|id| doc.get_object(*id).ok()?.as_stream().ok())
            .ok_or(Unsupported)?;
        let bytes = decode_artwork_stream(stream, budget.bytes).map_err(FontError::Other)?;
        charge(&mut budget.bytes, bytes.len(), "expanded content").map_err(FontError::Other)?;
        let decoded = Rc::new(bytes);
        self.decoded.borrow_mut().insert(glyph, decoded.clone());
        Ok(decoded)
    }
}

/// Loaded fonts, keyed by the address of their dictionary in the document.
#[derive(Default)]
pub(super) struct FontCache {
    loaded: HashMap<usize, Option<Rc<Font>>>,
}

impl FontCache {
    pub(super) fn load(
        &mut self,
        doc: &Document,
        font: &Dictionary,
        budget: &mut Budget,
    ) -> Result<Rc<Font>, FontError> {
        let key = std::ptr::from_ref(font) as usize;
        if let Some(cached) = self.loaded.get(&key) {
            return cached.clone().ok_or(Unsupported);
        }
        let loaded = match load(doc, font, budget) {
            Ok(font) => Some(Rc::new(font)),
            Err(Unsupported) => None,
            Err(error) => return Err(error),
        };
        self.loaded.insert(key, loaded.clone());
        loaded.ok_or(Unsupported)
    }
}

impl Font {
    /// The glyphs a string shows, in order.
    pub(super) fn glyphs<'a>(
        &'a self,
        bytes: &'a [u8],
    ) -> impl Iterator<Item = Result<ShownGlyph, FontError>> + 'a {
        let step = if matches!(self.codes, Codes::Simple(_)) {
            1
        } else {
            2
        };
        bytes.chunks(step).map(move |code| self.shown(code))
    }

    fn shown(&self, code: &[u8]) -> Result<ShownGlyph, FontError> {
        let (glyph, character) = match (&self.codes, code) {
            (Codes::Simple(codes), [code]) => (
                codes[usize::from(*code)].ok_or(Unsupported)?,
                u16::from(*code),
            ),
            (Codes::Simple(_), _) => return Err(Unsupported),
            (codes, [high, low]) => {
                let character = u16::from_be_bytes([*high, *low]);
                let glyph = match codes {
                    Codes::Table(table) => table.get(usize::from(character)).copied(),
                    Codes::Charset(charset) => charset.get(&character).copied(),
                    _ => Some(character),
                };
                (glyph.ok_or(Unsupported)?, character)
            }
            // Half of a two-byte code.
            _ => return Err(Unsupported),
        };
        if glyph >= self.glyph_count {
            return Err(Unsupported);
        }
        let width = match &self.widths {
            Widths::Simple {
                first,
                widths,
                missing,
            } => usize::from(character)
                .checked_sub(*first)
                .and_then(|index| widths.get(index))
                .copied()
                .unwrap_or(*missing),
            Widths::Composite { default, widths } => {
                widths.get(&character).copied().unwrap_or(*default)
            }
        };
        Ok(ShownGlyph {
            glyph,
            advance: match &self.shapes {
                // Type 3 widths are in glyph space.
                Shapes::Procedures(procedures) => width * procedures.matrix.a,
                Shapes::Program { .. } | Shapes::Type1(_) => width / 1000.0,
            },
            word_space: code == b" ",
        })
    }

    /// A glyph's outline for a font size of one. Blank glyphs are empty.
    pub(super) fn outline(&self, glyph: u16) -> Result<Rc<VecPath>, FontError> {
        if let Some(outline) = self.outlines.borrow().get(&glyph) {
            return Ok(outline.clone());
        }
        let outline = match &self.shapes {
            Shapes::Program { bytes, bare_cff } => Program::parse(bytes, *bare_cff)
                .ok_or(Unsupported)?
                .outline(glyph)?,
            Shapes::Type1(font) => type1_outline(font, glyph)?,
            Shapes::Procedures(_) => return Err(Unsupported),
        };
        let outline = Rc::new(outline);
        self.outlines.borrow_mut().insert(glyph, outline.clone());
        Ok(outline)
    }

    /// The drawing procedures of a Type 3 font, which has no outlines.
    pub(super) fn procedures(&self) -> Option<&Procedures> {
        match &self.shapes {
            Shapes::Procedures(procedures) => Some(procedures),
            Shapes::Program { .. } | Shapes::Type1(_) => None,
        }
    }
}

/// Whether a font's glyphs are drawing procedures.
pub(super) fn is_type3(doc: &Document, font: &Dictionary) -> bool {
    matches!(entry(doc, font, b"Subtype"), Some(Object::Name(name)) if name == b"Type3")
}

/// A dictionary entry with references followed. Null counts as absent.
pub(super) fn entry<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let value = doc.dereference(dict.get(key).ok()?).ok()?.1;
    (!matches!(value, Object::Null)).then_some(value)
}

fn number(doc: &Document, value: &Object) -> Option<f64> {
    let value = doc.dereference(value).ok()?.1.as_float().ok()?;
    value.is_finite().then_some(f64::from(value))
}

fn load(doc: &Document, font: &Dictionary, budget: &mut Budget) -> Result<Font, FontError> {
    match entry(doc, font, b"Subtype").and_then(|value| value.as_name().ok()) {
        Some(b"TrueType" | b"Type1" | b"MMType1") => load_simple(doc, font, budget),
        Some(b"Type0") => load_composite(doc, font, budget),
        Some(b"Type3") => load_type3(doc, font, budget),
        _ => Err(Unsupported),
    }
}

/// The embedded font program and whether it is a bare CFF table.
fn embedded_program(
    doc: &Document,
    descriptor: &Dictionary,
    budget: &mut Budget,
) -> Result<(Vec<u8>, bool), FontError> {
    let stream = [b"FontFile2".as_slice(), b"FontFile3"]
        .into_iter()
        .find_map(|key| entry(doc, descriptor, key))
        .and_then(|value| value.as_stream().ok())
        .ok_or(Unsupported)?;
    let bytes = font_file(stream, budget)?;
    let bare_cff = match bytes.get(..4) {
        Some([0, 1, 0, 0] | b"true" | b"OTTO") => false,
        Some([1, ..]) => true,
        _ => return Err(Unsupported),
    };
    Ok((bytes, bare_cff))
}

fn font_file(stream: &Stream, budget: &mut Budget) -> Result<Vec<u8>, FontError> {
    let bytes = decode_artwork_stream(stream, budget.bytes).map_err(FontError::Other)?;
    charge(&mut budget.bytes, bytes.len(), "expanded content").map_err(FontError::Other)?;
    Ok(bytes)
}

/// Mapping codes to glyphs reads the font's glyph list, so the glyphs of all
/// fonts together are bounded like other work.
fn charge_glyphs(program: &Program, budget: &mut Budget) -> Result<(), FontError> {
    charge(
        &mut budget.glyphs,
        usize::from(program.glyph_count()),
        "font glyph",
    )
    .map_err(FontError::Other)
}

fn load_simple(doc: &Document, font: &Dictionary, budget: &mut Budget) -> Result<Font, FontError> {
    let descriptor = entry(doc, font, b"FontDescriptor")
        .and_then(|value| value.as_dict().ok())
        .ok_or(Unsupported)?;
    if let Some(file) = entry(doc, descriptor, b"FontFile") {
        return load_type1(doc, font, descriptor, file, budget);
    }
    let (bytes, bare_cff) = embedded_program(doc, descriptor, budget)?;
    let program = Program::parse(&bytes, bare_cff).ok_or(Unsupported)?;
    charge_glyphs(&program, budget)?;
    let encoding = Encoding::read(doc, font)?;
    let mut codes = Box::new([None; 256]);
    match &program {
        Program::Cff { table, .. } => cff_codes(table, encoding.as_ref(), &mut codes)?,
        Program::Glyf(face) => {
            let flags = entry(doc, descriptor, b"Flags")
                .and_then(|value| value.as_i64().ok())
                .unwrap_or(0);
            truetype_codes(face, encoding.as_ref(), flags, &mut codes);
        }
    }
    let glyph_count = program.glyph_count();
    for code in codes.iter_mut() {
        // Glyph zero is the font's "missing character" shape.
        *code = code.filter(|glyph| *glyph != 0 && *glyph < glyph_count);
    }
    Ok(Font {
        shapes: Shapes::Program { bytes, bare_cff },
        glyph_count,
        codes: Codes::Simple(codes),
        widths: simple_widths(doc, font, Some(descriptor))?,
        outlines: RefCell::default(),
    })
}

/// A simple font whose glyphs come from an embedded Type 1 program.
fn load_type1(
    doc: &Document,
    font: &Dictionary,
    descriptor: &Dictionary,
    file: &Object,
    budget: &mut Budget,
) -> Result<Font, FontError> {
    if matches!(entry(doc, font, b"Subtype"), Some(Object::Name(name)) if name == b"TrueType") {
        return Err(Unsupported);
    }
    let bytes = font_file(file.as_stream().map_err(|_| Unsupported)?, budget)?;
    let program = Type1Font::new(&bytes).map_err(|_| Unsupported)?;
    // A multiple master program draws a blend of several designs, and one
    // keyed by character identifier has no glyph names for a simple font.
    if program.multiple_master().is_some() || program.is_cid_keyed() {
        return Err(Unsupported);
    }
    let glyph_count = u16::try_from(program.num_glyphs()).map_err(|_| Unsupported)?;
    charge(&mut budget.glyphs, usize::from(glyph_count), "font glyph").map_err(FontError::Other)?;
    let encoding = Encoding::read(doc, font)?;
    let number = |glyph: read_fonts::types::GlyphId| u16::try_from(glyph.to_u32()).ok();
    let mut by_name = HashMap::new();
    let mut by_unicode = HashMap::new();
    for (glyph, name) in program.glyph_names() {
        let Some(glyph) = number(glyph) else { continue };
        by_name.entry(name).or_insert(glyph);
        if let Some(unicode) = unicode_of(name.as_bytes()) {
            by_unicode.entry(unicode).or_insert(glyph);
        }
    }
    let own = program.encoding();
    let mut codes = Box::new([None; 256]);
    for (code, slot) in (0..=255u8).zip(codes.iter_mut()) {
        let encoding = encoding.as_ref();
        let named = encoding.and_then(|encoding| encoding.differences.get(&code));
        let found = if let Some(name) = named {
            std::str::from_utf8(name)
                .ok()
                .and_then(|name| by_name.get(name))
                .copied()
        } else if let Some(base) = encoding.and_then(|encoding| encoding.base) {
            base[usize::from(code)]
                .and_then(|glyph| by_unicode.get(&u32::from(glyph.utf16_code_unit())))
                .copied()
        } else {
            own.as_ref().and_then(|own| own.map(code)).and_then(number)
        };
        // Glyph zero is the font's "missing character" shape.
        *slot = found.filter(|glyph| *glyph != 0 && *glyph < glyph_count);
    }
    Ok(Font {
        shapes: Shapes::Type1(Box::new(program)),
        glyph_count,
        codes: Codes::Simple(codes),
        widths: simple_widths(doc, font, Some(descriptor))?,
        outlines: RefCell::default(),
    })
}

fn type1_outline(font: &Type1Font, glyph: u16) -> Result<VecPath, FontError> {
    // Unscaled, the glyph is drawn in the units of the program's em.
    let scale = 1.0 / f64::from(font.upem());
    let mut pen = Pen::new([scale, 0.0, 0.0, scale, 0.0, 0.0]);
    let glyph = read_fonts::types::GlyphId::new(glyph.into());
    match font.draw(glyph, None, &mut pen) {
        Ok(_) => pen.finish(),
        Err(_) => pen.finish().and(Err(Unsupported)),
    }
}

/// The widths of a simple font, one for each code from `FirstChar`.
fn simple_widths(
    doc: &Document,
    font: &Dictionary,
    descriptor: Option<&Dictionary>,
) -> Result<Widths, FontError> {
    let first = entry(doc, font, b"FirstChar")
        .and_then(|value| value.as_i64().ok())
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(Unsupported)?;
    let widths = entry(doc, font, b"Widths")
        .and_then(|value| value.as_array().ok())
        .ok_or(Unsupported)?
        .iter()
        .map(|width| number(doc, width).ok_or(Unsupported))
        .collect::<Result<Vec<_>, _>>()?;
    let missing = descriptor
        .and_then(|descriptor| entry(doc, descriptor, b"MissingWidth"))
        .and_then(|value| number(doc, value))
        .unwrap_or(0.0);
    Ok(Widths::Simple {
        first,
        widths,
        missing,
    })
}

fn load_type3(doc: &Document, font: &Dictionary, budget: &mut Budget) -> Result<Font, FontError> {
    let matrix = entry(doc, font, b"FontMatrix")
        .and_then(|value| value.as_array().ok())
        .ok_or(Unsupported)?
        .iter()
        .map(|value| number(doc, value).ok_or(Unsupported))
        .collect::<Result<Vec<_>, _>>()?;
    let [a, b, c, d, tx, ty] = matrix[..] else {
        return Err(Unsupported);
    };
    let matrix = Transform2D { a, b, c, d, tx, ty };
    if matrix.determinant() == 0.0 {
        return Err(Unsupported);
    }
    let procedures = entry(doc, font, b"CharProcs")
        .and_then(|value| value.as_dict().ok())
        .ok_or(Unsupported)?;
    charge(&mut budget.glyphs, procedures.len(), "font glyph").map_err(FontError::Other)?;
    // The encoding of a Type 3 font names the procedure of every code it
    // uses. A code it does not name has no glyph.
    let encoding = Encoding::read(doc, font)?.ok_or(Unsupported)?;
    let mut streams = Vec::new();
    let mut glyphs = HashMap::new();
    let mut codes = Box::new([None; 256]);
    for (code, name) in &encoding.differences {
        let Some((Some(id), Object::Stream(_))) = procedures
            .get(name)
            .ok()
            .and_then(|value| doc.dereference(value).ok())
        else {
            continue;
        };
        // Codes that share a procedure share a glyph.
        let glyph = *glyphs.entry(id).or_insert_with(|| {
            streams.push(id);
            (streams.len() - 1) as u16
        });
        codes[usize::from(*code)] = Some(glyph);
    }
    let descriptor = entry(doc, font, b"FontDescriptor").and_then(|value| value.as_dict().ok());
    Ok(Font {
        glyph_count: streams.len() as u16,
        codes: Codes::Simple(codes),
        widths: simple_widths(doc, font, descriptor)?,
        outlines: RefCell::default(),
        shapes: Shapes::Procedures(Procedures {
            matrix,
            streams,
            decoded: RefCell::default(),
        }),
    })
}

fn load_composite(
    doc: &Document,
    font: &Dictionary,
    budget: &mut Budget,
) -> Result<Font, FontError> {
    // Only two-byte identity codes written left to right. Other character
    // maps, including embedded ones and vertical writing, are not converted.
    if !matches!(entry(doc, font, b"Encoding"), Some(Object::Name(name)) if name == b"Identity-H") {
        return Err(Unsupported);
    }
    let descendant = entry(doc, font, b"DescendantFonts")
        .and_then(|value| value.as_array().ok())
        .and_then(|fonts| fonts.first())
        .and_then(|value| doc.dereference(value).ok()?.1.as_dict().ok())
        .ok_or(Unsupported)?;
    let descriptor = entry(doc, descendant, b"FontDescriptor")
        .and_then(|value| value.as_dict().ok())
        .ok_or(Unsupported)?;
    let (bytes, bare_cff) = embedded_program(doc, descriptor, budget)?;
    let program = Program::parse(&bytes, bare_cff).ok_or(Unsupported)?;
    charge_glyphs(&program, budget)?;
    let subtype = entry(doc, descendant, b"Subtype").and_then(|value| value.as_name().ok());
    let codes = match (subtype, &program) {
        (Some(b"CIDFontType2"), Program::Glyf(_)) => match entry(doc, descendant, b"CIDToGIDMap") {
            None => Codes::Identity,
            Some(Object::Name(name)) if name == b"Identity" => Codes::Identity,
            Some(Object::Stream(stream)) => {
                let map = decode_artwork_stream(stream, budget.bytes).map_err(FontError::Other)?;
                charge(&mut budget.bytes, map.len(), "expanded content")
                    .map_err(FontError::Other)?;
                Codes::Table(
                    map.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| u16::from_be_bytes(*pair))
                        .collect(),
                )
            }
            Some(_) => return Err(Unsupported),
        },
        (Some(b"CIDFontType0"), Program::Cff { table, .. }) => {
            if table.glyph_cid(GlyphId(0)).is_some() {
                // Keep the first glyph for an identifier, as glyph zero is.
                let mut charset = HashMap::new();
                for glyph in 0..table.number_of_glyphs() {
                    if let Some(character) = table.glyph_cid(GlyphId(glyph)) {
                        charset.entry(character).or_insert(glyph);
                    }
                }
                Codes::Charset(charset)
            } else {
                // A name-keyed program: identifiers are glyph numbers.
                Codes::Identity
            }
        }
        _ => return Err(Unsupported),
    };
    let default = match entry(doc, descendant, b"DW") {
        Some(value) => number(doc, value).ok_or(Unsupported)?,
        None => 1000.0,
    };
    let mut widths = HashMap::new();
    // Each character needs one width. Leave room for a table that repeats
    // itself, but not for one built to keep the importer busy.
    let mut room = 4 * 65536usize;
    if let Some(value) = entry(doc, descendant, b"W") {
        let mut items = value.as_array().map_err(|_| Unsupported)?.iter();
        while let Some(first) = items.next() {
            let character = |value: &Object| {
                number(doc, value)
                    .filter(|value| value.fract() == 0.0 && (0.0..=65535.0).contains(value))
                    .map(|value| value as u16)
                    .ok_or(Unsupported)
            };
            let first = character(first)?;
            let next = doc
                .dereference(items.next().ok_or(Unsupported)?)
                .map_err(|_| Unsupported)?
                .1;
            if let Ok(list) = next.as_array() {
                // first [w1 w2 ...]
                for (offset, width) in list.iter().enumerate() {
                    let Some(character) = usize::from(first)
                        .checked_add(offset)
                        .and_then(|value| u16::try_from(value).ok())
                    else {
                        break;
                    };
                    room = room.checked_sub(1).ok_or(Unsupported)?;
                    widths.insert(character, number(doc, width).ok_or(Unsupported)?);
                }
            } else {
                // first last w
                let last = character(next)?;
                let width = number(doc, items.next().ok_or(Unsupported)?).ok_or(Unsupported)?;
                room = room
                    .checked_sub(usize::from(last.saturating_sub(first)) + 1)
                    .ok_or(Unsupported)?;
                for character in first..=last {
                    widths.insert(character, width);
                }
            }
        }
    }
    Ok(Font {
        glyph_count: program.glyph_count(),
        shapes: Shapes::Program { bytes, bare_cff },
        codes,
        widths: Widths::Composite { default, widths },
        outlines: RefCell::default(),
    })
}

/// The simple font encoding named by a font dictionary.
struct Encoding<'a> {
    /// `None` means the font program's own encoding.
    base: Option<&'static lopdf::CodedCharacterSet>,
    differences: HashMap<u8, &'a [u8]>,
}

impl<'a> Encoding<'a> {
    fn read(doc: &'a Document, font: &'a Dictionary) -> Result<Option<Self>, FontError> {
        let base = |name: &[u8]| match name {
            b"WinAnsiEncoding" => Ok(&lopdf::WIN_ANSI_ENCODING),
            b"MacRomanEncoding" => Ok(&lopdf::MAC_ROMAN_ENCODING),
            b"StandardEncoding" => Ok(&lopdf::STANDARD_ENCODING),
            _ => Err(Unsupported),
        };
        match entry(doc, font, b"Encoding") {
            None => Ok(None),
            Some(Object::Name(name)) => Ok(Some(Self {
                base: Some(base(name)?),
                differences: HashMap::new(),
            })),
            Some(Object::Dictionary(dict)) => {
                let base = match entry(doc, dict, b"BaseEncoding") {
                    Some(value) => Some(base(value.as_name().map_err(|_| Unsupported)?)?),
                    None => None,
                };
                let mut differences = HashMap::new();
                if let Some(value) = entry(doc, dict, b"Differences") {
                    let mut code = None;
                    for item in value.as_array().map_err(|_| Unsupported)? {
                        match doc.dereference(item).map_err(|_| Unsupported)?.1 {
                            Object::Integer(value) => {
                                code = Some(u8::try_from(*value).map_err(|_| Unsupported)?);
                            }
                            Object::Name(name) => {
                                let at: u8 = code.ok_or(Unsupported)?;
                                differences.insert(at, name.as_slice());
                                code = at.checked_add(1);
                            }
                            _ => return Err(Unsupported),
                        }
                    }
                }
                Ok(Some(Self { base, differences }))
            }
            Some(_) => Err(Unsupported),
        }
    }
}

/// The Unicode value of a glyph name, from the standard glyph list or the
/// `uniXXXX` and `uXXXX` forms.
fn unicode_of(name: &[u8]) -> Option<u32> {
    if let Some(glyph) = lopdf::Glyph::from_name(name) {
        return Some(u32::from(glyph.utf16_code_unit()));
    }
    let name = std::str::from_utf8(name).ok()?;
    let hex = match name.strip_prefix("uni") {
        Some(hex) if hex.len() == 4 => hex,
        _ => name
            .strip_prefix('u')
            .filter(|hex| (4..=6).contains(&hex.len()))?,
    };
    hex.bytes()
        .all(|digit| digit.is_ascii_digit() || (b'A'..=b'F').contains(&digit))
        .then(|| u32::from_str_radix(hex, 16).ok())?
}

fn cff_codes(
    table: &cff::Table,
    encoding: Option<&Encoding>,
    codes: &mut [Option<u16>; 256],
) -> Result<(), FontError> {
    if table.glyph_cid(GlyphId(0)).is_some() {
        // A CID-keyed program has no glyph names for a simple font to use.
        return Err(Unsupported);
    }
    let mut by_unicode = HashMap::new();
    if encoding.is_some_and(|encoding| encoding.base.is_some()) {
        for glyph in 1..table.number_of_glyphs() {
            if let Some(unicode) = table
                .glyph_name(GlyphId(glyph))
                .and_then(|name| unicode_of(name.as_bytes()))
            {
                by_unicode.entry(unicode).or_insert(glyph);
            }
        }
    }
    for (code, glyph) in (0..=255u8).zip(codes.iter_mut()) {
        let named = encoding.and_then(|encoding| encoding.differences.get(&code));
        *glyph = if let Some(name) = named {
            std::str::from_utf8(name)
                .ok()
                .and_then(|name| table.glyph_index_by_name(name))
                .map(|glyph| glyph.0)
        } else if let Some(base) = encoding.and_then(|encoding| encoding.base) {
            base[usize::from(code)]
                .and_then(|glyph| by_unicode.get(&u32::from(glyph.utf16_code_unit())))
                .copied()
        } else {
            table.glyph_index(code).map(|glyph| glyph.0)
        };
    }
    Ok(())
}

fn truetype_codes(
    face: &Face,
    encoding: Option<&Encoding>,
    flags: i64,
    codes: &mut [Option<u16>; 256],
) {
    let find = |matches: fn(&cmap::Subtable) -> bool| {
        face.tables()
            .cmap
            .and_then(|table| table.subtables.into_iter().find(matches))
    };
    let unicode = find(|map| map.platform_id == PlatformId::Windows && map.encoding_id == 1)
        .or_else(|| find(|map| map.platform_id == PlatformId::Windows && map.encoding_id == 10))
        .or_else(|| find(|map| map.platform_id == PlatformId::Unicode));
    let symbol = find(|map| map.platform_id == PlatformId::Windows && map.encoding_id == 0);
    let mac = find(|map| map.platform_id == PlatformId::Macintosh && map.encoding_id == 0);
    let lookup = |map: &Option<cmap::Subtable>, code: u32| {
        map.as_ref()
            .and_then(|map| map.glyph_index(code))
            .map(|glyph| glyph.0)
            .filter(|glyph| *glyph != 0)
    };
    // A symbolic font ignores the encoding and uses its own character maps.
    let symbolic = flags & 4 != 0 && (symbol.is_some() || mac.is_some());
    let named = encoding.filter(|_| !symbolic);
    for (code, glyph) in (0..=255u8).zip(codes.iter_mut()) {
        let Some(encoding) = named else {
            *glyph = [0, 0xF000, 0xF100, 0xF200]
                .into_iter()
                .find_map(|base| lookup(&symbol, base + u32::from(code)))
                .or_else(|| lookup(&mac, u32::from(code)));
            continue;
        };
        let name = encoding.differences.get(&code).copied();
        let character = match name {
            Some(name) => unicode_of(name),
            None => encoding.base.unwrap_or(&lopdf::STANDARD_ENCODING)[usize::from(code)]
                .map(|glyph| u32::from(glyph.utf16_code_unit())),
        };
        *glyph = character
            .and_then(|character| {
                lookup(&unicode, character).or_else(|| {
                    let roman = lopdf::MAC_ROMAN_ENCODING.iter().position(|glyph| {
                        glyph.is_some_and(|glyph| u32::from(glyph.utf16_code_unit()) == character)
                    })?;
                    lookup(&mac, roman as u32)
                })
            })
            .or_else(|| {
                let name = std::str::from_utf8(name?).ok()?;
                face.glyph_index_by_name(name).map(|glyph| glyph.0)
            });
    }
}

enum Program<'a> {
    Glyf(Box<Face<'a>>),
    Cff {
        table: Box<cff::Table<'a>>,
        /// Glyph units to em units.
        matrix: [f64; 6],
    },
}

impl<'a> Program<'a> {
    fn parse(bytes: &'a [u8], bare_cff: bool) -> Option<Self> {
        if bare_cff {
            let table = cff::Table::parse(bytes)?;
            let m = table.matrix();
            let matrix = [m.sx, m.ky, m.kx, m.sy, m.tx, m.ty].map(f64::from);
            return Some(Self::Cff {
                table: Box::new(table),
                matrix,
            });
        }
        let face = Face::parse(bytes, 0).ok()?;
        let scale = 1.0 / f64::from(face.units_per_em());
        if let Some(table) = face.tables().cff {
            let matrix = [scale, 0.0, 0.0, scale, 0.0, 0.0];
            return Some(Self::Cff {
                table: Box::new(table),
                matrix,
            });
        }
        face.tables()
            .glyf
            .is_some()
            .then(|| Self::Glyf(Box::new(face)))
    }

    fn glyph_count(&self) -> u16 {
        match self {
            Self::Glyf(face) => face.number_of_glyphs(),
            Self::Cff { table, .. } => table.number_of_glyphs(),
        }
    }

    fn outline(&self, glyph: u16) -> Result<VecPath, FontError> {
        match self {
            Self::Cff { table, matrix } => {
                let mut pen = Pen::new(*matrix);
                match table.outline(GlyphId(glyph), &mut pen) {
                    Ok(_) => pen.finish(),
                    // A glyph with nothing to draw, such as a space.
                    Err(CFFError::ZeroBBox) => Ok(VecPath::default()),
                    Err(_) => pen.finish().and(Err(Unsupported)),
                }
            }
            Self::Glyf(face) => {
                let scale = 1.0 / f64::from(face.units_per_em());
                let mut pen = Pen::new([scale, 0.0, 0.0, scale, 0.0, 0.0]);
                let drawn = face
                    .tables()
                    .glyf
                    .and_then(|table| table.outline(GlyphId(glyph), &mut pen));
                match drawn {
                    Some(_) => pen.finish(),
                    // Glyph data that is present but unreadable must not
                    // silently vanish. No data at all is a blank glyph.
                    None if has_glyph_data(face, glyph) => pen.finish().and(Err(Unsupported)),
                    None => Ok(VecPath::default()),
                }
            }
        }
    }
}

fn has_glyph_data(face: &Face, glyph: u16) -> bool {
    let table = face
        .raw_face()
        .table(Tag::from_bytes(b"loca"))
        .zip(NonZeroU16::new(face.number_of_glyphs()))
        .and_then(|(data, count)| {
            loca::Table::parse(count, face.tables().head.index_to_location_format, data)
        });
    table.is_some_and(|table| table.glyph_range(GlyphId(glyph)).is_some())
}

/// More drawing commands than any real glyph needs. A font program can
/// repeat a shape without limit through components and subroutines.
const GLYPH_COMMAND_LIMIT: usize = 100_000;

/// Collects a glyph as closed subpaths of lines and cubic curves.
struct Pen {
    matrix: [f64; 6],
    subpaths: Vec<SubPath>,
    current: SubPath,
    at: (f64, f64),
    /// Commands still accepted. `None` once the glyph went over the limit.
    room: Option<usize>,
}

impl Pen {
    fn new(matrix: [f64; 6]) -> Self {
        Self {
            matrix,
            subpaths: Vec::new(),
            current: SubPath::new(),
            at: (0.0, 0.0),
            room: Some(GLYPH_COMMAND_LIMIT),
        }
    }

    /// Count one command. False once the glyph is over the limit, after
    /// which nothing more is recorded.
    fn accept(&mut self) -> bool {
        self.room = self.room.and_then(|room| room.checked_sub(1));
        self.room.is_some()
    }

    fn point(&self, x: f32, y: f32) -> (f64, f64) {
        let [a, b, c, d, tx, ty] = self.matrix;
        let (x, y) = (f64::from(x), f64::from(y));
        (a * x + c * y + tx, b * x + d * y + ty)
    }

    fn flush(&mut self) {
        if self.current.commands.is_empty() {
            return;
        }
        // Glyph contours are filled shapes, so every one is closed.
        if !self.current.closed {
            self.current.commands.push(PathCommand::Close);
            self.current.closed = true;
        }
        self.subpaths.push(std::mem::take(&mut self.current));
    }

    fn finish(mut self) -> Result<VecPath, FontError> {
        if self.room.is_none() {
            return Err(FontError::Other("PDF text outline limit exceeded".into()));
        }
        self.flush();
        Ok(VecPath {
            subpaths: self.subpaths,
        })
    }
}

impl PathSink for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        OutlineBuilder::move_to(self, x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        OutlineBuilder::line_to(self, x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        OutlineBuilder::quad_to(self, cx0, cy0, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        OutlineBuilder::curve_to(self, cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        OutlineBuilder::close(self);
    }
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        if !self.accept() {
            return;
        }
        self.flush();
        self.at = self.point(x, y);
        let (x, y) = self.at;
        self.current.commands.push(PathCommand::MoveTo { x, y });
    }

    fn line_to(&mut self, x: f32, y: f32) {
        if !self.accept() {
            return;
        }
        self.at = self.point(x, y);
        let (x, y) = self.at;
        self.current.commands.push(PathCommand::LineTo { x, y });
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        if !self.accept() {
            return;
        }
        // The same curve written as a cubic, which the rest of the PDF
        // importer works in.
        let (cx, cy) = self.point(x1, y1);
        let (from_x, from_y) = self.at;
        self.at = self.point(x, y);
        let (x, y) = self.at;
        self.current.commands.push(PathCommand::CubicTo {
            c1x: from_x + (cx - from_x) * 2.0 / 3.0,
            c1y: from_y + (cy - from_y) * 2.0 / 3.0,
            c2x: x + (cx - x) * 2.0 / 3.0,
            c2y: y + (cy - y) * 2.0 / 3.0,
            x,
            y,
        });
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        if !self.accept() {
            return;
        }
        let (c1x, c1y) = self.point(x1, y1);
        let (c2x, c2y) = self.point(x2, y2);
        self.at = self.point(x, y);
        let (x, y) = self.at;
        self.current.commands.push(PathCommand::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        });
    }

    fn close(&mut self) {
        if !self.accept() {
            return;
        }
        self.current.commands.push(PathCommand::Close);
        self.current.closed = true;
        self.flush();
    }
}
