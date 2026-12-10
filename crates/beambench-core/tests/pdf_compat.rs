//! PDF features that do not change the shapes a laser needs: colour spaces
//! that reduce to a device colour, rendering hints, page crop boxes and form
//! boxes written in an unusual but valid way.
//!
//! Every page here is 200 pt square.
use beambench_core::{PdfArtwork, PdfRgbColor, parse_pdf_artwork};
use lopdf::{Dictionary, Document, Object, Stream, dictionary};

const MM: f64 = 25.4 / 72.0;
const BLACK: PdfRgbColor = PdfRgbColor { r: 0, g: 0, b: 0 };
const WHITE: PdfRgbColor = PdfRgbColor {
    r: 255,
    g: 255,
    b: 255,
};
const RED: PdfRgbColor = PdfRgbColor { r: 255, g: 0, b: 0 };
const GRAY: PdfRgbColor = PdfRgbColor {
    r: 128,
    g: 128,
    b: 128,
};

struct Pdf {
    doc: Document,
    resources: Dictionary,
    /// Entries added to the page dictionary.
    page: Dictionary,
    /// Entries added to the page tree node above the page.
    parent: Dictionary,
}

impl Pdf {
    fn new() -> Self {
        Self {
            doc: Document::with_version("1.5"),
            resources: Dictionary::new(),
            page: Dictionary::new(),
            parent: Dictionary::new(),
        }
    }

    /// An ICC profile stream with `components` channels. Only its dictionary
    /// matters: the profile data itself is never needed.
    fn icc(&mut self, components: i64) -> Object {
        let id = self
            .doc
            .add_object(Stream::new(dictionary! {"N" => components}, vec![0; 8]));
        vec![name("ICCBased"), id.into()].into()
    }

    fn resource(&mut self, kind: &str, name: &str, value: impl Into<Object>) {
        let mut entries = match self.resources.get(kind.as_bytes()) {
            Ok(Object::Dictionary(entries)) => entries.clone(),
            _ => Dictionary::new(),
        };
        entries.set(name, value);
        self.resources.set(kind, entries);
    }

    fn color_space(&mut self, name: &str, value: impl Into<Object>) {
        self.resource("ColorSpace", name, value);
    }

    fn finish(mut self, content: &str) -> Vec<u8> {
        let pages = self.doc.new_object_id();
        let content = self
            .doc
            .add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
        let mut page = dictionary! {
            "Type" => "Page", "Parent" => pages,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
            "Contents" => content, "Resources" => self.resources,
        };
        page.extend(&self.page);
        let page = self.doc.add_object(page);
        let mut parent = dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1};
        parent.extend(&self.parent);
        self.doc.objects.insert(pages, Object::Dictionary(parent));
        let catalog = self
            .doc
            .add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
        self.doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        self.doc.save_to(&mut bytes).unwrap();
        bytes
    }

    fn import(self, content: &str) -> Result<PdfArtwork, String> {
        parse_pdf_artwork(&self.finish(content))
    }
}

fn name(value: &str) -> Object {
    Object::Name(value.into())
}

fn numbers(values: &[f64]) -> Object {
    values
        .iter()
        .map(|value| Object::Real(*value as f32))
        .collect::<Vec<_>>()
        .into()
}

fn plain(content: &str) -> Result<PdfArtwork, String> {
    Pdf::new().import(content)
}

/// Visible bounds in points as [min x, min y, max x, max y].
#[track_caller]
fn assert_bounds(artwork: &PdfArtwork, index: usize, expected: [f64; 4]) {
    let b = artwork.paths[index].path.visual_bounds().unwrap();
    let actual = [b.min.x / MM, b.min.y / MM, b.max.x / MM, b.max.y / MM];
    for (a, e) in actual.iter().zip(expected) {
        assert!((a - e).abs() < 1e-3, "{actual:?} != {expected:?}");
    }
}

/// One square filled after `setup`, in a page that defines `/Cs`.
fn filled(space: impl Into<Object>, setup: &str) -> Result<PdfArtwork, String> {
    let mut pdf = Pdf::new();
    pdf.color_space("Cs", space);
    pdf.import(&format!("{setup} 10 10 50 50 re f"))
}

#[track_caller]
fn assert_fill(result: Result<PdfArtwork, String>, expected: PdfRgbColor) {
    let artwork = result.unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert_eq!(artwork.paths[0].fill_color, Some(expected));
    assert_bounds(&artwork, 0, [10.0, 10.0, 60.0, 60.0]);
}

