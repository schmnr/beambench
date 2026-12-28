//! PDF text converted to vector outlines from embedded fonts.
//!
//! Every font here is built by hand so the glyph bounds are known exactly:
//!
//! | glyph | name   | shape                                              |
//! |-------|--------|----------------------------------------------------|
//! | 0     | .notdef| empty                                              |
//! | 1     | box    | rectangle, x 100..600, y 0..700                    |
//! | 2     | bar    | rectangle, x 0..200, y -200..500                   |
//! | 3     | arch   | one curve from (0,0) to (1000,0), then a straight  |
//! |       |        | base. TrueType peak y 500, CFF peak y 750          |
//! | 4     | blank  | empty                                              |
//!
//! All fonts use 1000 units per em, so at 10 pt one unit is 0.01 pt.
use beambench_common::path::PathCommand;
use beambench_core::{PdfArtwork, PdfPaintMode, PdfRgbColor, parse_pdf_artwork};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

const MM: f64 = 25.4 / 72.0;
const BLACK: PdfRgbColor = PdfRgbColor { r: 0, g: 0, b: 0 };

// ---------------------------------------------------------------------------
// Hand-built font programs
// ---------------------------------------------------------------------------

type Contour = &'static [(i16, i16, bool)];

const BOX: Contour = &[
    (100, 0, true),
    (600, 0, true),
    (600, 700, true),
    (100, 700, true),
];
const BAR: Contour = &[
    (0, -200, true),
    (200, -200, true),
    (200, 500, true),
    (0, 500, true),
];
/// A quadratic arch. Its control point is at y 1000, the curve peaks at 500.
const ARCH: Contour = &[(0, 0, true), (500, 1000, false), (1000, 0, true)];
const EMPTY: Contour = &[];
const GLYPHS: [Contour; 5] = [EMPTY, BOX, BAR, ARCH, EMPTY];

fn be16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn be32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// Assemble an sfnt container. Tables are sorted by tag as readers expect.
fn sfnt(version: u32, mut tables: Vec<(&[u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| **tag);
    let mut out = Vec::new();
    be32(&mut out, version);
    be16(&mut out, tables.len() as u16);
    out.extend_from_slice(&[0; 6]);
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        be32(&mut out, 0);
        be32(&mut out, offset as u32);
        be32(&mut out, data.len() as u32);
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

fn head_hhea_maxp(glyph_count: u16) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    let mut head = vec![0; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    // Long glyph offsets.
    head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[34..36].copy_from_slice(&glyph_count.to_be_bytes());
    let mut maxp = Vec::new();
    be32(&mut maxp, 0x0000_5000);
    be16(&mut maxp, glyph_count);
    vec![(b"head", head), (b"hhea", hhea), (b"maxp", maxp)]
}

/// One format 4 character map: (platform, encoding, [(code, glyph)]).
type CharMap<'a> = (u16, u16, &'a [(u16, u16)]);

fn cmap_table(maps: &[CharMap]) -> Vec<u8> {
    let mut out = Vec::new();
    be16(&mut out, 0);
    be16(&mut out, maps.len() as u16);
    let mut subtables = Vec::new();
    for (platform, encoding, entries) in maps {
        be16(&mut out, *platform);
        be16(&mut out, *encoding);
        be32(&mut out, (4 + 8 * maps.len() + subtables.len()) as u32);
        let mut entries = entries.to_vec();
        entries.sort();
        let segments = entries.len() as u16 + 1;
        be16(&mut subtables, 4);
        be16(&mut subtables, 16 + 8 * segments);
        be16(&mut subtables, 0);
        be16(&mut subtables, segments * 2);
        subtables.extend_from_slice(&[0; 6]);
        for (code, _) in &entries {
            be16(&mut subtables, *code);
        }
        be16(&mut subtables, 0xFFFF);
        be16(&mut subtables, 0);
        for (code, _) in &entries {
            be16(&mut subtables, *code);
        }
        be16(&mut subtables, 0xFFFF);
        for (code, glyph) in &entries {
            be16(&mut subtables, glyph.wrapping_sub(*code));
        }
        be16(&mut subtables, 1);
        for _ in 0..segments {
            be16(&mut subtables, 0);
        }
    }
    out.extend_from_slice(&subtables);
    out
}

/// A TrueType font holding [`GLYPHS`] and the given character maps.
fn truetype(maps: &[CharMap]) -> Vec<u8> {
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    for contour in GLYPHS {
        be32(&mut loca, glyf.len() as u32);
        if contour.is_empty() {
            continue;
        }
        be16(&mut glyf, 1);
        for pick in [
            contour.iter().map(|p| p.0).min(),
            contour.iter().map(|p| p.1).min(),
            contour.iter().map(|p| p.0).max(),
            contour.iter().map(|p| p.1).max(),
        ] {
            be16(&mut glyf, pick.unwrap() as u16);
        }
        be16(&mut glyf, contour.len() as u16 - 1);
        be16(&mut glyf, 0);
        glyf.extend(contour.iter().map(|p| u8::from(p.2)));
        let mut last = 0;
        for point in contour {
            be16(&mut glyf, (point.0 - last) as u16);
            last = point.0;
        }
        last = 0;
        for point in contour {
            be16(&mut glyf, (point.1 - last) as u16);
            last = point.1;
        }
        glyf.resize(glyf.len().next_multiple_of(4), 0);
    }
    be32(&mut loca, glyf.len() as u32);
    let mut tables = head_hhea_maxp(GLYPHS.len() as u16);
    tables.push((b"glyf", glyf));
    tables.push((b"loca", loca));
    tables.push((b"hmtx", vec![0; 4 * GLYPHS.len()]));
    if !maps.is_empty() {
        tables.push((b"cmap", cmap_table(maps)));
    }
    sfnt(0x0001_0000, tables)
}

fn cff_index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    be16(&mut out, items.len() as u16);
    if items.is_empty() {
        return out;
    }
    out.push(4);
    let mut offset = 1u32;
    be32(&mut out, offset);
    for item in items {
        offset += item.len() as u32;
        be32(&mut out, offset);
    }
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

/// A dictionary integer in its fixed five-byte form, so offsets can be
/// written before the layout is known.
fn cff_int(value: usize) -> Vec<u8> {
    let mut out = vec![29];
    be32(&mut out, value as u32);
    out
}

fn charstring(parts: &[(&[i16], u8)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (numbers, operator) in parts {
        for number in *numbers {
            out.push(28);
            out.extend_from_slice(&number.to_be_bytes());
        }
        out.push(*operator);
    }
    out
}

const RMOVETO: u8 = 21;
const HLINETO: u8 = 6;
const VLINETO: u8 = 7;
const RRCURVETO: u8 = 8;
const ENDCHAR: u8 = 14;

fn cff_charstrings() -> Vec<u8> {
    cff_charstrings_with(charstring(&[
        (&[100, 0], RMOVETO),
        (&[500], HLINETO),
        (&[700], VLINETO),
        (&[-500], HLINETO),
        (&[], ENDCHAR),
    ]))
}

/// The test glyphs, with `first` drawn in place of the box.
fn cff_charstrings_with(first: Vec<u8>) -> Vec<u8> {
    cff_index(&[
        charstring(&[(&[], ENDCHAR)]),
        first,
        charstring(&[
            (&[0, -200], RMOVETO),
            (&[200], HLINETO),
            (&[700], VLINETO),
            (&[-200], HLINETO),
            (&[], ENDCHAR),
        ]),
        // A cubic arch. Its control points are at y 1000, the curve peaks at 750.
        charstring(&[
            (&[0, 0], RMOVETO),
            (&[0, 1000, 1000, 0, 0, -1000], RRCURVETO),
            (&[], ENDCHAR),
        ]),
        charstring(&[(&[], ENDCHAR)]),
    ])
}

/// String identifier for a glyph name: the standard ones used here, or an
/// entry appended to `custom`.
fn cff_sid(name: &str, custom: &mut Vec<Vec<u8>>) -> u16 {
    match name.as_bytes() {
        b"space" => 1,
        b"eacute" => 207,
        [letter] if letter.is_ascii_alphabetic() => u16::from(*letter) - 31,
        other => {
            custom.push(other.to_vec());
            390 + custom.len() as u16
        }
    }
}

/// A name-keyed CFF font holding the five test glyphs. `names` are the glyph
/// names of glyphs 1..=4. `builtin` gives the font's own code for each of
/// them; without it the font uses the standard encoding.
fn cff(names: [&str; 4], builtin: Option<[u8; 4]>) -> Vec<u8> {
    cff_from(names, builtin, cff_charstrings())
}

fn cff_from(names: [&str; 4], builtin: Option<[u8; 4]>, charstrings: Vec<u8>) -> Vec<u8> {
    let mut strings = Vec::new();
    let mut charset = vec![0];
    for name in names {
        be16(&mut charset, cff_sid(name, &mut strings));
    }
    let encoding = builtin.map(|codes| [&[0, 4][..], &codes[..]].concat());
    let front = [
        vec![1, 0, 4, 4],
        cff_index(&[b"Tiny".to_vec()]),
        // The top dictionary index, measured here and filled in below.
        cff_index(&[vec![0; if encoding.is_some() { 18 } else { 12 }]]),
        cff_index(&strings),
        cff_index(&[]),
    ];
    let top_at = front[0].len() + front[1].len();
    let charset_at = front.iter().map(Vec::len).sum::<usize>();
    let encoding_at = charset_at + charset.len();
    let charstrings_at = encoding_at + encoding.as_ref().map_or(0, Vec::len);
    let mut top = [cff_int(charset_at), vec![15]].concat();
    if encoding.is_some() {
        top.extend([cff_int(encoding_at), vec![16]].concat());
    }
    top.extend([cff_int(charstrings_at), vec![17]].concat());
    let mut out = front.concat();
    let top_index = cff_index(&[top]);
    out[top_at..top_at + top_index.len()].copy_from_slice(&top_index);
    out.extend(charset);
    out.extend(encoding.unwrap_or_default());
    out.extend(charstrings);
    out
}

/// A CID-keyed CFF font. `cids` are the character identifiers of glyphs 1..=4.
fn cff_cid(cids: [u16; 4]) -> Vec<u8> {
    let mut charset = vec![0];
    for cid in cids {
        be16(&mut charset, cid);
    }
    let select = vec![0; 1 + GLYPHS.len()];
    let font_dicts = cff_index(&[[cff_int(0), cff_int(0), vec![18]].concat()]);
    let charstrings = cff_charstrings();
    let front = [
        vec![1, 0, 4, 4],
        cff_index(&[b"Tiny".to_vec()]),
        cff_index(&[vec![0; 17 + 6 + 6 + 7 + 7]]),
        cff_index(&[b"Adobe".to_vec(), b"Identity".to_vec()]),
        cff_index(&[]),
    ];
    let top_at = front[0].len() + front[1].len();
    let charset_at = front.iter().map(Vec::len).sum::<usize>();
    let select_at = charset_at + charset.len();
    let font_dicts_at = select_at + select.len();
    let charstrings_at = font_dicts_at + font_dicts.len();
    let top = [
        // Registry, ordering and supplement mark the font as CID-keyed.
        cff_int(391),
        cff_int(392),
        cff_int(0),
        vec![12, 30],
        cff_int(charset_at),
        vec![15],
        cff_int(charstrings_at),
        vec![17],
        cff_int(font_dicts_at),
        vec![12, 36],
        cff_int(select_at),
        vec![12, 37],
    ]
    .concat();
    let mut out = front.concat();
    let top_index = cff_index(&[top]);
    out[top_at..top_at + top_index.len()].copy_from_slice(&top_index);
    out.extend(charset);
    out.extend(select);
    out.extend(font_dicts);
    out.extend(charstrings);
    out
}

// ---------------------------------------------------------------------------
// Hand-built documents
// ---------------------------------------------------------------------------

const SYMBOLIC: i64 = 4;
const NONSYMBOLIC: i64 = 32;

struct Pdf {
    doc: Document,
    resources: Dictionary,
    fonts: Dictionary,
}

impl Pdf {
    fn new() -> Self {
        Self {
            doc: Document::with_version("1.5"),
            resources: Dictionary::new(),
            fonts: Dictionary::new(),
        }
    }

    fn stream(&mut self, dict: Dictionary, bytes: Vec<u8>) -> ObjectId {
        let mut stream = Stream::new(dict, bytes);
        // Embedded fonts are normally compressed.
        let _ = stream.compress();
        self.doc.add_object(stream)
    }

    /// A font descriptor embedding `program` under `key`.
    fn descriptor(
        &mut self,
        flags: i64,
        key: &str,
        subtype: Option<&str>,
        program: Vec<u8>,
    ) -> ObjectId {
        let mut dict = Dictionary::new();
        if let Some(subtype) = subtype {
            dict.set("Subtype", Object::Name(subtype.into()));
        }
        let file = self.stream(dict, program);
        let mut descriptor = dictionary! {
            "Type" => "FontDescriptor", "FontName" => "AAAAAA+Tiny", "Flags" => flags,
        };
        descriptor.set(key, file);
        self.doc.add_object(descriptor)
    }

    /// A simple (one byte per character) font covering codes from `first`.
    fn simple(
        &mut self,
        name: &str,
        subtype: &str,
        descriptor: Option<ObjectId>,
        encoding: Option<Object>,
        first: i64,
        widths: &[i64],
    ) {
        let mut font = dictionary! {
            "Type" => "Font", "Subtype" => Object::Name(subtype.into()),
            "BaseFont" => "AAAAAA+Tiny", "FirstChar" => first,
            "LastChar" => first + widths.len() as i64 - 1,
            "Widths" => widths.iter().map(|w| Object::Integer(*w)).collect::<Vec<_>>(),
        };
        if let Some(descriptor) = descriptor {
            font.set("FontDescriptor", descriptor);
        }
        if let Some(encoding) = encoding {
            font.set("Encoding", encoding);
        }
        let id = self.doc.add_object(font);
        self.fonts.set(name, id);
    }

    /// A composite (two bytes per character) font.
    fn composite(&mut self, name: &str, encoding: Object, descendant: Dictionary) {
        let descendant = self.doc.add_object(descendant);
        let id = self.doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "AAAAAA+Tiny",
            "Encoding" => encoding, "DescendantFonts" => vec![Object::Reference(descendant)],
        });
        self.fonts.set(name, id);
    }

    fn finish(mut self, content: &str) -> Vec<u8> {
        let pages = self.doc.new_object_id();
        let content = self.stream(dictionary! {}, content.as_bytes().to_vec());
        if !self.fonts.is_empty() {
            self.resources.set("Font", self.fonts);
        }
        let page = self.doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
            "Contents" => content, "Resources" => self.resources,
        });
        self.doc.objects.insert(
            pages,
            Object::Dictionary(
                dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1},
            ),
        );
        let catalog = self
            .doc
            .add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
        self.doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        self.doc.save_to(&mut bytes).unwrap();
        bytes
    }
}