#[track_caller]
fn assert_color_space_refused(result: Result<PdfArtwork, String>) {
    let error = result.unwrap_err();
    assert!(error.contains("color space"), "{error}");
    assert!(error.contains("RGB"), "{error}");
}

// ---------------------------------------------------------------------------
// Colour spaces
// ---------------------------------------------------------------------------

#[test]
fn a_three_channel_colour_profile_is_read_as_rgb() {
    let mut pdf = Pdf::new();
    let icc = pdf.icc(3);
    pdf.color_space("Cs", icc);
    assert_fill(pdf.import("/Cs cs 1 0 0 sc 10 10 50 50 re f"), RED);
}

#[test]
fn a_one_channel_colour_profile_is_read_as_gray() {
    let mut pdf = Pdf::new();
    let icc = pdf.icc(1);
    pdf.color_space("Cs", icc);
    assert_fill(pdf.import("/Cs cs 0.5 scn 10 10 50 50 re f"), GRAY);
}

#[test]
fn a_four_channel_colour_profile_is_read_as_cmyk() {
    let mut pdf = Pdf::new();
    let icc = pdf.icc(4);
    pdf.color_space("Cs", icc);
    assert_fill(pdf.import("/Cs cs 0 1 1 0 scn 10 10 50 50 re f"), RED);
}

#[test]
fn stroke_colours_use_colour_profiles_too() {
    for set in ["SC", "SCN"] {
        let mut pdf = Pdf::new();
        let icc = pdf.icc(3);
        pdf.color_space("Cs", icc);
        let artwork = pdf
            .import(&format!("/Cs CS 1 0 0 {set} 10 10 m 60 60 l S"))
            .unwrap();
        assert_eq!(artwork.paths[0].stroke_color, Some(RED), "{set}");
        assert_eq!(artwork.paths[0].fill_color, None, "{set}");
    }
}

#[test]
fn calibrated_colour_spaces_are_read_as_their_device_colours() {
    let white = dictionary! {"WhitePoint" => numbers(&[0.9505, 1.0, 1.089])};
    assert_fill(
        filled(
            vec![name("CalRGB"), white.clone().into()],
            "/Cs cs 1 0 0 sc",
        ),
        RED,
    );
    assert_fill(
        filled(vec![name("CalGray"), white.into()], "/Cs cs 0.5 sc"),
        GRAY,
    );
}

#[test]
fn a_resource_may_name_a_device_colour_space() {
    assert_fill(filled(name("DeviceRGB"), "/Cs cs 1 0 0 sc"), RED);
    assert_fill(filled(vec![name("DeviceCMYK")], "/Cs cs 0 1 1 0 sc"), RED);
}

#[test]
fn colour_spaces_may_be_stored_as_separate_objects() {
    let mut pdf = Pdf::new();
    let icc = pdf.icc(3);
    let id = pdf.doc.add_object(icc);
    pdf.color_space("Cs", id);
    assert_fill(pdf.import("/Cs cs 1 0 0 sc 10 10 50 50 re f"), RED);
}

#[test]
fn choosing_a_colour_space_resets_the_colour_to_its_starting_value() {
    // Zero in every channel: black for gray and RGB, no ink at all for CMYK.
    for (components, expected) in [(1, BLACK), (3, BLACK), (4, WHITE)] {
        let mut pdf = Pdf::new();
        let icc = pdf.icc(components);
        pdf.color_space("Cs", icc);
        assert_fill(pdf.import("1 0 0 rg /Cs cs 10 10 50 50 re f"), expected);
    }
}

#[test]
fn a_colour_profile_keeps_its_place_in_the_graphics_state() {
    let mut pdf = Pdf::new();
    let icc = pdf.icc(3);
    pdf.color_space("Cs", icc);
    let artwork = pdf
        .import("/Cs cs 1 0 0 sc q 0.5 g 10 10 50 50 re f Q 100 10 50 50 re f 0 1 1 sc 10 100 50 50 re f")
        .unwrap();
    let colors: Vec<_> = artwork.paths.iter().map(|path| path.fill_color).collect();
    assert_eq!(
        colors,
        [
            Some(GRAY),
            Some(RED),
            Some(PdfRgbColor {
                r: 0,
                g: 255,
                b: 255
            })
        ]
    );
}