fn name(value: &str) -> Object {
    Object::Name(value.into())
}

/// Widths for codes 32..=67: space 300, A 700, B 250, C 1000.
fn latin_widths() -> Vec<i64> {
    let mut widths = vec![0; 36];
    widths[0] = 300;
    widths[33] = 700;
    widths[34] = 250;
    widths[35] = 1000;
    widths
}

/// The font most tests use: TrueType, Latin encoding, Unicode character map.
/// A is the box, B the bar, C the arch and space is blank.
fn latin_truetype(pdf: &mut Pdf, name_in_page: &str) {
    let program = truetype(&[(
        3,
        1,
        &[(0x20, 4), (0x41, 1), (0x42, 2), (0x43, 3), (0xE9, 2)],
    )]);
    let descriptor = pdf.descriptor(NONSYMBOLIC, "FontFile2", None, program);
    pdf.simple(
        name_in_page,
        "TrueType",
        Some(descriptor),
        Some(name("WinAnsiEncoding")),
        32,
        &latin_widths(),
    );
}

fn latin(content: &str) -> Result<PdfArtwork, String> {
    let mut pdf = Pdf::new();
    latin_truetype(&mut pdf, "F1");
    parse_pdf_artwork(&pdf.finish(content))
}

/// Visible bounds in points as [min x, min y, max x, max y].
fn bounds(artwork: &PdfArtwork, index: usize) -> [f64; 4] {
    let b = artwork.paths[index].path.visual_bounds().unwrap();
    [b.min.x / MM, b.min.y / MM, b.max.x / MM, b.max.y / MM]
}

#[track_caller]
fn assert_bounds(artwork: &PdfArtwork, index: usize, expected: [f64; 4]) {
    let actual = bounds(artwork, index);
    for (a, e) in actual.iter().zip(expected) {
        assert!((a - e).abs() < 1e-3, "{actual:?} != {expected:?}");
    }
}

/// Bounds in points of each closed contour of one path, in drawing order.
/// Every test glyph is a single contour, so this is one entry per glyph.
fn glyph_bounds(artwork: &PdfArtwork, index: usize) -> Vec<[f64; 4]> {
    artwork.paths[index]
        .path
        .subpaths
        .iter()
        .map(|subpath| {
            let path = beambench_common::path::VecPath {
                subpaths: vec![subpath.clone()],
            };
            let b = path.visual_bounds().unwrap();
            [b.min.x / MM, b.min.y / MM, b.max.x / MM, b.max.y / MM]
        })
        .collect()
}

#[track_caller]
fn assert_glyphs(artwork: &PdfArtwork, index: usize, expected: &[[f64; 4]]) {
    let actual = glyph_bounds(artwork, index);
    assert_eq!(actual.len(), expected.len(), "{actual:?} != {expected:?}");
    for (a, e) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert!((a - e).abs() < 1e-3, "{actual:?} != {expected:?}");
    }
}

#[track_caller]
fn assert_refused(result: Result<PdfArtwork, String>) {
    let error = result.unwrap_err();
    assert!(error.starts_with("[pdf_unsupported_operator] "), "{error}");
    assert!(error.contains("Convert text to paths"), "{error}");
}

// ---------------------------------------------------------------------------
// TrueType
// ---------------------------------------------------------------------------

#[test]
fn truetype_text_becomes_a_filled_outline_at_the_text_position() {
    let artwork = latin("BT /F1 10 Tf 20 30 Td (A) Tj ET").unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert!(artwork.images.is_empty());
    let path = &artwork.paths[0];
    assert_eq!(path.paint_mode, PdfPaintMode::Fill);
    assert_eq!(path.fill_color, Some(BLACK));
    assert_eq!(path.stroke_color, None);
    assert!(path.path.subpaths.iter().all(|subpath| subpath.closed));
    // The box glyph spans 100..600 by 0..700 in a 1000 unit em.
    assert_bounds(&artwork, 0, [21.0, 30.0, 26.0, 37.0]);
}

#[test]
fn truetype_curves_are_kept_as_curves() {
    // The arch's control point reaches y 1000 but the curve itself peaks at 500.
    let artwork = latin("BT /F1 10 Tf 20 30 Td (C) Tj ET").unwrap();
    assert_bounds(&artwork, 0, [20.0, 30.0, 30.0, 35.0]);
}

#[test]
fn truetype_symbolic_subset_maps_codes_through_its_own_character_map() {
    for (platform, encoding, code) in [(1, 0, 1), (3, 0, 0xF001)] {
        let mut pdf = Pdf::new();
        let program = truetype(&[(platform, encoding, &[(code, 2)])]);
        let descriptor = pdf.descriptor(SYMBOLIC, "FontFile2", None, program);
        pdf.simple("F1", "TrueType", Some(descriptor), None, 1, &[250]);
        let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <01> Tj ET")).unwrap();
        assert_bounds(&artwork, 0, [20.0, 28.0, 22.0, 35.0]);
    }
}

#[test]
fn truetype_encoding_differences_choose_glyphs_by_name() {
    let mut pdf = Pdf::new();
    let program = truetype(&[(3, 1, &[(0x41, 1), (0xE9, 2)])]);
    let descriptor = pdf.descriptor(NONSYMBOLIC, "FontFile2", None, program);
    let encoding = dictionary! {
        "Type" => "Encoding", "BaseEncoding" => "WinAnsiEncoding",
        "Differences" => vec![66.into(), name("eacute")],
    };
    pdf.simple(
        "F1",
        "TrueType",
        Some(descriptor),
        Some(encoding.into()),
        65,
        &[700, 250],
    );
    // Code 66 is renamed to eacute, which this font draws as the bar.
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (B) Tj ET")).unwrap();
    assert_bounds(&artwork, 0, [20.0, 28.0, 22.0, 35.0]);
}

#[test]
fn win_ansi_codes_above_ascii_reach_the_right_glyph() {
    // Octal 351 is e with acute accent, which this font draws as the bar.
    let artwork = latin("BT /F1 10 Tf 20 30 Td (\\351) Tj ET").unwrap();
    assert_bounds(&artwork, 0, [20.0, 28.0, 22.0, 35.0]);
}

// ---------------------------------------------------------------------------
// Text state and positioning
// ---------------------------------------------------------------------------

#[test]
fn text_state_and_positioning_operators_place_each_glyph() {
    // Each case shows two boxes; the expected bounds cover both.
    for (label, content, expected) in [
        (
            "advance by the width in the font dictionary",
            "20 30 Td (AA) Tj",
            [21.0, 30.0, 33.0, 37.0],
        ),
        (
            "character spacing",
            "2 Tc 20 30 Td (AA) Tj",
            [21.0, 30.0, 35.0, 37.0],
        ),
        (
            "word spacing applies to the space character",
            "3 Tw 20 30 Td (A A) Tj",
            [21.0, 30.0, 39.0, 37.0],
        ),
        (
            "horizontal scaling",
            "50 Tz 20 30 Td (AA) Tj",
            [20.5, 30.0, 26.5, 37.0],
        ),
        ("rise", "4 Ts 20 30 Td (AA) Tj", [21.0, 34.0, 33.0, 41.0]),
        (
            "adjustments inside an array move against the writing direction",
            "20 30 Td [(A) -500 (A)] TJ",
            [21.0, 30.0, 38.0, 37.0],
        ),
        (
            "text matrix",
            "2 0 0 2 20 30 Tm (AA) Tj",
            [22.0, 30.0, 46.0, 44.0],
        ),
    ] {
        let artwork = latin(&format!("BT /F1 10 Tf {content} ET")).expect(label);
        assert_eq!(artwork.paths.len(), 1, "{label}");
        let actual = bounds(&artwork, 0);
        for (a, e) in actual.iter().zip(expected) {
            assert!((a - e).abs() < 1e-3, "{label}: {actual:?} != {expected:?}");
        }
    }
}

#[test]
fn strings_shown_in_sequence_continue_from_the_last_glyph() {
    let artwork = latin("BT /F1 10 Tf 20 30 Td (A) Tj (A) Tj ET").unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert_glyphs(
        &artwork,
        0,
        &[[21.0, 30.0, 26.0, 37.0], [28.0, 30.0, 33.0, 37.0]],
    );
}

#[test]
fn a_text_object_becomes_one_shape_for_each_colour() {
    // Some programs show every letter with its own operator. The letters of
    // one text object still arrive as one shape, split only where the paint
    // changes.
    let artwork = latin(
        "BT /F1 10 Tf 20 30 Td (A) Tj (A) Tj 1 0 0 rg (A) Tj 0 g (A) Tj ET \
         BT 20 60 Td (A) Tj ET",
    )
    .unwrap();
    let red = PdfRgbColor { r: 255, g: 0, b: 0 };
    let colours: Vec<_> = artwork.paths.iter().map(|path| path.fill_color).collect();
    assert_eq!(colours, [Some(BLACK), Some(red), Some(BLACK)]);
    assert_eq!(glyph_bounds(&artwork, 0).len(), 3);
    assert_glyphs(&artwork, 1, &[[35.0, 30.0, 40.0, 37.0]]);
    assert_glyphs(&artwork, 2, &[[21.0, 60.0, 26.0, 67.0]]);
}