#[test]
fn a_form_uses_its_own_colour_spaces() {
    let mut pdf = Pdf::new();
    let icc = pdf.icc(3);
    let form = pdf.doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
            "Resources" => dictionary! {"ColorSpace" => dictionary! {"Inner" => icc}},
        },
        b"/Inner cs 1 0 0 sc 10 10 50 50 re f".to_vec(),
    ));
    pdf.resource("XObject", "Fm", form);
    assert_fill(pdf.import("/Fm Do"), RED);
}

#[test]
fn a_colour_profile_must_have_one_three_or_four_channels() {
    for components in [0, 2, 5] {
        let mut pdf = Pdf::new();
        let icc = pdf.icc(components);
        pdf.color_space("Cs", icc);
        assert_color_space_refused(pdf.import("/Cs cs 10 10 50 50 re f"));
    }
    // No channel count at all.
    let mut pdf = Pdf::new();
    let id = pdf.doc.add_object(Stream::new(dictionary! {}, vec![0; 8]));
    pdf.color_space("Cs", vec![name("ICCBased"), id.into()]);
    assert_color_space_refused(pdf.import("/Cs cs 10 10 50 50 re f"));
    // The profile is not a stream.
    assert_color_space_refused(filled(
        vec![name("ICCBased"), dictionary! {"N" => 3}.into()],
        "/Cs cs",
    ));
}

#[test]
fn a_colour_profile_whose_numbers_are_not_device_colours_is_refused() {
    // The fallback space says the three numbers are not red, green and blue.
    let lab: Object = vec![
        name("Lab"),
        dictionary! {"WhitePoint" => numbers(&[0.9505, 1.0, 1.089])}.into(),
    ]
    .into();
    for (key, value) in [
        ("Alternate", lab),
        ("Alternate", name("DeviceCMYK")),
        ("Range", numbers(&[0.0, 1.0, -100.0, 100.0, -100.0, 100.0])),
    ] {
        let mut pdf = Pdf::new();
        let mut dict = dictionary! {"N" => 3};
        dict.set(key, value);
        let id = pdf.doc.add_object(Stream::new(dict, vec![0; 8]));
        pdf.color_space("Cs", vec![name("ICCBased"), id.into()]);
        assert_color_space_refused(pdf.import("/Cs cs 1 0 0 sc 10 10 50 50 re f"));
    }
    // A matching fallback and the default range change nothing.
    let mut pdf = Pdf::new();
    let dict = dictionary! {
        "N" => 3, "Alternate" => "DeviceRGB",
        "Range" => numbers(&[0.0, 1.0, 0.0, 1.0, 0.0, 1.0]),
    };
    let id = pdf.doc.add_object(Stream::new(dict, vec![0; 8]));
    pdf.color_space("Cs", vec![name("ICCBased"), id.into()]);
    assert_fill(pdf.import("/Cs cs 1 0 0 sc 10 10 50 50 re f"), RED);
}

#[test]
fn colour_spaces_that_need_conversion_are_still_refused() {
    let white = dictionary! {"WhitePoint" => numbers(&[0.9505, 1.0, 1.089])};
    let tint = dictionary! {
        "FunctionType" => 2, "Domain" => numbers(&[0.0, 1.0]), "N" => 1,
        "C0" => numbers(&[0.0, 0.0, 0.0, 0.0]), "C1" => numbers(&[0.0, 1.0, 1.0, 0.0]),
    };
    let spaces: Vec<(&str, Object)> = vec![
        ("Lab", vec![name("Lab"), white.into()].into()),
        (
            "Indexed",
            vec![
                name("Indexed"),
                name("DeviceRGB"),
                1.into(),
                Object::string_literal(vec![0, 0, 0, 255, 0, 0]),
            ]
            .into(),
        ),
        (
            "Separation",
            vec![
                name("Separation"),
                name("Spot"),
                name("DeviceCMYK"),
                tint.clone().into(),
            ]
            .into(),
        ),
        (
            "DeviceN",
            vec![
                name("DeviceN"),
                vec![name("Spot")].into(),
                name("DeviceCMYK"),
                tint.into(),
            ]
            .into(),
        ),
        ("Pattern", vec![name("Pattern")].into()),
        ("a number", 3.into()),
        ("an empty list", Vec::<Object>::new().into()),
    ];
    for (label, space) in spaces {
        let error = filled(space, "/Cs cs 1 sc").unwrap_err();
        assert!(error.contains("color space"), "{label}: {error}");
    }
    // Named directly, or not defined at all.
    assert_color_space_refused(plain("/Pattern cs 10 10 50 50 re f"));
    assert_color_space_refused(plain("/Missing cs 10 10 50 50 re f"));
}