#[test]
fn line_operators_start_each_line_below_the_last() {
    for (label, content) in [
        ("leading then next line", "12 TL 20 30 Td (A) Tj T* (A) Tj"),
        ("move and set leading", "20 42 Td 0 -12 TD (A) Tj T* (A) Tj"),
        ("next line and show", "12 TL 20 42 Td (A) ' (A) '"),
        (
            "spacing, next line and show",
            "12 TL 20 42 Td 0 0 (A) \" 0 0 (A) \"",
        ),
        ("relative moves add up", "20 30 Td (A) Tj 0 -12 Td (A) Tj"),
    ] {
        let artwork = latin(&format!("BT /F1 10 Tf {content} ET")).expect(label);
        assert_eq!(artwork.paths.len(), 1, "{label}");
        assert_glyphs(
            &artwork,
            0,
            &[[21.0, 30.0, 26.0, 37.0], [21.0, 18.0, 26.0, 25.0]],
        );
    }
}

#[test]
fn the_spacing_show_operator_sets_word_and_character_spacing() {
    let artwork = latin("BT /F1 10 Tf 12 TL 20 42 Td 3 2 (A A) \" ET").unwrap();
    // A advances 7 + 2, the space 3 + 2 + 3, so the second box starts at 37.
    assert_bounds(&artwork, 0, [21.0, 30.0, 43.0, 37.0]);
}

#[test]
fn text_follows_the_current_transform_and_survives_save_and_restore() {
    let artwork =
        latin("/F1 10 Tf q 2 0 0 2 10 10 cm BT 1 0 0 1 5 5 Tm (A) Tj ET Q BT 20 30 Td (A) Tj ET")
            .unwrap();
    assert_bounds(&artwork, 0, [22.0, 20.0, 32.0, 34.0]);
    assert_bounds(&artwork, 1, [21.0, 30.0, 26.0, 37.0]);
}

#[test]
fn text_state_is_restored_with_the_graphics_state() {
    let artwork = latin("/F1 10 Tf q 20 Tc 5 Ts Q BT 20 30 Td (AA) Tj ET").unwrap();
    assert_bounds(&artwork, 0, [21.0, 30.0, 33.0, 37.0]);
}

#[test]
fn each_text_object_starts_from_the_origin() {
    let artwork = latin("BT /F1 10 Tf 20 30 Td (A) Tj ET BT (A) Tj ET").unwrap();
    assert_bounds(&artwork, 1, [1.0, 0.0, 6.0, 7.0]);
}

// ---------------------------------------------------------------------------
// Paint, colour, clipping and limits behave like other artwork
// ---------------------------------------------------------------------------

#[test]
fn text_takes_the_current_colours_and_render_mode() {
    let red = PdfRgbColor { r: 255, g: 0, b: 0 };
    let blue = PdfRgbColor { r: 0, g: 0, b: 255 };
    for (mode, paint, fill, stroke) in [
        (0, PdfPaintMode::Fill, Some(red), None),
        (1, PdfPaintMode::Stroke, None, Some(blue)),
        (2, PdfPaintMode::FillStroke, Some(red), Some(blue)),
    ] {
        let artwork = latin(&format!(
            "1 0 0 rg 0 0 1 RG BT /F1 10 Tf {mode} Tr 20 30 Td (A) Tj ET"
        ))
        .unwrap();
        assert_eq!(artwork.paths.len(), 1, "mode {mode}");
        assert_eq!(artwork.paths[0].paint_mode, paint, "mode {mode}");
        assert_eq!(artwork.paths[0].fill_color, fill, "mode {mode}");
        assert_eq!(artwork.paths[0].stroke_color, stroke, "mode {mode}");
        assert_bounds(&artwork, 0, [21.0, 30.0, 26.0, 37.0]);
    }
}

#[test]
fn invisible_text_produces_nothing() {
    let drawing = "0 0 10 10 re f";
    let expected = latin(drawing).unwrap();
    let artwork = latin(&format!("{drawing} BT /F1 10 Tf 3 Tr 20 30 Td (AA) Tj ET")).unwrap();
    assert_eq!(artwork, expected);
}

#[test]
fn invisible_text_does_not_need_an_embedded_font() {
    // Scanned pages carry a hidden text layer in a font that is not embedded.
    let mut pdf = Pdf::new();
    pdf.simple("F1", "Type1", None, None, 65, &[700]);
    let artwork =
        parse_pdf_artwork(&pdf.finish("0 0 10 10 re f BT /F1 10 Tf 3 Tr 20 30 Td (A) Tj ET"))
            .unwrap();
    assert_eq!(artwork.paths.len(), 1);
    // Becoming visible again after glyphs of unknown width is refused.
    let mut pdf = Pdf::new();
    pdf.simple("F1", "Type1", None, None, 65, &[700]);
    latin_truetype(&mut pdf, "F2");
    assert_refused(parse_pdf_artwork(
        &pdf.finish("BT /F1 10 Tf 3 Tr 20 30 Td (A) Tj /F2 10 Tf 0 Tr (A) Tj ET"),
    ));
}

#[test]
fn text_used_as_a_clipping_path_is_refused() {
    for mode in 4..=7 {
        assert_refused(latin(&format!(
            "0 0 10 10 re f BT /F1 10 Tf {mode} Tr 20 30 Td (A) Tj ET"
        )));
    }
}

#[test]
fn an_empty_text_object_is_accepted() {
    let drawing = "0 0 10 10 re f";
    let expected = latin(drawing).unwrap();
    for text in [
        "BT ET",
        "BT /F1 10 Tf 20 30 Td ET",
        "BT /F1 10 Tf () Tj [] TJ ET",
    ] {
        assert_eq!(
            latin(&format!("{drawing} {text}")).unwrap(),
            expected,
            "{text}"
        );
    }
}

#[test]
fn text_is_clipped_like_other_artwork() {
    let artwork = latin("q 0 0 23 100 re W n BT /F1 10 Tf 20 30 Td (A) Tj ET Q").unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert_eq!(artwork.paths[0].paint_mode, PdfPaintMode::Fill);
    assert_bounds(&artwork, 0, [21.0, 30.0, 23.0, 37.0]);
    // Glyphs wholly outside the clip leave nothing behind.
    let artwork =
        latin("0 0 10 10 re f q 0 0 5 5 re W n BT /F1 10 Tf 20 30 Td (AA) Tj ET Q").unwrap();
    assert_eq!(artwork.paths.len(), 1);
}

#[test]
fn text_inside_a_form_uses_the_forms_own_fonts() {
    let mut pdf = Pdf::new();
    latin_truetype(&mut pdf, "Inner");
    let fonts = std::mem::take(&mut pdf.fonts);
    let form = pdf.stream(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
            "Resources" => dictionary! {"Font" => fonts},
        },
        b"BT /Inner 10 Tf 20 30 Td (A) Tj ET".to_vec(),
    );
    pdf.resources.set("XObject", dictionary! {"Form" => form});
    let artwork = parse_pdf_artwork(&pdf.finish("q 1 0 0 1 100 0 cm /Form Do Q")).unwrap();
    assert_bounds(&artwork, 0, [121.0, 30.0, 126.0, 37.0]);
}

#[test]
fn very_long_text_stops_at_a_limit_instead_of_exhausting_memory() {
    // Tiny type keeps every glyph on the page, so only the outline budget applies.
    let line = format!("({}) Tj ", "A".repeat(20_000));
    let error = latin(&format!("BT /F1 0.0001 Tf {} ET", line.repeat(20))).unwrap_err();
    assert!(error.contains("text outline limit"), "{error}");
}

#[test]
fn structure_tags_around_text_do_not_change_the_artwork() {
    // Browsers and office programs wrap each run of text in tags that say
    // what it is (a paragraph, an artifact). They draw nothing.
    let plain = latin("0 0 10 10 re f BT /F1 10 Tf 20 30 Td (A) Tj ET").unwrap();
    for tagged in [
        "/NonStruct <</MCID 0 >>BDC 0 0 10 10 re f BT /F1 10 Tf 20 30 Td (A) Tj ET EMC",
        "0 0 10 10 re f /P /Props BDC BT /F1 10 Tf /Span BMC 20 30 Td (A) Tj EMC ET EMC",
        "/Mark MP /Mark <</K 1>> DP 0 0 10 10 re f BT /F1 10 Tf 20 30 Td (A) Tj ET",
    ] {
        assert_eq!(latin(tagged).unwrap(), plain, "{tagged}");
    }
    // Letters tagged one by one are still one shape.
    let line = latin("BT /F1 10 Tf 20 30 Td (AB) Tj ET").unwrap();
    let tagged = "BT /F1 10 Tf 20 30 Td /Span BMC (A) Tj EMC /Span BMC (B) Tj EMC ET";
    assert_eq!(latin(tagged).unwrap(), line);
}

/// `latin`, in a file with the layers "Shown" (`/A`) and "Hidden" (`/B`).
fn layered_latin(content: &str) -> Result<PdfArtwork, String> {
    let mut pdf = Pdf::new();
    latin_truetype(&mut pdf, "F1");
    // Not embedded, so its letters cannot become outlines.
    pdf.simple("F2", "TrueType", None, None, 32, &latin_widths());
    let mut layer = |name: &str| {
        pdf.doc
            .add_object(dictionary! {"Type" => "OCG", "Name" => lopdf::text_string(name)})
    };
    let (shown, hidden) = (layer("Shown"), layer("Hidden"));
    pdf.resources
        .set("Properties", dictionary! {"A" => shown, "B" => hidden});
    let mut doc = Document::load_mem(&pdf.finish(content)).unwrap();
    doc.catalog_mut().unwrap().set(
        "OCProperties",
        dictionary! {
            "OCGs" => vec![shown.into(), hidden.into()],
            "D" => dictionary! {"OFF" => vec![Object::Reference(hidden)]},
        },
    );
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    parse_pdf_artwork(&bytes)
}

#[test]
fn text_is_on_the_layer_it_is_written_in() {
    // One text object writes A, then B and C on a layer, then A again.
    let artwork = layered_latin(
        "BT /F1 10 Tf 20 30 Td (A) Tj /OC /A BDC (B) Tj /Span BMC (C) Tj EMC EMC (A) Tj ET",
    )
    .unwrap();
    let names: Vec<_> = artwork.layer_names.iter().map(Option::as_deref).collect();
    assert_eq!(names, [None, Some("Shown"), None]);
    // Letters on one layer are still one shape.
    assert_eq!(glyph_bounds(&artwork, 1).len(), 2);

    // Or the layer is round the whole of it.
    let artwork = layered_latin("/OC /A BDC BT /F1 10 Tf 20 30 Td (AB) Tj ET EMC").unwrap();
    assert_eq!(artwork.layer_names, [Some("Shown".to_string())]);
}

#[test]
fn text_on_a_hidden_layer_only_moves_what_follows_it() {
    let plain = layered_latin("BT /F1 10 Tf 27 30 Td (B) Tj ET").unwrap();
    let artwork = layered_latin("BT /F1 10 Tf 20 30 Td /OC /B BDC (A) Tj EMC (B) Tj ET").unwrap();
    assert_eq!(artwork.paths, plain.paths);
    assert_eq!((plain.hidden_layers, artwork.hidden_layers), (0, 1));

    // Notes in a font that is not in the file are left out with their layer.
    let note = "BT /F2 10 Tf 20 30 Td (Note) Tj ET";
    let artwork = layered_latin(&format!("/OC /B BDC {note} EMC 0 0 10 10 re f")).unwrap();
    assert_eq!((artwork.paths.len(), artwork.hidden_layers), (1, 1));
    assert!(layered_latin(&format!("/OC /A BDC {note} EMC")).is_err());
}