#[test]
fn a_colour_needs_one_number_for_each_channel() {
    let mut pdf = Pdf::new();
    let icc = pdf.icc(3);
    pdf.color_space("Cs", icc);
    assert!(pdf.import("/Cs cs 1 0 sc 10 10 50 50 re f").is_err());
    let mut pdf = Pdf::new();
    let icc = pdf.icc(3);
    pdf.color_space("Cs", icc);
    assert!(pdf.import("/Cs cs /P0 scn 10 10 50 50 re f").is_err());
}

fn image(color_space: impl Into<Object>, bytes: Vec<u8>) -> Stream {
    Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1,
            "ColorSpace" => color_space.into(), "BitsPerComponent" => 8,
        },
        bytes,
    )
}

#[track_caller]
fn assert_pixel(pdf: Pdf, expected: [u8; 3]) {
    let artwork = pdf.import("q 50 0 0 50 10 10 cm /Im Do Q").unwrap();
    assert_eq!(artwork.images.len(), 1);
    let decoded = image::load_from_memory(&artwork.images[0].png)
        .unwrap()
        .to_rgba8();
    assert_eq!(decoded.get_pixel(0, 0).0[..3], expected);
}

#[test]
fn images_may_use_colour_profiles() {
    for (components, bytes, expected) in [
        (3, vec![255, 0, 0], [255, 0, 0]),
        (1, vec![128], [128, 128, 128]),
        (4, vec![0, 255, 255, 0], [255, 0, 0]),
    ] {
        let mut pdf = Pdf::new();
        let icc = pdf.icc(components);
        let id = pdf.doc.add_object(image(icc, bytes));
        pdf.resource("XObject", "Im", id);
        assert_pixel(pdf, expected);
    }
    // A calibrated space, stored as a separate object.
    let mut pdf = Pdf::new();
    let space = pdf.doc.add_object(Object::Array(vec![
        name("CalRGB"),
        dictionary! {"WhitePoint" => numbers(&[0.9505, 1.0, 1.089])}.into(),
    ]));
    let id = pdf.doc.add_object(image(space, vec![255, 0, 0]));
    pdf.resource("XObject", "Im", id);
    assert_pixel(pdf, [255, 0, 0]);
}

#[test]
fn images_in_other_colour_spaces_are_still_refused() {
    let mut pdf = Pdf::new();
    let indexed: Object = vec![
        name("Indexed"),
        name("DeviceRGB"),
        1.into(),
        Object::string_literal(vec![0, 0, 0, 255, 0, 0]),
    ]
    .into();
    let id = pdf.doc.add_object(image(indexed, vec![1]));
    pdf.resource("XObject", "Im", id);
    let error = pdf.import("q 50 0 0 50 10 10 cm /Im Do Q").unwrap_err();
    assert!(error.contains("image color space"), "{error}");
}

// ---------------------------------------------------------------------------
// Rendering hints
// ---------------------------------------------------------------------------

#[test]
fn rendering_hints_do_not_change_the_artwork() {
    let expected = plain("1 0 0 rg 10 10 50 50 re f").unwrap();
    for hints in [
        "1 i",
        "0 i",
        "100 i",
        "/Perceptual ri",
        "/RelativeColorimetric ri",
        "/AbsoluteColorimetric ri",
        "/Saturation ri",
        "BX EX",
    ] {
        let artwork = plain(&format!("{hints} 1 0 0 rg 10 10 50 50 re f")).unwrap();
        assert_eq!(artwork.paths, expected.paths, "{hints}");
    }
    let artwork = plain("BX 1 0 0 rg 10 10 50 50 re f EX").unwrap();
    assert_eq!(artwork.paths, expected.paths);
}

#[test]
fn malformed_rendering_hints_are_errors() {
    for hints in [
        "i",
        "/Name i",
        "101 i",
        "-1 i",
        "1 2 i",
        "ri",
        "1 ri",
        "/Unknown ri",
        "1 BX",
        "1 EX",
    ] {
        assert!(
            plain(&format!("{hints} 10 10 50 50 re f")).is_err(),
            "{hints}"
        );
    }
}

#[test]
fn unknown_operators_are_refused_even_where_a_viewer_may_skip_them() {
    let error = plain("BX /Sh sh EX 10 10 50 50 re f").unwrap_err();
    assert!(error.starts_with("[pdf_unsupported_operator] "), "{error}");
}

#[test]
fn overprint_does_not_change_the_artwork() {
    let expected = plain("1 0 0 rg 10 10 50 50 re f").unwrap();
    for key in ["OP", "op"] {
        let mut pdf = Pdf::new();
        let mut state = dictionary! {"Type" => "ExtGState", "OPM" => 1};
        state.set(key, true);
        pdf.resource("ExtGState", "Gs", state);
        let artwork = pdf.import("/Gs gs 1 0 0 rg 10 10 50 50 re f").unwrap();
        assert_eq!(artwork.paths, expected.paths, "{key}");
    }
    // The setting must still be a true or false value.
    let mut pdf = Pdf::new();
    pdf.resource("ExtGState", "Gs", dictionary! {"op" => 1});
    assert!(pdf.import("/Gs gs 10 10 50 50 re f").is_err());
}

// ---------------------------------------------------------------------------
// Page and form boxes
// ---------------------------------------------------------------------------

fn boxed(values: [f64; 4]) -> Object {
    numbers(&values)
}

#[test]
fn a_crop_box_that_shows_the_whole_page_is_accepted() {
    let expected = plain("10 10 50 50 re f").unwrap();
    for crop in [
        [0.0, 0.0, 200.0, 200.0],
        // Corners in the other order.
        [200.0, 200.0, 0.0, 0.0],
        // Larger than the page, which shows no more than the page.
        [-10.0, -10.0, 300.0, 300.0],
        // Rounded differently from the page size.
        [0.0, 0.0, 200.004, 199.996],
    ] {
        let mut pdf = Pdf::new();
        pdf.page.set("CropBox", boxed(crop));
        let artwork = pdf.import("10 10 50 50 re f").unwrap();
        assert_eq!(artwork.paths, expected.paths, "{crop:?}");
        assert_eq!(artwork.page_to_canvas, expected.page_to_canvas, "{crop:?}");
    }
}

/// Three squares: one inside the middle of the page, one across its upper
/// right edge and one in the far corner.
const SQUARES: &str = "60 60 40 40 re f 120 120 60 60 re f 160 20 30 30 re f";

#[test]
fn a_crop_box_shows_only_its_part_of_the_page() {
    for crop in [[50.0, 50.0, 150.0, 150.0], [150.0, 150.0, 50.0, 50.0]] {
        let mut pdf = Pdf::new();
        pdf.page.set("CropBox", boxed(crop));
        let artwork = pdf.import(SQUARES).unwrap();
        // The square in the far corner is outside the crop.
        assert_eq!(artwork.paths.len(), 2, "{crop:?}");
        assert_bounds(&artwork, 0, [60.0, 60.0, 100.0, 100.0]);
        // The square across the edge is cut off there.
        assert_bounds(&artwork, 1, [120.0, 120.0, 150.0, 150.0]);
        // The top left corner of the crop becomes the corner of the import.
        let corner = artwork.page_to_canvas;
        assert!((corner.tx + 50.0 * MM).abs() < 1e-9, "{corner:?}");
        assert!((corner.ty - 150.0 * MM).abs() < 1e-9, "{corner:?}");
    }
}

#[test]
fn a_crop_box_cannot_show_more_than_the_page() {
    let mut pdf = Pdf::new();
    pdf.page.set("CropBox", boxed([100.0, 100.0, 300.0, 300.0]));
    let artwork = pdf.import(SQUARES).unwrap();
    assert_eq!(artwork.paths.len(), 1);
    assert_bounds(&artwork, 0, [120.0, 120.0, 180.0, 180.0]);
    let corner = artwork.page_to_canvas;
    assert!((corner.tx + 100.0 * MM).abs() < 1e-9, "{corner:?}");
    assert!((corner.ty - 200.0 * MM).abs() < 1e-9, "{corner:?}");
}