#[test]
fn tags_that_can_hide_artwork_are_still_refused() {
    // Optional content is how a PDF carries layers that may be switched off.
    for tagged in [
        "/OC /Layer1 BDC 0 0 10 10 re f EMC",
        "/OC <</Type /OCG>> BDC BT /F1 10 Tf 20 30 Td (A) Tj ET EMC",
        "/OC BMC 0 0 10 10 re f EMC",
    ] {
        let error = latin(tagged).unwrap_err();
        assert!(error.contains("optional-content"), "{tagged}: {error}");
    }
    // Malformed tags are errors rather than guesses.
    for tagged in [
        "BDC",
        "/P BDC",
        "12 BMC",
        "/P /Q /R BDC",
        "/P (text) BDC",
        "1 EMC",
    ] {
        assert!(
            latin(&format!("0 0 10 10 re f {tagged}")).is_err(),
            "{tagged}"
        );
    }
}

#[test]
fn a_glyph_with_an_enormous_outline_stops_at_a_limit() {
    // 120,000 line segments in one glyph, going back and forth in place.
    let teeth = [500i16, 700, -500, -700].repeat(10);
    let mut zigzag = vec![(&[0i16, 0][..], RMOVETO)];
    zigzag.resize(1 + 120_000 / 20, (&teeth[..], 5));
    zigzag.push((&[], ENDCHAR));
    let program = cff_from(
        ["g1", "g2", "g3", "g4"],
        Some([1, 2, 3, 4]),
        cff_charstrings_with(charstring(&zigzag)),
    );
    let pdf = cff_simple(program, None, 1, &[700]);
    let error = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <01> Tj ET")).unwrap_err();
    assert!(error.contains("text outline limit"), "{error}");
}

#[test]
fn an_oversized_width_table_is_refused() {
    // Ten thousand overlapping ranges that each cover every character.
    let mut pdf = Pdf::new();
    let mut font = descendant(&mut pdf, "CIDFontType2", "FontFile2", None, truetype(&[]));
    let ranges = (0..10_000).flat_map(|_| [Object::Integer(0), 65535.into(), 500.into()]);
    font.set("W", Object::Array(ranges.collect()));
    pdf.composite("F1", name("Identity-H"), font);
    let started = std::time::Instant::now();
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf <0001> Tj ET")));
    assert!(started.elapsed().as_secs() < 5);
}

// ---------------------------------------------------------------------------
// CFF
// ---------------------------------------------------------------------------

fn cff_simple(program: Vec<u8>, encoding: Option<Object>, first: i64, widths: &[i64]) -> Pdf {
    let mut pdf = Pdf::new();
    let descriptor = pdf.descriptor(NONSYMBOLIC, "FontFile3", Some("Type1C"), program);
    pdf.simple("F1", "Type1", Some(descriptor), encoding, first, widths);
    pdf
}

#[test]
fn cff_subset_uses_the_fonts_own_encoding() {
    let program = cff(["g1", "g2", "g3", "g4"], Some([1, 2, 3, 4]));
    let pdf = cff_simple(program, None, 1, &[700, 250, 1000, 300]);
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <0102> Tj ET")).unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert_eq!(artwork.paths[0].paint_mode, PdfPaintMode::Fill);
    // The box, then the bar 7 pt further along.
    assert_bounds(&artwork, 0, [21.0, 28.0, 29.0, 37.0]);
}

#[test]
fn cff_curves_are_kept_as_curves() {
    let program = cff(["g1", "g2", "g3", "g4"], Some([1, 2, 3, 4]));
    let pdf = cff_simple(program, None, 1, &[700, 250, 1000, 300]);
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <03> Tj ET")).unwrap();
    // Control points reach y 1000; the cubic peaks at 750.
    assert_bounds(&artwork, 0, [20.0, 30.0, 30.0, 37.5]);
}

#[test]
fn cff_named_encoding_maps_codes_to_glyph_names() {
    // The font's own encoding would put these glyphs elsewhere.
    let program = cff(["A", "eacute", "C", "space"], Some([1, 2, 3, 4]));
    let pdf = cff_simple(program, Some(name("WinAnsiEncoding")), 32, &latin_widths());
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (A \\351) Tj ET")).unwrap();
    // Box at 20, space of 3, then the bar at 30.
    assert_bounds(&artwork, 0, [21.0, 28.0, 32.0, 37.0]);
}

#[test]
fn cff_encoding_differences_choose_glyphs_by_name() {
    let program = cff(["A", "odd.name", "C", "space"], None);
    let encoding = dictionary! {"Differences" => vec![1.into(), name("odd.name"), name("A")]};
    let pdf = cff_simple(program, Some(encoding.into()), 1, &[250, 700]);
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <0102> Tj ET")).unwrap();
    // The bar, then the box 2.5 pt further along.
    assert_bounds(&artwork, 0, [20.0, 28.0, 28.5, 37.0]);
    // Codes outside the differences still use the font's standard encoding.
    let program = cff(["A", "odd.name", "C", "space"], None);
    let encoding = dictionary! {"Differences" => vec![1.into(), name("odd.name")]};
    let pdf = cff_simple(program, Some(encoding.into()), 65, &[700]);
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (A) Tj ET")).unwrap();
    assert_bounds(&artwork, 0, [21.0, 30.0, 26.0, 37.0]);
}

#[test]
fn cff_inside_an_opentype_wrapper_is_read_the_same_way() {
    let mut tables = head_hhea_maxp(GLYPHS.len() as u16);
    tables.push((b"CFF ", cff(["A", "B", "C", "space"], None)));
    let mut pdf = Pdf::new();
    let descriptor = pdf.descriptor(
        NONSYMBOLIC,
        "FontFile3",
        Some("OpenType"),
        sfnt(0x4F54_544F, tables),
    );
    pdf.simple(
        "F1",
        "Type1",
        Some(descriptor),
        Some(name("WinAnsiEncoding")),
        32,
        &latin_widths(),
    );
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (B) Tj ET")).unwrap();
    assert_bounds(&artwork, 0, [20.0, 28.0, 22.0, 35.0]);
}

// ---------------------------------------------------------------------------
// Composite fonts with two-byte identity codes
// ---------------------------------------------------------------------------

fn descendant(
    pdf: &mut Pdf,
    subtype: &str,
    key: &str,
    file_subtype: Option<&str>,
    program: Vec<u8>,
) -> Dictionary {
    let descriptor = pdf.descriptor(SYMBOLIC, key, file_subtype, program);
    dictionary! {
        "Type" => "Font", "Subtype" => Object::Name(subtype.into()),
        "BaseFont" => "AAAAAA+Tiny", "FontDescriptor" => descriptor,
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"), "Supplement" => 0,
        },
    }
}

#[test]
fn composite_truetype_uses_character_identifiers_as_glyph_numbers() {
    let mut pdf = Pdf::new();
    let mut font = descendant(&mut pdf, "CIDFontType2", "FontFile2", None, truetype(&[]));
    font.set("CIDToGIDMap", "Identity");
    font.set("DW", 400);
    font.set(
        "W",
        vec![1.into(), Object::Array(vec![700.into(), 250.into()])],
    );
    pdf.composite("F1", name("Identity-H"), font);
    let artwork =
        parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <000100020001> Tj ET")).unwrap();
    assert_eq!(artwork.paths.len(), 1);
    // Box at 20, bar at 27, box at 29.5.
    assert_bounds(&artwork, 0, [21.0, 28.0, 35.5, 37.0]);
}

#[test]
fn composite_widths_fall_back_to_the_default_and_accept_ranges() {
    for (widths, default, second_box) in [
        // No width entry: the default of 1000 applies.
        (None, None, 30.0),
        (None, Some(400), 24.0),
        // A range form: glyphs 1 to 3 are all 500 wide.
        (Some(vec![1.into(), 3.into(), 500.into()]), Some(400), 25.0),
    ] {
        let mut pdf = Pdf::new();
        let mut font = descendant(&mut pdf, "CIDFontType2", "FontFile2", None, truetype(&[]));
        if let Some(widths) = widths {
            font.set("W", Object::Array(widths));
        }
        if let Some(default) = default {
            font.set("DW", default);
        }
        pdf.composite("F1", name("Identity-H"), font);
        let artwork =
            parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <00010001> Tj ET")).unwrap();
        assert_bounds(&artwork, 0, [21.0, 30.0, second_box + 6.0, 37.0]);
    }
}

#[test]
fn composite_truetype_follows_an_explicit_glyph_map() {
    let mut pdf = Pdf::new();
    // Character 2 is glyph 1 (the box); character 1 is glyph 2 (the bar).
    let map = pdf.stream(dictionary! {}, vec![0, 0, 0, 2, 0, 1]);
    let mut font = descendant(&mut pdf, "CIDFontType2", "FontFile2", None, truetype(&[]));
    font.set("CIDToGIDMap", map);
    pdf.composite("F1", name("Identity-H"), font);
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <0002> Tj ET")).unwrap();
    assert_bounds(&artwork, 0, [21.0, 30.0, 26.0, 37.0]);
}

#[test]
fn composite_cff_maps_character_identifiers_through_the_font() {
    let mut pdf = Pdf::new();
    let program = cff_cid([7, 9, 300, 2]);
    let mut font = descendant(
        &mut pdf,
        "CIDFontType0",
        "FontFile3",
        Some("CIDFontType0C"),
        program,
    );
    font.set("W", vec![7.into(), Object::Array(vec![700.into()])]);
    pdf.composite("F1", name("Identity-H"), font);
    // Character 7 is the box, character 300 the arch.
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td <0007012C> Tj ET")).unwrap();
    assert_bounds(&artwork, 0, [21.0, 30.0, 37.0, 37.5]);
}

// ---------------------------------------------------------------------------
// Type 3: glyphs drawn by small procedures
// ---------------------------------------------------------------------------

/// The box and bar glyphs as drawing procedures in a 1000 unit em.
const BOX_PROCEDURE: &str = "700 0 100 0 600 700 d1 100 0 500 700 re f";
const BAR_PROCEDURE: &str = "250 0 0 -200 200 500 d1 0 -200 200 700 re f";
const RED: PdfRgbColor = PdfRgbColor { r: 255, g: 0, b: 0 };
const BLUE: PdfRgbColor = PdfRgbColor { r: 0, g: 0, b: 255 };
const YELLOW: PdfRgbColor = PdfRgbColor {
    r: 255,
    g: 255,
    b: 0,
};

/// A Type 3 font dictionary. Each glyph is a character code, a glyph name,
/// a width and the procedure that draws it.
fn type3(pdf: &mut Pdf, glyphs: &[(u8, &str, i64, &str)]) -> Dictionary {
    let first = glyphs.iter().map(|glyph| glyph.0).min().unwrap();
    let last = glyphs.iter().map(|glyph| glyph.0).max().unwrap();
    let mut widths = vec![Object::Integer(0); usize::from(last - first) + 1];
    let mut procedures = Dictionary::new();
    let mut differences = Vec::new();
    for (code, glyph, width, procedure) in glyphs {
        let id = pdf.stream(dictionary! {}, procedure.as_bytes().to_vec());
        procedures.set(*glyph, id);
        differences.extend([Object::Integer((*code).into()), name(glyph)]);
        widths[usize::from(code - first)] = (*width).into();
    }
    dictionary! {
        "Type" => "Font", "Subtype" => "Type3",
        "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
        "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
        "CharProcs" => procedures,
        "Encoding" => dictionary! {"Type" => "Encoding", "Differences" => differences},
        "FirstChar" => i64::from(first), "LastChar" => i64::from(last), "Widths" => widths,
    }
}

/// A page whose font F1 is a Type 3 font, after `adjust` has changed it.
fn type3_with(
    glyphs: &[(u8, &str, i64, &str)],
    adjust: impl FnOnce(&mut Pdf, &mut Dictionary),
    content: &str,
) -> Result<PdfArtwork, String> {
    let mut pdf = Pdf::new();
    let mut font = type3(&mut pdf, glyphs);
    adjust(&mut pdf, &mut font);
    let id = pdf.doc.add_object(font);
    pdf.fonts.set("F1", id);
    parse_pdf_artwork(&pdf.finish(content))
}

fn type3_page(glyphs: &[(u8, &str, i64, &str)], content: &str) -> Result<PdfArtwork, String> {
    type3_with(glyphs, |_, _| {}, content)
}

/// A is the box, B the bar and space is blank.
const TYPE3_LATIN: &[(u8, &str, i64, &str)] = &[
    (b' ', "space", 300, "300 0 d0"),
    (b'A', "box", 700, BOX_PROCEDURE),
    (b'B', "bar", 250, BAR_PROCEDURE),
];

fn box_form(pdf: &mut Pdf, content: &str) -> ObjectId {
    pdf.stream(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![(-1000).into(), (-1000).into(), 1000.into(), 1000.into()],
        },
        content.as_bytes().to_vec(),
    )
}

#[test]
fn type3_glyph_procedures_become_shapes_at_the_text_position() {
    let artwork = type3_page(TYPE3_LATIN, "BT /F1 10 Tf 20 30 Td (A) Tj ET").unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert!(artwork.images.is_empty());
    let path = &artwork.paths[0];
    assert_eq!(path.paint_mode, PdfPaintMode::Fill);
    assert_eq!(path.fill_color, Some(BLACK));
    assert_eq!(path.stroke_color, None);
    assert_bounds(&artwork, 0, [21.0, 30.0, 26.0, 37.0]);
}

#[test]
fn type3_width_operators_do_not_disturb_the_dash_operator() {
    // `d0` and `d1` are the only operators with a digit in their name. The
    // dash operator `d` beside them still reads as itself.
    let glyphs = [
        (b'A', "box", 700, "700 0 d0 [] 0 d 1 w 100 0 500 700 re f"),
        (
            b'B',
            "box2",
            700,
            "700 0 0 0 7 7 d1\n[]0 d 100 0 500 700 re f",
        ),
    ];
    let artwork = type3_page(&glyphs, "[] 0 d 1 w BT /F1 10 Tf 20 30 Td (AB) Tj ET").unwrap();
    assert_glyphs(
        &artwork,
        0,
        &[[21.0, 30.0, 26.0, 37.0], [28.0, 30.0, 33.0, 37.0]],
    );
    // Stroke settings never break a filled glyph into dashes.
    let dashed = type3_page(&glyphs, "[2] 0 d BT /F1 10 Tf 20 30 Td (AB) Tj ET").unwrap();
    assert_eq!(dashed.paths, artwork.paths);
}

#[test]
fn type3_letters_of_one_colour_join_into_one_shape() {
    let artwork = type3_page(TYPE3_LATIN, "BT /F1 10 Tf 20 30 Td (AB) Tj (A) Tj ET").unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert_glyphs(
        &artwork,
        0,
        &[
            [21.0, 30.0, 26.0, 37.0],
            [27.0, 28.0, 29.0, 35.0],
            [30.5, 30.0, 35.5, 37.0],
        ],
    );
}

#[test]
fn type3_widths_and_shapes_are_scaled_by_the_font_matrix() {
    // A 100 unit em: the same box, drawn and spaced in units ten times larger.
    let glyphs = [(b'A', "box", 70, "70 0 10 0 60 70 d1 10 0 50 70 re f")];
    let artwork = type3_with(
        &glyphs,
        |_, font| {
            let matrix = [0.01, 0.0, 0.0, 0.01, 0.0, 0.0];
            font.set("FontMatrix", matrix.map(Object::from).to_vec());
        },
        "BT /F1 10 Tf 20 30 Td (AA) Tj ET",
    )
    .unwrap();
    assert_glyphs(
        &artwork,
        0,
        &[[21.0, 30.0, 26.0, 37.0], [28.0, 30.0, 33.0, 37.0]],
    );
    // A matrix that also moves and flips the glyph.
    let artwork = type3_with(
        &glyphs,
        |_, font| {
            let matrix = [0.01, 0.0, 0.0, -0.01, 0.2, 1.0];
            font.set("FontMatrix", matrix.map(Object::from).to_vec());
        },
        "BT /F1 10 Tf 20 30 Td (A) Tj ET",
    )
    .unwrap();
    assert_bounds(&artwork, 0, [23.0, 33.0, 28.0, 40.0]);
}

#[test]
fn type3_text_follows_spacing_scaling_and_rise() {
    let artwork = type3_page(
        TYPE3_LATIN,
        "BT /F1 10 Tf 2 Tc 4 Tw 50 Tz 3 Ts 20 30 Td [(A) -1000 (A A)] TJ ET",
    )
    .unwrap();
    // Each box is 2.5 wide at half scale and advances (7 + 2) / 2. The
    // adjustment adds 5 and the space (3 + 2 + 4) / 2.
    assert_glyphs(
        &artwork,
        0,
        &[
            [20.5, 33.0, 23.0, 40.0],
            [30.0, 33.0, 32.5, 40.0],
            [39.0, 33.0, 41.5, 40.0],
        ],
    );
}

#[test]
fn type3_blank_glyphs_advance_without_drawing() {
    // A procedure that only states its width, and one with nothing in it.
    let glyphs = [
        (b' ', "space", 300, "300 0 d0"),
        (b'!', "empty", 200, ""),
        (b'A', "box", 700, BOX_PROCEDURE),
    ];
    let artwork = type3_page(&glyphs, "BT /F1 10 Tf 20 30 Td (A !A) Tj ET").unwrap();
    assert_glyphs(
        &artwork,
        0,
        &[[21.0, 30.0, 26.0, 37.0], [33.0, 30.0, 38.0, 37.0]],
    );
}

#[test]
fn type3_uncoloured_glyphs_take_the_current_colours() {
    // After `d1` a procedure describes a shape only: colours it sets are
    // ignored and the text colours are used.
    let glyphs = [(
        b'A',
        "box",
        700,
        "700 0 0 0 700 700 d1 1 0 0 rg 0 1 0 RG /DeviceCMYK cs 0 0 0 1 sc \
         100 0 500 700 re f 0 0 m 700 700 l S",
    )];
    let artwork = type3_page(&glyphs, "0 0 1 rg 1 1 0 RG BT /F1 10 Tf 20 30 Td (A) Tj ET").unwrap();
    // A glyph that paints more than once keeps its shapes apart and in order.
    assert_eq!(artwork.paths.len(), 2);
    let fill = &artwork.paths[0];
    assert_eq!(
        (fill.paint_mode, fill.fill_color, fill.stroke_color),
        (PdfPaintMode::Fill, Some(BLUE), None)
    );
    assert_bounds(&artwork, 0, [21.0, 30.0, 26.0, 37.0]);
    let stroke = &artwork.paths[1];
    assert_eq!(
        (stroke.paint_mode, stroke.fill_color, stroke.stroke_color),
        (PdfPaintMode::Stroke, None, Some(YELLOW))
    );
    assert_bounds(&artwork, 1, [20.0, 30.0, 27.0, 37.0]);
}

#[test]
fn type3_coloured_glyphs_set_their_own_colours() {
    // After `d0` a procedure may set colours. Until it does, the text
    // colour applies, and nothing it sets outlives the glyph.
    let glyphs = [(
        b'A',
        "box",
        700,
        "700 0 d0 100 0 500 700 re f 1 0 0 rg 0 0 50 50 re f",
    )];
    let artwork = type3_page(
        &glyphs,
        "0 0 1 rg BT /F1 10 Tf 20 30 Td (A) Tj ET 0 0 5 5 re f",
    )
    .unwrap();
    assert_eq!(artwork.paths.len(), 3);
    assert_eq!(artwork.paths[0].fill_color, Some(BLUE));
    assert_bounds(&artwork, 0, [21.0, 30.0, 26.0, 37.0]);
    assert_eq!(artwork.paths[1].fill_color, Some(RED));
    assert_bounds(&artwork, 1, [20.0, 30.0, 20.5, 30.5]);
    assert_eq!(artwork.paths[2].fill_color, Some(BLUE));
}

#[test]
fn type3_glyphs_ignore_the_stroke_render_modes() {
    // The render mode does not change how a glyph procedure paints.
    let filled = type3_page(TYPE3_LATIN, "BT /F1 10 Tf 20 30 Td (A) Tj ET").unwrap();
    for mode in [1, 2] {
        let artwork = type3_page(
            TYPE3_LATIN,
            &format!("BT /F1 10 Tf {mode} Tr 20 30 Td (A) Tj ET"),
        )
        .unwrap();
        assert_eq!(artwork, filled, "{mode}");
    }
}

#[test]
fn type3_glyph_procedures_use_the_fonts_own_resources() {
    let glyphs = [(b'A', "shape", 700, "700 0 d0 /Shape Do")];
    let build = |own: bool| {
        let mut pdf = Pdf::new();
        let mut font = type3(&mut pdf, &glyphs);
        let page_shape = box_form(&mut pdf, "0 -200 200 700 re f");
        pdf.resources
            .set("XObject", dictionary! {"Shape" => page_shape});
        if own {
            let shape = box_form(&mut pdf, "100 0 500 700 re f");
            font.set(
                "Resources",
                dictionary! {"XObject" => dictionary! {"Shape" => shape}},
            );
        }
        let id = pdf.doc.add_object(font);
        pdf.fonts.set("F1", id);
        parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (A) Tj ET")).unwrap()
    };
    assert_bounds(&build(true), 0, [21.0, 30.0, 26.0, 37.0]);
    // Without its own, the names are looked up where the text is shown.
    assert_bounds(&build(false), 0, [20.0, 28.0, 22.0, 35.0]);
}

#[test]
fn type3_text_is_clipped_like_other_artwork() {
    let artwork = type3_page(
        TYPE3_LATIN,
        "q 0 0 23 100 re W n BT /F1 10 Tf 20 30 Td (A) Tj ET Q",
    )
    .unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert_bounds(&artwork, 0, [21.0, 30.0, 23.0, 37.0]);
    // A clip set inside one glyph ends with that glyph.
    let glyphs = [(
        b'A',
        "box",
        700,
        "700 0 d0 0 0 300 1000 re W n 100 0 500 700 re f",
    )];
    let artwork = type3_page(&glyphs, "BT /F1 10 Tf 20 30 Td (AA) Tj ET").unwrap();
    assert_glyphs(
        &artwork,
        0,
        &[[21.0, 30.0, 23.0, 37.0], [28.0, 30.0, 30.0, 37.0]],
    );
}

#[test]
fn type3_paths_that_are_never_painted_draw_nothing() {
    let glyphs = [(b'A', "box", 700, "700 0 d0 100 0 500 700 re")];
    let drawing = "0 0 10 10 re f";
    let expected = type3_page(&glyphs, drawing).unwrap();
    let artwork = type3_page(
        &glyphs,
        &format!("{drawing} BT /F1 10 Tf 20 30 Td (A) Tj ET"),
    )
    .unwrap();
    assert_eq!(artwork, expected);
}

#[test]
fn type3_hidden_text_is_accepted_only_when_it_draws_nothing() {
    // Scanned pages may carry a hidden text layer in a font of blank glyphs.
    let blank = [(b'A', "blank", 700, "700 0 0 0 0 0 d1")];
    let drawing = "0 0 10 10 re f";
    let expected = type3_page(&blank, drawing).unwrap();
    let hidden = format!("{drawing} BT /F1 10 Tf 3 Tr 20 30 Td (AA) Tj ET");
    assert_eq!(type3_page(&blank, &hidden).unwrap(), expected);
    // Viewers disagree on whether hidden text in such a font is drawn.
    assert_refused(type3_page(TYPE3_LATIN, &hidden));
    // A font that cannot be read may draw something too.
    assert_refused(type3_with(
        &blank,
        |_, font| {
            font.remove(b"FontMatrix");
        },
        &hidden,
    ));
}