#[test]
fn a_crop_box_on_the_page_tree_applies_unless_the_page_has_its_own() {
    let mut pdf = Pdf::new();
    pdf.parent.set("CropBox", boxed([50.0, 50.0, 150.0, 150.0]));
    assert_eq!(pdf.import(SQUARES).unwrap().paths.len(), 2);

    // The page's own box replaces the inherited one.
    let mut pdf = Pdf::new();
    pdf.parent.set("CropBox", boxed([50.0, 50.0, 150.0, 150.0]));
    pdf.page.set("CropBox", boxed([0.0, 0.0, 200.0, 200.0]));
    assert_eq!(pdf.import(SQUARES).unwrap().paths.len(), 3);
}

#[test]
fn a_crop_box_that_shows_nothing_is_an_error() {
    for crop in [
        // Beside the page.
        [300.0, 0.0, 400.0, 200.0],
        // No width, no height.
        [50.0, 50.0, 50.0, 150.0],
        [50.0, 50.0, 150.0, 50.0],
    ] {
        let mut pdf = Pdf::new();
        pdf.page.set("CropBox", boxed(crop));
        let error = pdf.import(SQUARES).unwrap_err();
        assert!(error.contains("CropBox"), "{crop:?}: {error}");
    }
    // A crop that holds no artwork leaves nothing to import.
    let mut pdf = Pdf::new();
    pdf.page.set("CropBox", boxed([0.0, 100.0, 50.0, 200.0]));
    let error = pdf.import(SQUARES).unwrap_err();
    assert!(error.contains("No artwork"), "{error}");
}

#[test]
fn pictures_are_cropped_with_the_page() {
    let mut pdf = Pdf::new();
    let id = pdf.doc.add_object(image("DeviceRGB", vec![255, 0, 0]));
    pdf.resource("XObject", "Im", id);
    pdf.page.set("CropBox", boxed([50.0, 50.0, 150.0, 150.0]));
    let artwork = pdf.import("q 100 0 0 100 100 100 cm /Im Do Q").unwrap();
    let clip = artwork.images[0]
        .clip
        .as_ref()
        .unwrap()
        .visual_bounds()
        .unwrap();
    let clip = [
        clip.min.x / MM,
        clip.min.y / MM,
        clip.max.x / MM,
        clip.max.y / MM,
    ];
    for (a, e) in clip.iter().zip([100.0, 100.0, 150.0, 150.0]) {
        assert!((a - e).abs() < 1e-3, "{clip:?}");
    }
}

#[test]
fn a_rotated_page_is_still_refused() {
    let mut pdf = Pdf::new();
    pdf.page.set("Rotate", 90);
    let error = pdf.import(SQUARES).unwrap_err();
    assert!(
        error.starts_with("[pdf_page_geometry_unsupported] "),
        "{error}"
    );
    assert!(!error.contains("crop"), "{error}");
}

#[test]
fn a_malformed_crop_box_is_an_error() {
    for crop in [
        numbers(&[0.0, 0.0, 200.0]),
        name("None"),
        vec![name("a"), name("b"), name("c"), name("d")].into(),
    ] {
        let mut pdf = Pdf::new();
        pdf.page.set("CropBox", crop);
        let error = pdf.import("10 10 50 50 re f").unwrap_err();
        assert!(!error.starts_with('['), "{error}");
    }
}

fn form_with_box(bbox: [f64; 4]) -> Result<PdfArtwork, String> {
    let mut pdf = Pdf::new();
    let form = pdf.doc.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => boxed(bbox)},
        b"0 0 100 100 re f".to_vec(),
    ));
    pdf.resource("XObject", "Fm", form);
    pdf.import("/Fm Do")
}

#[test]
fn a_form_box_may_name_its_corners_in_any_order() {
    for bbox in [
        [20.0, 30.0, 60.0, 80.0],
        [20.0, 80.0, 60.0, 30.0],
        [60.0, 30.0, 20.0, 80.0],
        [60.0, 80.0, 20.0, 30.0],
    ] {
        let artwork = form_with_box(bbox).unwrap();
        assert_eq!(artwork.paths.len(), 1, "{bbox:?}");
        // The form's content is clipped to the box.
        assert_bounds(&artwork, 0, [20.0, 30.0, 60.0, 80.0]);
    }
}

#[test]
fn a_form_box_without_area_is_still_an_error() {
    for bbox in [[20.0, 30.0, 20.0, 80.0], [20.0, 30.0, 60.0, 30.0]] {
        let error = form_with_box(bbox).unwrap_err();
        assert!(error.contains("bounding box"), "{bbox:?}: {error}");
    }
}