#[test]
fn type3_glyph_procedures_that_paint_images_are_refused() {
    for start in ["700 0 d0", "700 0 0 0 700 700 d1"] {
        let procedure = format!("{start} /Picture Do");
        let glyphs = [(b'A', "picture", 700, procedure.as_str())];
        let result = type3_with(
            &glyphs,
            |pdf, font| {
                let image = pdf.stream(
                    dictionary! {
                        "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1,
                        "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8,
                    },
                    vec![0],
                );
                font.set(
                    "Resources",
                    dictionary! {"XObject" => dictionary! {"Picture" => image}},
                );
            },
            "BT /F1 10 Tf 20 30 Td (A) Tj ET",
        );
        assert_refused(result);
    }
    // An image written inside the procedure itself.
    let glyphs = [(
        b'A',
        "picture",
        700,
        "700 0 0 0 8 8 d1 BI /W 8 /H 1 /BPC 1 /IM true ID \x55 EI",
    )];
    assert!(type3_page(&glyphs, "BT /F1 10 Tf 20 30 Td (A) Tj ET").is_err());
}

#[test]
fn type3_glyph_procedures_must_start_with_their_width() {
    for procedure in [
        "100 0 500 700 re f",
        "q 700 0 d0 Q 100 0 500 700 re f",
        "700 0 d0 100 0 500 700 re f 700 0 d0",
        "700 0 d0 700 0 0 0 700 700 d1 100 0 500 700 re f",
    ] {
        let glyphs = [(b'A', "box", 700, procedure)];
        assert_refused(type3_page(&glyphs, "BT /F1 10 Tf 20 30 Td (A) Tj ET"));
    }
    // The wrong number of operands.
    for procedure in [
        "700 d0 100 0 500 700 re f",
        "700 0 0 0 d1 100 0 500 700 re f",
    ] {
        let glyphs = [(b'A', "box", 700, procedure)];
        assert!(type3_page(&glyphs, "BT /F1 10 Tf 20 30 Td (A) Tj ET").is_err());
    }
    // The width operators mean nothing outside a glyph procedure.
    assert_refused(type3_page(TYPE3_LATIN, "700 0 d0 0 0 10 10 re f"));
    let mut pdf = Pdf::new();
    let form = box_form(&mut pdf, "700 0 0 0 700 700 d1 0 0 10 10 re f");
    pdf.resources.set("XObject", dictionary! {"Form" => form});
    assert_refused(parse_pdf_artwork(&pdf.finish("/Form Do")));
}

#[test]
fn type3_glyph_procedures_cannot_show_text() {
    // A glyph drawn with its own font would never finish.
    let show = "BT /F1 10 Tf (A) Tj ET";
    let build = |procedure: &str, through_form: bool| {
        let mut pdf = Pdf::new();
        let glyphs = [(b'A', "loop", 700, procedure)];
        let mut font = type3(&mut pdf, &glyphs);
        let id = pdf.doc.new_object_id();
        let mut resources = dictionary! {"Font" => dictionary! {"F1" => id}};
        if through_form {
            let form = box_form(&mut pdf, show);
            resources.set("XObject", dictionary! {"Form" => form});
        }
        font.set("Resources", resources);
        pdf.doc.objects.insert(id, font.into());
        pdf.fonts.set("F1", id);
        parse_pdf_artwork(&pdf.finish(&format!("0 0 10 10 re f {show}")))
    };
    assert_refused(build(&format!("700 0 d0 {show}"), false));
    assert_refused(build("700 0 d0 /Form Do", true));
    // Text operators that show nothing are refused as well, so a glyph never
    // depends on the text settings around it.
    assert_refused(build("700 0 d0 BT ET 100 0 500 700 re f", false));
}

#[test]
fn type3_characters_without_a_procedure_are_refused() {
    let show = "0 0 10 10 re f BT /F1 10 Tf 20 30 Td (AB) Tj ET";
    // A code the encoding does not name.
    let glyphs = [(b'A', "box", 700, BOX_PROCEDURE)];
    assert_refused(type3_page(&glyphs, show));
    // A name with no procedure.
    assert_refused(type3_with(
        &glyphs,
        |_, font| {
            let differences = vec![65.into(), name("box"), name("missing")];
            font.set("Encoding", dictionary! {"Differences" => differences});
            font.set("LastChar", 66);
            font.set("Widths", vec![700.into(), 700.into()]);
        },
        show,
    ));
    // A procedure that is not a stream.
    assert_refused(type3_with(
        TYPE3_LATIN,
        |_, font| {
            font.set(
                "CharProcs",
                dictionary! {"box" => 7, "bar" => 7, "space" => 7},
            );
        },
        show,
    ));
}

#[test]
fn type3_fonts_missing_what_places_their_glyphs_are_refused() {
    let show = "0 0 10 10 re f BT /F1 10 Tf 20 30 Td (A) Tj ET";
    let zero = [0.0; 6].map(Object::from).to_vec();
    let short = [0.001, 0.0, 0.0, 0.001].map(Object::from).to_vec();
    let adjustments: [(&str, Box<dyn FnOnce(&mut Dictionary)>); 8] = [
        (
            "no matrix",
            Box::new(|font| drop(font.remove(b"FontMatrix"))),
        ),
        ("flat matrix", Box::new(|font| font.set("FontMatrix", zero))),
        (
            "short matrix",
            Box::new(|font| font.set("FontMatrix", short)),
        ),
        (
            "no encoding",
            Box::new(|font| drop(font.remove(b"Encoding"))),
        ),
        (
            "named encoding",
            Box::new(|font| font.set("Encoding", "WinAnsiEncoding")),
        ),
        (
            "no procedures",
            Box::new(|font| drop(font.remove(b"CharProcs"))),
        ),
        ("no widths", Box::new(|font| drop(font.remove(b"Widths")))),
        (
            "no first code",
            Box::new(|font| drop(font.remove(b"FirstChar"))),
        ),
    ];
    for (case, adjust) in adjustments {
        let result = type3_with(TYPE3_LATIN, |_, font| adjust(font), show);
        let error = result.unwrap_err();
        assert!(
            error.starts_with("[pdf_unsupported_operator] "),
            "{case}: {error}"
        );
    }
}

#[test]
fn type3_text_is_charged_against_the_drawing_limits() {
    // 60 operators in each glyph, shown 4,000 times.
    let procedure = format!("700 0 d0 {}", "0 0 m 700 700 l S ".repeat(20));
    let glyphs = [(b'A', "busy", 700, procedure.as_str())];
    let line = format!("({}) Tj ", "A".repeat(1000));
    let started = std::time::Instant::now();
    let error = type3_page(&glyphs, &format!("BT /F1 0.001 Tf {} ET", line.repeat(4))).unwrap_err();
    assert!(error.contains("drawing operation limit"), "{error}");
    assert!(started.elapsed().as_secs() < 20);
}

#[test]
fn type3_fonts_cannot_claim_more_glyphs_than_a_page_may_read() {
    // Eleven fonts that share one table of 100,000 procedures.
    let mut pdf = Pdf::new();
    let procedure = pdf.stream(dictionary! {}, b"0 0 d0".to_vec());
    let mut procedures = Dictionary::new();
    for glyph in 0..100_000 {
        procedures.set(format!("g{glyph}"), procedure);
    }
    procedures.set("box", procedure);
    let procedures = pdf.doc.add_object(procedures);
    let mut content = String::from("BT ");
    for index in 0..11 {
        let mut font = type3(&mut pdf, TYPE3_LATIN);
        font.set("CharProcs", procedures);
        let id = pdf.doc.add_object(font);
        pdf.fonts.set(format!("F{index}"), id);
        content += &format!("/F{index} 10 Tf (A) Tj ");
    }
    let error = parse_pdf_artwork(&pdf.finish(&(content + "ET"))).unwrap_err();
    assert!(error.contains("font glyph limit"), "{error}");
}

// ---------------------------------------------------------------------------
// Type 1: an encrypted program of named glyphs
// ---------------------------------------------------------------------------

/// A Type 1 glyph procedure, written as its numbers and operator names.
fn type1_charstring(source: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for token in source.split_whitespace() {
        if let Ok(number) = token.parse::<i32>() {
            match number {
                -107..=107 => out.push((number + 139) as u8),
                108..=1131 => out.extend([((number - 108) >> 8) as u8 + 247, (number - 108) as u8]),
                -1131..=-108 => {
                    out.extend([((-number - 108) >> 8) as u8 + 251, (-number - 108) as u8]);
                }
                _ => {
                    out.push(255);
                    out.extend(number.to_be_bytes());
                }
            }
            continue;
        }
        let operator: &[u8] = match token {
            "hstem" => &[1],
            "rlineto" => &[5],
            "hlineto" => &[6],
            "vlineto" => &[7],
            "rrcurveto" => &[8],
            "closepath" => &[9],
            "callsubr" => &[10],
            "return" => &[11],
            "hsbw" => &[13],
            "endchar" => &[14],
            "rmoveto" => &[21],
            "seac" => &[12, 6],
            "div" => &[12, 12],
            "callothersubr" => &[12, 16],
            "pop" => &[12, 17],
            "setcurrentpoint" => &[12, 33],
            // Not an operator in any font.
            "nonsense" => &[2],
            _ => panic!("unknown charstring operator {token}"),
        };
        out.extend_from_slice(operator);
    }
    out
}

/// The cipher that hides the private part of a Type 1 font and each glyph.
fn type1_encrypt(plain: &[u8], mut key: u16) -> Vec<u8> {
    [0u8; 4]
        .iter()
        .chain(plain)
        .map(|plain| {
            let cipher = plain ^ (key >> 8) as u8;
            key = (u16::from(cipher).wrapping_add(key))
                .wrapping_mul(52845)
                .wrapping_add(22719);
            cipher
        })
        .collect()
}

/// The built-in encoding of a Type 1 font, from codes to glyph names.
fn type1_encoding(codes: &[(u8, &str)]) -> String {
    let mut out = String::from("256 array\n0 1 255 {1 index exch /.notdef put} for\n");
    for (code, glyph) in codes {
        out += &format!("dup {code} /{glyph} put\n");
    }
    out + "readonly"
}

/// The first four subroutines are the ones every Type 1 font carries for
/// flex and hint changes. The fifth draws the box from its lower left corner.
const TYPE1_SUBROUTINES: [&str; 6] = [
    "3 0 callothersubr pop pop setcurrentpoint return",
    "0 1 callothersubr return",
    "0 2 callothersubr return",
    "return",
    "500 hlineto 1400 2 div vlineto -500 hlineto closepath return",
    // A mistake that no font should carry: a subroutine that calls itself.
    "5 callsubr return",
];

/// The usual glyphs, as Type 1 procedures:
///
/// - `A` is the box, drawn by a subroutine with a division in it.
/// - `B` is the bar, starting from a left sidebearing of 50.
/// - `C` is the arch, one curve peaking at y 750.
/// - `flexed` is an arch with a flat top at y 300, drawn as a flex.
/// - `Aacute` is `A` with `acute` (the bar) placed at 700, 300.
const TYPE1_GLYPHS: &[(&str, &str)] = &[
    (".notdef", "0 500 hsbw endchar"),
    ("A", "0 700 hsbw 100 0 rmoveto 4 callsubr endchar"),
    (
        "B",
        "50 250 hsbw -50 -200 rmoveto 200 hlineto 700 vlineto -200 hlineto closepath endchar",
    ),
    (
        "C",
        "0 1000 hsbw 0 0 rmoveto 0 1000 1000 0 0 -1000 rrcurveto closepath endchar",
    ),
    ("space", "0 300 hsbw endchar"),
    (
        "flexed",
        "0 1000 hsbw 0 0 rmoveto 1 callsubr 500 0 rmoveto 2 callsubr \
         -500 300 rmoveto 2 callsubr 250 0 rmoveto 2 callsubr 250 0 rmoveto 2 callsubr \
         250 0 rmoveto 2 callsubr 250 0 rmoveto 2 callsubr 0 -300 rmoveto 2 callsubr \
         50 1000 0 0 callsubr -1000 hlineto closepath endchar",
    ),
    (
        "acute",
        "0 0 hsbw 0 -200 rmoveto 200 hlineto 700 vlineto -200 hlineto closepath endchar",
    ),
    ("Aacute", "0 700 hsbw 0 700 300 65 194 seac"),
];

const TYPE1_MATRIX: &str = "[0.001 0 0 0.001 0 0]";

/// A Type 1 font program as a PDF embeds it: a readable header, then the
/// encrypted private part, then the fixed trailer.
fn type1_from(matrix: &str, encoding: &str, header: &str, glyphs: &[(&str, &str)]) -> Vec<u8> {
    let mut private = b"dup /Private 8 dict dup begin\n\
        /RD {string currentfile exch readstring pop} executeonly def\n\
        /ND {noaccess def} executeonly def\n\
        /NP {noaccess put} executeonly def\n\
        /BlueValues [] def\n/lenIV 4 def\n"
        .to_vec();
    private.extend(format!("/Subrs {} array\n", TYPE1_SUBROUTINES.len()).bytes());
    for (index, subroutine) in TYPE1_SUBROUTINES.iter().enumerate() {
        let bytes = type1_encrypt(&type1_charstring(subroutine), 4330);
        private.extend(format!("dup {index} {} RD ", bytes.len()).bytes());
        private.extend(bytes);
        private.extend(b" NP\n");
    }
    private.extend(format!("ND\n2 index /CharStrings {} dict dup begin\n", glyphs.len()).bytes());
    for (glyph, procedure) in glyphs {
        let bytes = type1_encrypt(&type1_charstring(procedure), 4330);
        private.extend(format!("/{glyph} {} RD ", bytes.len()).bytes());
        private.extend(bytes);
        private.extend(b" ND\n");
    }
    private.extend(
        b"end\nend\nreadonly put\nnoaccess put\n\
          dup /FontName get exch definefont pop\nmark currentfile closefile\n",
    );
    let mut program = format!(
        "%!PS-AdobeFont-1.0: Tiny 001.000\n12 dict begin\n\
         /FontInfo 1 dict dup begin /FullName (Tiny) readonly def end readonly def\n\
         /FontName /Tiny def\n/PaintType 0 def\n/FontType 1 def\n\
         /FontMatrix {matrix} readonly def\n/Encoding {encoding} def\n\
         /FontBBox {{0 -200 1000 1000}} readonly def\n{header}\n\
         currentdict end\ncurrentfile eexec\n"
    )
    .into_bytes();
    program.extend(type1_encrypt(&private, 55665));
    program.extend(
        format!(
            "\n{}cleartomark\n",
            format!("{}\n", "0".repeat(64)).repeat(8)
        )
        .bytes(),
    );
    program
}

/// The usual Type 1 font. Its own encoding has the space, A, B and C at
/// their Latin codes, the flex glyph at F and the accented A at code 200.
fn type1() -> Vec<u8> {
    let encoding = type1_encoding(&[
        (b' ', "space"),
        (b'A', "A"),
        (b'B', "B"),
        (b'C', "C"),
        (b'F', "flexed"),
        (200, "Aacute"),
    ]);
    type1_from(TYPE1_MATRIX, &encoding, "", TYPE1_GLYPHS)
}

/// Widths for codes 32..=200, matching the usual Type 1 font.
fn type1_widths() -> Vec<i64> {
    let mut widths = vec![0; 169];
    for (code, width) in [(b' ', 300), (b'A', 700), (b'B', 250), (b'C', 1000)] {
        widths[usize::from(code - 32)] = width;
    }
    widths[usize::from(b'F' - 32)] = 1000;
    widths[200 - 32] = 700;
    widths
}

fn type1_simple(program: Vec<u8>, encoding: Option<Object>) -> Pdf {
    let mut pdf = Pdf::new();
    let descriptor = pdf.descriptor(NONSYMBOLIC, "FontFile", None, program);
    pdf.simple(
        "F1",
        "Type1",
        Some(descriptor),
        encoding,
        32,
        &type1_widths(),
    );
    pdf
}

fn type1_page(content: &str) -> Result<PdfArtwork, String> {
    parse_pdf_artwork(&type1_simple(type1(), None).finish(content))
}

fn curve_count(artwork: &PdfArtwork, index: usize) -> usize {
    artwork.paths[index]
        .path
        .subpaths
        .iter()
        .flat_map(|subpath| &subpath.commands)
        .filter(|command| matches!(command, PathCommand::CubicTo { .. }))
        .count()
}

#[test]
fn type1_text_becomes_a_filled_outline_at_the_text_position() {
    let artwork = type1_page("BT /F1 10 Tf 20 30 Td (A) Tj ET").unwrap();
    assert_eq!(artwork.paths.len(), 1);
    let path = &artwork.paths[0];
    assert_eq!(path.paint_mode, PdfPaintMode::Fill);
    assert_eq!(path.fill_color, Some(BLACK));
    assert_eq!(path.stroke_color, None);
    assert!(path.path.subpaths.iter().all(|subpath| subpath.closed));
    assert_bounds(&artwork, 0, [21.0, 30.0, 26.0, 37.0]);
}

#[test]
fn type1_glyphs_start_from_their_sidebearing_and_advance_by_the_pdf_widths() {
    let artwork = type1_page("BT /F1 10 Tf 20 30 Td (AB A) Tj ET").unwrap();
    assert_glyphs(
        &artwork,
        0,
        &[
            [21.0, 30.0, 26.0, 37.0],
            [27.0, 28.0, 29.0, 35.0],
            [33.5, 30.0, 38.5, 37.0],
        ],
    );
}

#[test]
fn type1_curves_are_kept_as_curves() {
    let artwork = type1_page("BT /F1 10 Tf 20 30 Td (C) Tj ET").unwrap();
    assert_eq!(curve_count(&artwork, 0), 1);
    assert_bounds(&artwork, 0, [20.0, 30.0, 30.0, 37.5]);
}

#[test]
fn type1_flex_becomes_two_curves() {
    let artwork = type1_page("BT /F1 10 Tf 20 30 Td (F) Tj ET").unwrap();
    assert_eq!(curve_count(&artwork, 0), 2);
    assert_bounds(&artwork, 0, [20.0, 30.0, 30.0, 33.0]);
}

#[test]
fn type1_accented_letters_are_built_from_two_glyphs() {
    let artwork = type1_page("BT /F1 10 Tf 20 30 Td <C8> Tj ET").unwrap();
    assert_glyphs(
        &artwork,
        0,
        &[[21.0, 30.0, 26.0, 37.0], [27.0, 31.0, 29.0, 38.0]],
    );
}

#[test]
fn type1_outlines_are_scaled_by_the_programs_font_matrix() {
    // A 2000 unit em: the box drawn twice as large in glyph units.
    let glyphs = [
        (".notdef", "0 1000 hsbw endchar"),
        (
            "A",
            "0 1400 hsbw 200 0 rmoveto 1000 hlineto 1400 vlineto -1000 hlineto closepath endchar",
        ),
    ];
    let program = type1_from(
        "[0.0005 0 0 0.0005 0 0]",
        &type1_encoding(&[(b'A', "A")]),
        "",
        &glyphs,
    );
    let pdf = type1_simple(program, None);
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (AA) Tj ET")).unwrap();
    // Widths in the PDF are always in thousandths.
    assert_glyphs(
        &artwork,
        0,
        &[[21.0, 30.0, 26.0, 37.0], [28.0, 30.0, 33.0, 37.0]],
    );
}

#[test]
fn type1_without_a_pdf_encoding_uses_the_programs_own() {
    // A subset with its own code for the box.
    let program = type1_from(
        TYPE1_MATRIX,
        &type1_encoding(&[(33, "A")]),
        "",
        TYPE1_GLYPHS,
    );
    let pdf = type1_simple(program, None);
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (!) Tj ET")).unwrap();
    assert_bounds(&artwork, 0, [20.0 + 1.0, 30.0, 26.0, 37.0]);
    // The standard encoding, named instead of listed.
    let program = type1_from(TYPE1_MATRIX, "StandardEncoding", "", TYPE1_GLYPHS);
    let pdf = type1_simple(program, None);
    let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (B) Tj ET")).unwrap();
    assert_bounds(&artwork, 0, [20.0, 28.0, 22.0, 35.0]);
}

#[test]
fn type1_named_encoding_maps_codes_to_glyph_names() {
    // The program's own encoding would draw the bar for A.
    let program = type1_from(
        TYPE1_MATRIX,
        &type1_encoding(&[(b'A', "B")]),
        "",
        TYPE1_GLYPHS,
    );
    let pdf = type1_simple(program, Some(name("WinAnsiEncoding")));
    let artwork =
        parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (A) Tj <C1> Tj ET")).unwrap();
    // Code C1 is the accented A in the Windows encoding: the box again,
    // then the bar as its accent.
    assert_glyphs(
        &artwork,
        0,
        &[
            [21.0, 30.0, 26.0, 37.0],
            [28.0, 30.0, 33.0, 37.0],
            [34.0, 31.0, 36.0, 38.0],
        ],
    );
}

#[test]
fn type1_encoding_differences_choose_glyphs_by_name() {
    let show = |text: &str| {
        let encoding = dictionary! {"Differences" => vec![65.into(), name("B"), name("flexed")]};
        let pdf = type1_simple(type1(), Some(encoding.into()));
        parse_pdf_artwork(&pdf.finish(&format!("BT /F1 10 Tf 20 30 Td ({text}) Tj ET"))).unwrap()
    };
    assert_bounds(&show("A"), 0, [20.0, 28.0, 22.0, 35.0]);
    assert_bounds(&show("B"), 0, [20.0, 30.0, 30.0, 33.0]);
    // Codes the differences leave alone keep the program's own encoding.
    assert_bounds(&show("C"), 0, [20.0, 30.0, 30.0, 37.5]);
}

#[test]
fn type1_programs_that_cannot_be_read_are_refused() {
    let show = "0 0 10 10 re f BT /F1 10 Tf 20 30 Td (A) Tj ET";
    let good = type1();
    let split = good.windows(5).position(|bytes| bytes == b"eexec").unwrap() + 6;
    let mut wrong_key = good.clone();
    for byte in &mut wrong_key[split..split + 64] {
        *byte ^= 0x5A;
    }
    let programs = [
        ("only a header", b"%!PS-AdobeFont-1.0".to_vec()),
        ("not a font", b"not a font at all".to_vec()),
        ("no private part", good[..split].to_vec()),
        ("cut short", good[..split + 40].to_vec()),
        ("scrambled", wrong_key),
        (
            "no glyphs",
            type1_from(TYPE1_MATRIX, &type1_encoding(&[(b'A', "A")]), "", &[]),
        ),
    ];
    for (case, program) in programs {
        let result = parse_pdf_artwork(&type1_simple(program, None).finish(show));
        let error = result.unwrap_err();
        assert!(
            error.starts_with("[pdf_unsupported_operator] "),
            "{case}: {error}"
        );
    }
    // A Type 1 program under a font of another kind.
    let mut pdf = Pdf::new();
    let descriptor = pdf.descriptor(NONSYMBOLIC, "FontFile", None, type1());
    pdf.simple(
        "F1",
        "TrueType",
        Some(descriptor),
        None,
        32,
        &type1_widths(),
    );
    assert_refused(parse_pdf_artwork(&pdf.finish(show)));
}

#[test]
fn type1_characters_the_font_cannot_draw_are_refused() {
    let show = |text: &str| format!("0 0 10 10 re f BT /F1 10 Tf 20 30 Td {text} Tj ET");
    // A code the program's encoding leaves empty.
    assert_refused(type1_page(&show("(D)")));
    // A name the program does not contain.
    let encoding = dictionary! {"Differences" => vec![65.into(), name("missing")]};
    let pdf = type1_simple(type1(), Some(encoding.into()));
    assert_refused(parse_pdf_artwork(&pdf.finish(&show("(A)"))));
    // The "missing character" glyph, asked for by name.
    let encoding = dictionary! {"Differences" => vec![65.into(), name(".notdef")]};
    let pdf = type1_simple(type1(), Some(encoding.into()));
    assert_refused(parse_pdf_artwork(&pdf.finish(&show("(A)"))));
    // A named encoding with a letter the program lacks.
    let pdf = type1_simple(type1(), Some(name("WinAnsiEncoding")));
    assert_refused(parse_pdf_artwork(&pdf.finish(&show("(D)"))));
    // A program with no encoding of its own.
    let program = type1_from(TYPE1_MATRIX, "bogus", "", TYPE1_GLYPHS);
    let pdf = type1_simple(program, None);
    assert_refused(parse_pdf_artwork(&pdf.finish(&show("(A)"))));
}

#[test]
fn type1_glyph_procedures_that_cannot_be_followed_are_refused() {
    let show = "0 0 10 10 re f BT /F1 10 Tf 20 30 Td (A) Tj ET";
    for procedure in [
        // A subroutine the program does not have.
        "0 700 hsbw 100 0 rmoveto 99 callsubr endchar",
        // An accented letter whose parts are missing.
        "0 700 hsbw 0 700 300 68 69 seac",
        // A subroutine that calls itself.
        "0 700 hsbw 100 0 rmoveto 5 callsubr endchar",
    ] {
        let glyphs = [(".notdef", "0 500 hsbw endchar"), ("A", procedure)];
        let program = type1_from(TYPE1_MATRIX, &type1_encoding(&[(b'A', "A")]), "", &glyphs);
        let result = parse_pdf_artwork(&type1_simple(program, None).finish(show));
        let error = result.unwrap_err();
        assert!(
            error.starts_with("[pdf_unsupported_operator] "),
            "{procedure}: {error}"
        );
    }
}

#[test]
fn type1_stray_bytes_in_a_glyph_are_read_the_way_viewers_read_them() {
    // The common font engine treats a missing number as zero and skips an
    // operator that does not exist. The same reading is used here, so the
    // import matches what a viewer shows for such a font.
    for (procedure, expected) in [
        (
            "0 700 hsbw rmoveto 500 hlineto 700 vlineto -500 hlineto closepath endchar",
            [20.0, 30.0, 25.0, 37.0],
        ),
        (
            "0 700 hsbw 100 0 rmoveto 500 hlineto nonsense 700 vlineto -500 hlineto closepath endchar",
            [21.0, 30.0, 26.0, 37.0],
        ),
    ] {
        let glyphs = [(".notdef", "0 500 hsbw endchar"), ("A", procedure)];
        let program = type1_from(TYPE1_MATRIX, &type1_encoding(&[(b'A', "A")]), "", &glyphs);
        let pdf = type1_simple(program, None);
        let artwork = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (A) Tj ET")).unwrap();
        assert_bounds(&artwork, 0, expected);
    }
}

#[test]
fn type1_fonts_with_blended_masters_are_refused() {
    // A multiple master font draws a blend of several designs. Which blend
    // a PDF means is not certain, so it is not guessed.
    let header = "/BlendAxisTypes [/Weight] def\n/BlendDesignPositions [[0] [1]] def\n\
                  /BlendDesignMap [[[100 0] [900 1]]] def\n/WeightVector [0.75 0.25] def";
    let encoding = type1_encoding(&[(b'A', "A")]);
    let program = type1_from(TYPE1_MATRIX, &encoding, header, TYPE1_GLYPHS);
    let pdf = type1_simple(program, None);
    assert_refused(parse_pdf_artwork(
        &pdf.finish("0 0 10 10 re f BT /F1 10 Tf 20 30 Td (A) Tj ET"),
    ));
}

#[test]
fn a_type1_glyph_with_an_enormous_outline_stops_at_a_limit() {
    // 120,000 line segments in one glyph, going back and forth in place.
    let procedure = format!(
        "0 700 hsbw 0 0 rmoveto {}endchar",
        "500 700 rlineto -500 -700 rlineto ".repeat(60_000)
    );
    let glyphs = [(".notdef", "0 500 hsbw endchar"), ("A", procedure.as_str())];
    let program = type1_from(TYPE1_MATRIX, &type1_encoding(&[(b'A', "A")]), "", &glyphs);
    let pdf = type1_simple(program, None);
    let error = parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf 20 30 Td (A) Tj ET")).unwrap_err();
    assert!(error.contains("text outline limit"), "{error}");
}

// ---------------------------------------------------------------------------
// Refusals: never drop text or draw the wrong letters
// ---------------------------------------------------------------------------

#[test]
fn fonts_that_are_not_embedded_are_refused() {
    // A standard font named only by its name.
    let mut pdf = Pdf::new();
    pdf.simple("F1", "Type1", None, None, 65, &[700]);
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf (A) Tj ET")));
    // A descriptor without a font program.
    let mut pdf = Pdf::new();
    let descriptor = pdf.doc.add_object(dictionary! {
        "Type" => "FontDescriptor", "FontName" => "Tiny", "Flags" => NONSYMBOLIC,
    });
    pdf.simple(
        "F1",
        "TrueType",
        Some(descriptor),
        Some(name("WinAnsiEncoding")),
        65,
        &[700],
    );
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf (A) Tj ET")));
    // A composite font whose descendant has no font program.
    let mut pdf = Pdf::new();
    pdf.composite(
        "F1",
        name("Identity-H"),
        dictionary! {"Type" => "Font", "Subtype" => "CIDFontType2"},
    );
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf <0001> Tj ET")));
}

#[test]
fn font_programs_that_cannot_be_read_are_refused() {
    // Bytes that are not a font at all.
    let mut pdf = Pdf::new();
    let descriptor = pdf.descriptor(SYMBOLIC, "FontFile2", None, b"not a font".to_vec());
    pdf.simple("F1", "TrueType", Some(descriptor), None, 65, &[700]);
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf (A) Tj ET")));
    // A font kind that does not exist.
    let mut pdf = Pdf::new();
    let descriptor = pdf.descriptor(SYMBOLIC, "FontFile2", None, truetype(&[]));
    pdf.simple("F1", "Type9", Some(descriptor), None, 65, &[700]);
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf (A) Tj ET")));
}

#[test]
fn composite_fonts_with_other_character_maps_are_refused() {
    for encoding in ["Identity-V", "UniJIS-UCS2-H", "90ms-RKSJ-H"] {
        let mut pdf = Pdf::new();
        let font = descendant(&mut pdf, "CIDFontType2", "FontFile2", None, truetype(&[]));
        pdf.composite("F1", name(encoding), font);
        assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf <0001> Tj ET")));
    }
    // An embedded character map stream.
    let mut pdf = Pdf::new();
    let font = descendant(&mut pdf, "CIDFontType2", "FontFile2", None, truetype(&[]));
    let map = pdf.stream(
        dictionary! {"Type" => "CMap"},
        b"begincmap endcmap".to_vec(),
    );
    pdf.composite("F1", map.into(), font);
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf <0001> Tj ET")));
}

#[test]
fn characters_the_font_cannot_draw_are_refused() {
    // No glyph for B in the character map.
    let mut pdf = Pdf::new();
    let program = truetype(&[(3, 1, &[(0x41, 1)])]);
    let descriptor = pdf.descriptor(NONSYMBOLIC, "FontFile2", None, program);
    pdf.simple(
        "F1",
        "TrueType",
        Some(descriptor),
        Some(name("WinAnsiEncoding")),
        65,
        &[700, 700],
    );
    assert_refused(parse_pdf_artwork(
        &pdf.finish("0 0 10 10 re f BT /F1 10 Tf (AB) Tj ET"),
    ));
    // A symbolic font with no character map of its own.
    let mut pdf = Pdf::new();
    let descriptor = pdf.descriptor(SYMBOLIC, "FontFile2", None, truetype(&[]));
    pdf.simple("F1", "TrueType", Some(descriptor), None, 1, &[700]);
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf <01> Tj ET")));
    // A glyph name the CFF font does not contain.
    let program = cff(["A", "B", "C", "space"], None);
    let encoding = dictionary! {"Differences" => vec![65.into(), name("missing")]};
    let pdf = cff_simple(program, Some(encoding.into()), 65, &[700]);
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf (A) Tj ET")));
    // A glyph number past the end of a composite font.
    let mut pdf = Pdf::new();
    let font = descendant(&mut pdf, "CIDFontType2", "FontFile2", None, truetype(&[]));
    pdf.composite("F1", name("Identity-H"), font);
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf <0063> Tj ET")));
    // Half a two-byte code.
    let mut pdf = Pdf::new();
    let font = descendant(&mut pdf, "CIDFontType2", "FontFile2", None, truetype(&[]));
    pdf.composite("F1", name("Identity-H"), font);
    assert_refused(parse_pdf_artwork(
        &pdf.finish("BT /F1 10 Tf <000100> Tj ET"),
    ));
    // A simple font without the widths needed to place its glyphs.
    let mut pdf = Pdf::new();
    let program = truetype(&[(3, 1, &[(0x41, 1)])]);
    let descriptor = pdf.descriptor(NONSYMBOLIC, "FontFile2", None, program);
    let id = pdf.doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "TrueType", "FontDescriptor" => descriptor,
        "Encoding" => "WinAnsiEncoding",
    });
    pdf.fonts.set("F1", id);
    assert_refused(parse_pdf_artwork(&pdf.finish("BT /F1 10 Tf (A) Tj ET")));
}

#[test]
fn text_without_a_usable_font_or_text_object_is_refused() {
    for content in [
        // No font chosen.
        "BT 20 30 Td (A) Tj ET",
        // A font name that is not in the page resources.
        "BT /Missing 10 Tf (A) Tj ET",
        // Showing or positioning text outside a text object.
        "/F1 10 Tf (A) Tj",
        "/F1 10 Tf [(A)] TJ",
        "20 30 Td",
        "1 0 0 1 20 30 Tm",
        "T*",
    ] {
        assert_refused(latin(&format!("0 0 10 10 re f {content}")));
    }
}

#[test]
fn malformed_text_objects_and_operands_are_errors() {
    for content in [
        "BT /F1 10 Tf (A) Tj",
        "BT BT ET ET",
        "ET",
        "BT /F1 Tf ET",
        "BT 10 /F1 Tf ET",
        "BT /F1 10 Tf 20 Td ET",
        "BT /F1 10 Tf (A) (A) Tj ET",
        "BT /F1 10 Tf [(A) /Name] TJ ET",
        "BT /F1 10 Tf 8 Tr ET",
        "BT /F1 10 Tf 0.5 Tr ET",
        "BT /F1 10 Tf 1 0 0 1 20 Tm ET",
    ] {
        assert!(
            latin(&format!("0 0 10 10 re f {content}")).is_err(),
            "{content}"
        );
    }
}

#[test]
fn a_font_that_is_chosen_but_never_shown_does_not_block_the_import() {
    let mut pdf = Pdf::new();
    pdf.simple("F1", "Type1", None, None, 65, &[700]);
    let artwork =
        parse_pdf_artwork(&pdf.finish("0 0 10 10 re f BT /F1 10 Tf 20 30 Td ET")).unwrap();
    assert_eq!(artwork.paths.len(), 1);
}
