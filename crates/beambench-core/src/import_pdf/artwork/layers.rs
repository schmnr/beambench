//! The layers of a PDF, which the format calls optional content.
//!
//! Artwork can be on a named layer, and a viewer leaves out every layer that
//! is switched off when the file opens. What decides that is read here; what
//! cannot be worked out for certain is refused.
use super::*;
use lopdf::{Dictionary, ObjectId, decode_text_string};
use std::collections::HashMap;
use std::rc::Rc;

/// The longest name a layer can have in Beam Bench, in characters.
const NAME_LIMIT: usize = 200;
const NAME_BYTES: usize = 1024;
/// How many layers one piece of artwork can go by at once.
const MEMBER_LIMIT: usize = 1024;
/// How many entries of the file's lists of layers are looked at in all. Each
/// list can be gone through once for every entry of another.
const WORK_LIMIT: usize = 1_000_000;

const UNKNOWN: &str = "PDF optional-content artwork is on a layer this file does not describe clearly. Export the PDF again without layers.";
const FORMULA: &str = "PDF optional-content artwork goes by a rule that cannot be preserved. Export the PDF again without layers.";

#[derive(Clone)]
struct Layer {
    name: Option<Rc<str>>,
    // If the file gives conflicting instructions, neither state is
    // certain. Hiding the layer must not reveal artwork conditional on OFF.
    on: bool,
    off: bool,
}

/// The layers that are switched off and so hide artwork, taken as one.
type HiddenBy = Rc<[ObjectId]>;

/// Where artwork is drawn: the layer that names it and, if a viewer would
/// not show it, the innermost layers that hide it.
struct Place {
    name: Option<Rc<str>>,
    hidden_by: Option<HiddenBy>,
}

#[derive(Default)]
pub(super) struct Layers {
    known: HashMap<ObjectId, Layer>,
    /// Every marked part of the page that is open, outermost first. One that
    /// is not a layer repeats the place it is in, `None` outside every layer.
    open: Vec<Option<Rc<Place>>>,
    /// Layers that are switched off and had artwork.
    hidden: HashSet<HiddenBy>,
    /// What is left of `WORK_LIMIT`.
    work: usize,
}

impl Layers {
    /// The file's layers, as they are when it opens. If its list of them is
    /// damaged there are none, and a page that uses one is turned away: a guess
    /// could bring in artwork that the file hides.
    pub(super) fn read(doc: &Document) -> Self {
        Self {
            known: known(doc).unwrap_or_default(),
            work: WORK_LIMIT,
            ..Self::default()
        }
    }

    /// Start a marked part of the page that is not a layer.
    pub(super) fn enter_tag(&mut self) {
        self.open.push(self.current().cloned());
    }

    /// Start the layer that `target` refers to: one layer, or several at once.
    pub(super) fn enter(&mut self, doc: &Document, target: Option<&Object>) -> Result<(), String> {
        let (id, object) = target
            .and_then(|target| doc.dereference(target).ok())
            .ok_or(UNKNOWN)?;
        let (layer, members) = match id.and_then(|id| Some((id, self.known.get(&id)?))) {
            Some((id, layer)) => (layer.clone(), vec![id]),
            None => match object.as_dict() {
                Ok(dict) if dict.has_type(b"OCMD") => self.membership(doc, dict)?,
                _ => return Err(UNKNOWN.into()),
            },
        };
        let round = self.current();
        let place = Place {
            name: layer.name.or_else(|| round?.name.clone()),
            hidden_by: if layer.on {
                round.and_then(|round| round.hidden_by.clone())
            } else {
                Some(members.into())
            },
        };
        self.open.push(Some(Rc::new(place)));
        Ok(())
    }

    /// Several layers taken as one, by the rule the file gives for them.
    fn membership(
        &mut self,
        doc: &Document,
        dict: &Dictionary,
    ) -> Result<(Layer, Vec<ObjectId>), String> {
        if entry(doc, dict, b"VE")?.is_some() {
            return Err(FORMULA.into());
        }
        let listed = match (dict.get(b"OCGs"), entry(doc, dict, b"OCGs")?) {
            (_, Some(Object::Array(listed))) => listed,
            (Ok(one), Some(_)) => std::slice::from_ref(one),
            _ => &[],
        };
        if listed.len() > MEMBER_LIMIT || charge(&mut self.work, listed.len(), "layer").is_err() {
            return Err(FORMULA.into());
        }
        let mut members = Vec::new();
        for layer in listed {
            match doc.dereference(layer) {
                Ok((Some(id), _)) if self.known.contains_key(&id) => members.push(id),
                // A layer that was deleted from the file has no say.
                Ok((_, Object::Null)) | Err(lopdf::Error::ObjectNotFound(_)) => {}
                _ => return Err(UNKNOWN.into()),
            }
        }
        let on = |id: &ObjectId| self.known[id].on;
        let off = |id: &ObjectId| self.known[id].off;
        let rule = entry(doc, dict, b"P")?.map_or(Ok(b"AnyOn".as_slice()), Object::as_name);
        let (shows, theirs) = match rule {
            Ok(b"AnyOn") => (members.iter().any(on), true),
            Ok(b"AllOn") => (members.iter().all(on), true),
            // Artwork that shows because a layer is off is not on that layer.
            Ok(b"AnyOff") => (members.iter().any(off), false),
            Ok(b"AllOff") => (members.iter().all(off), false),
            _ => return Err(FORMULA.into()),
        };
        let name = match members.as_slice() {
            [only] if theirs => self.known[only].name.clone(),
            _ => None,
        };
        let on = shows || members.is_empty();
        Ok((Layer { name, on, off: !on }, members))
    }

    fn current(&self) -> Option<&Rc<Place>> {
        self.open.last()?.as_ref()
    }

    /// How many parts are open, to pass to `leave` and `close`.
    pub(super) fn depth(&self) -> usize {
        self.open.len()
    }

    /// Whether `leave` would end a layer.
    pub(super) fn ends_layer(&self, depth: usize) -> bool {
        if self.open.len() <= depth {
            return false;
        }
        let round = self.open[..self.open.len() - 1].last();
        match (self.current(), round.and_then(Option::as_ref)) {
            (Some(last), Some(round)) => !Rc::ptr_eq(last, round),
            (last, _) => last.is_some(),
        }
    }

    /// End the last part. An end without a start, which some files have,
    /// does not reach what was open before `depth`.
    pub(super) fn leave(&mut self, depth: usize) {
        if self.open.len() > depth {
            self.open.pop();
        }
    }

    pub(super) fn close(&mut self, depth: usize) {
        self.open.truncate(depth);
    }

    /// Whether a viewer shows what is drawn now. If not, whatever is about to
    /// be drawn counts as left out.
    pub(super) fn leave_out(&mut self) -> bool {
        let hidden_by = self.hidden_by();
        let hidden = hidden_by.is_some();
        self.hidden.extend(hidden_by);
        hidden
    }

    /// The layers that hide what is drawn now, `None` if a viewer shows it.
    pub(super) fn hidden_by(&self) -> Option<HiddenBy> {
        self.current().and_then(|place| place.hidden_by.clone())
    }

    /// Count artwork that `by` hides as left out.
    pub(super) fn count_hidden(&mut self, by: HiddenBy) {
        self.hidden.insert(by);
    }

    pub(super) fn hidden(&self) -> usize {
        self.hidden.len()
    }

    /// Put the paths drawn since the last call on their layer, or take them
    /// back off the page if a viewer would not show them.
    pub(super) fn place(&mut self, output: &mut PdfArtwork) {
        if output.paths.len() == output.layer_names.len() {
            return;
        }
        if self.leave_out() {
            output.paths.truncate(output.layer_names.len());
        } else {
            let name = self.current().and_then(|place| place.name.as_deref());
            output
                .layer_names
                .resize(output.paths.len(), name.map(str::to_owned));
        }
    }
}

/// Every layer in the file's own list, and whether it is on.
fn known(doc: &Document) -> Result<HashMap<ObjectId, Layer>, String> {
    let mut known = HashMap::new();
    let catalog = doc.catalog().map_err(|e| e.to_string())?;
    let Some(properties) = dictionary(doc, catalog, b"OCProperties")? else {
        return Ok(known);
    };
    let config = dictionary(doc, properties, b"D")?.ok_or(UNKNOWN)?;
    let on = match entry(doc, config, b"BaseState")?.map(Object::as_name) {
        None | Some(Ok(b"ON")) => true,
        Some(Ok(b"OFF")) => false,
        _ => return Err(UNKNOWN.into()),
    };
    for id in references(doc, properties, b"OCGs")? {
        // A rule for several layers is not a layer, even if it is listed as one.
        if let Ok(layer) = doc.get_dictionary(id)
            && !layer.has_type(b"OCMD")
        {
            let name = || name(doc, layer);
            known.entry(id).or_insert_with(|| Layer {
                name: name(),
                on,
                off: !on,
            });
        }
    }
    let enabled: HashSet<_> = references(doc, config, b"ON")?.into_iter().collect();
    for id in &enabled {
        if let Some(layer) = known.get_mut(id) {
            layer.on = true;
            layer.off = false;
        }
    }
    for id in references(doc, config, b"OFF")? {
        if let Some(layer) = known.get_mut(&id) {
            layer.on = false;
            layer.off = !enabled.contains(&id);
        }
    }
    // A layer can also say itself that it is not for the screen, such as one
    // that is only for print. Some viewers follow that, others only if the file
    // asks for it. A layer that any of them switches off stays out.
    known.retain(|id, layer| {
        match view_state(doc, *id) {
            Ok(Some(b"OFF")) => layer.on = false,
            Ok(Some(b"ON")) => layer.off = false,
            Ok(_) => {}
            Err(_) => return false,
        }
        true
    });
    // If the file does ask, a layer has to give a clear answer.
    let mut work = WORK_LIMIT;
    for asked in array(doc, config, b"AS")? {
        let asked = doc
            .dereference(asked)
            .and_then(|(_, asked)| asked.as_dict());
        let asked = asked.map_err(|e| e.to_string())?;
        match entry(doc, asked, b"Event")?.map(Object::as_name) {
            Some(Ok(b"View")) => {}
            Some(Ok(_)) => continue,
            _ => return Err(UNKNOWN.into()),
        }
        let listed = array(doc, asked, b"Category")?;
        charge(&mut work, listed.len(), "layer")?;
        let mut uses = HashSet::new();
        for used in listed {
            let used = doc.dereference(used).and_then(|(_, used)| used.as_name());
            uses.insert(used.map_err(|e| e.to_string())?);
        }
        let layers = references(doc, asked, b"OCGs")?;
        charge(&mut work, layers.len(), "layer")?;
        for id in layers {
            if let Some(layer) = known.get_mut(&id)
                && !apply_usage(doc, id, &uses, layer)?
            {
                known.remove(&id);
            }
        }
    }
    Ok(known)
}

/// Whether a layer says clearly if it is for the screen, going by the uses the
/// file asks about. It does not if that depends on who looks at it, and how.
fn apply_usage(
    doc: &Document,
    id: ObjectId,
    uses: &HashSet<&[u8]>,
    layer_state: &mut Layer,
) -> Result<bool, String> {
    let layer = doc.get_dictionary(id).map_err(|e| e.to_string())?;
    let Some(usage) = dictionary(doc, layer, b"Usage")? else {
        return Ok(true);
    };
    let viewer: [&[u8]; 3] = [b"Zoom", b"Language", b"User"];
    if viewer
        .iter()
        .any(|key| uses.contains(key) && usage.has(key))
    {
        return Ok(false);
    }
    for (category, key) in [
        (b"View".as_slice(), b"ViewState".as_slice()),
        (b"Print", b"PrintState"),
        (b"Export", b"ExportState"),
    ] {
        if !uses.contains(category) || !usage.has(category) {
            continue;
        }
        let Some(rule) = dictionary(doc, usage, category)? else {
            return Ok(false);
        };
        match entry(doc, rule, key)?.map(Object::as_name) {
            Some(Ok(b"ON")) => layer_state.off = false,
            Some(Ok(b"OFF")) => layer_state.on = false,
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// What a layer says itself about being on a screen, `ON` or `OFF`.
fn view_state(doc: &Document, id: ObjectId) -> Result<Option<&[u8]>, String> {
    let layer = doc.get_dictionary(id).map_err(|e| e.to_string())?;
    let Some(usage) = dictionary(doc, layer, b"Usage")? else {
        return Ok(None);
    };
    let Some(view) = dictionary(doc, usage, b"View")? else {
        return Ok(None);
    };
    let state = entry(doc, view, b"ViewState")?;
    Ok(state.and_then(|state| state.as_name().ok()))
}

/// What an entry holds or refers to, `None` if the file leaves it out.
fn entry<'a>(
    doc: &'a Document,
    dict: &'a Dictionary,
    key: &[u8],
) -> Result<Option<&'a Object>, String> {
    let Ok(value) = dict.get(key) else {
        return Ok(None);
    };
    match doc.dereference(value) {
        Ok((_, Object::Null)) | Err(lopdf::Error::ObjectNotFound(_)) => Ok(None),
        Ok((_, value)) => Ok(Some(value)),
        Err(_) => Err(UNKNOWN.into()),
    }
}

fn dictionary<'a>(
    doc: &'a Document,
    dict: &'a Dictionary,
    key: &[u8],
) -> Result<Option<&'a Dictionary>, String> {
    entry(doc, dict, key)?
        .map(|value| value.as_dict().map_err(|_| UNKNOWN.into()))
        .transpose()
}

fn array<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Result<&'a [Object], String> {
    match entry(doc, dict, key)? {
        Some(Object::Array(items)) => Ok(items),
        Some(_) => Err(UNKNOWN.into()),
        None => Ok(&[]),
    }
}

/// The objects that an array refers to, without the ones that were deleted.
fn references(doc: &Document, dict: &Dictionary, key: &[u8]) -> Result<Vec<ObjectId>, String> {
    let mut found = Vec::new();
    for item in array(doc, dict, key)? {
        match doc.dereference(item) {
            Ok((_, Object::Null)) | Err(lopdf::Error::ObjectNotFound(_)) => {}
            Ok((Some(id), _)) => found.push(id),
            _ => return Err(UNKNOWN.into()),
        }
    }
    Ok(found)
}

fn name(doc: &Document, layer: &Dictionary) -> Option<Rc<str>> {
    let text = entry(doc, layer, b"Name").ok()??;
    // A whole book given as a name, perhaps to every layer, is not one.
    if text.as_str().ok()?.len() > NAME_BYTES {
        return None;
    }
    let text = decode_text_string(text).ok()?;
    let text: String = text
        .chars()
        // The reader leaves a byte order mark in front of UTF-8.
        .filter(|c| !c.is_control() && *c != '\u{feff}')
        .collect();
    let name: String = text.trim().chars().take(NAME_LIMIT).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.into())
}

#[cfg(test)]
mod tests {
    use crate::import_pdf::{PdfArtwork, PdfRgbColor, parse_pdf_artwork};
    use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary, text_string};

    const RED: Option<PdfRgbColor> = Some(PdfRgbColor { r: 255, g: 0, b: 0 });
    const SQUARE: &str = "0 0 10 10 re f";

    /// A file with named layers, which its page knows as `/A`, `/B` and so on.
    struct File {
        doc: Document,
        layers: Vec<ObjectId>,
        config: Dictionary,
        properties: Dictionary,
        objects: Dictionary,
    }

    impl File {
        fn new(names: &[&str]) -> Self {
            let mut doc = Document::with_version("1.5");
            let layers: Vec<_> = names
                .iter()
                .map(|name| {
                    doc.add_object(dictionary! {"Type" => "OCG", "Name" => text_string(name)})
                })
                .collect();
            let mut properties = Dictionary::new();
            for (key, id) in ('A'..='Z').zip(&layers) {
                properties.set(key.to_string(), *id);
            }
            Self {
                doc,
                layers,
                config: Dictionary::new(),
                properties,
                objects: Dictionary::new(),
            }
        }

        fn refs(&self, layers: &[usize]) -> Object {
            let ids = layers.iter().map(|index| self.layers[*index].into());
            Object::Array(ids.collect())
        }

        /// Switch layers `/ON` or `/OFF`.
        fn switch(mut self, key: &str, layers: &[usize]) -> Self {
            self.config.set(key, self.refs(layers));
            self
        }

        /// Give the page `/M`, which goes by several layers at once.
        fn membership(mut self, mut dict: Dictionary) -> Self {
            dict.set("Type", "OCMD");
            let id = self.doc.add_object(dict);
            self.properties.set("M", id);
            self
        }

        fn object(mut self, key: &str, layer: usize, mut stream: Stream) -> Self {
            stream.dict.set("Type", "XObject");
            stream.dict.set("OC", self.layers[layer]);
            let id = self.doc.add_object(stream);
            self.objects.set(key, id);
            self
        }

        fn read(mut self, content: &str) -> Result<PdfArtwork, String> {
            let all: Vec<usize> = (0..self.layers.len()).collect();
            let all = self.refs(&all);
            let doc = &mut self.doc;
            let pages = doc.new_object_id();
            let content = doc.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
            let page = doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages, "Contents" => content,
                "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
                "Resources" => dictionary! {
                    "Properties" => self.properties, "XObject" => self.objects,
                },
            });
            doc.objects.insert(
                pages,
                Object::Dictionary(
                    dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1},
                ),
            );
            let mut catalog = dictionary! {"Type" => "Catalog", "Pages" => pages};
            if !self.layers.is_empty() {
                catalog.set(
                    "OCProperties",
                    dictionary! {"OCGs" => all, "D" => self.config},
                );
            }
            let catalog = doc.add_object(catalog);
            doc.trailer.set("Root", catalog);
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes).unwrap();
            parse_pdf_artwork(&bytes)
        }
    }

    #[track_caller]
    fn assert_layers(artwork: &PdfArtwork, names: &[Option<&str>], hidden: usize) {
        let found: Vec<_> = artwork.layer_names.iter().map(Option::as_deref).collect();
        assert_eq!(found, names);
        assert_eq!(artwork.paths.len(), names.len());
        assert_eq!(artwork.hidden_layers, hidden);
    }

    #[test]
    fn each_path_knows_the_layer_it_is_on() {
        let artwork = File::new(&["Walnut", "木 🎂"])
            .read(
                "/OC /A BDC 0 0 10 10 re f /P BMC 20 0 10 10 re f EMC EMC 40 0 10 10 re f \
                 /OC /B BDC 60 0 10 10 re f EMC /OC /A BDC 80 0 10 10 re f EMC",
            )
            .unwrap();
        let walnut = Some("Walnut");
        assert_layers(&artwork, &[walnut, walnut, None, Some("木 🎂"), walnut], 0);
    }

    #[test]
    fn a_layer_inside_another_names_its_own_paths() {
        let artwork = File::new(&["Outer", "Inner"])
            .read(&format!(
                "/OC /A BDC {SQUARE} /OC /B BDC {SQUARE} EMC {SQUARE} EMC"
            ))
            .unwrap();
        assert_layers(&artwork, &[Some("Outer"), Some("Inner"), Some("Outer")], 0);
    }

    #[test]
    fn a_path_split_by_the_page_edge_keeps_its_layer() {
        // Filled and outlined artwork that crosses the edge comes in as two paths.
        let artwork = File::new(&["A"])
            .read("/OC /A BDC 90 90 20 20 re B EMC 0 0 10 10 re f")
            .unwrap();
        assert_layers(&artwork, &[Some("A"), Some("A"), None], 0);
    }

    #[test]
    fn what_a_viewer_hides_stays_out_and_is_counted() {
        // What a hidden layer sets still counts for what is drawn after it.
        let inside = format!("/OC /A BDC {SQUARE} /OC /B BDC {SQUARE} 1 0 0 rg EMC {SQUARE} EMC");
        for file in [File::new(&["A", "B"]).switch("OFF", &[1]), {
            let mut file = File::new(&["A", "B"]).switch("ON", &[0]);
            file.config.set("BaseState", "OFF");
            file
        }] {
            let artwork = file.read(&inside).unwrap();
            assert_layers(&artwork, &[Some("A"), Some("A")], 1);
            assert_eq!(artwork.paths[1].fill_color, RED);
        }
        // A layer that is on is hidden by the one round it.
        let artwork = File::new(&["A", "B"])
            .switch("OFF", &[0])
            .read(&format!("{inside} {SQUARE}"))
            .unwrap();
        assert_layers(&artwork, &[None], 1);
    }

    /// A file whose one layer goes by its use, asked for on `event`.
    fn by_use(event: &str, category: &str, usage: Dictionary) -> Result<PdfArtwork, String> {
        let mut file = File::new(&["A"]);
        let layer = file.doc.get_dictionary_mut(file.layers[0]).unwrap();
        layer.set("Usage", usage);
        let asked = dictionary! {
            "Event" => event, "OCGs" => file.refs(&[0]),
            "Category" => vec![Object::Name(category.into())],
        };
        file.config.set("AS", vec![Object::Dictionary(asked)]);
        file.read(&format!("/OC /A BDC {SQUARE} EMC {SQUARE}"))
    }

    #[test]
    fn a_layer_meant_only_for_print_is_hidden() {
        // The second place a file can hide a layer: its own word on the screen.
        // Some viewers go by it only if the file asks for that, others always.
        let view = |state: &str| dictionary! {"View" => dictionary! {"ViewState" => state}};
        for (event, category) in [("View", "View"), ("Print", "View"), ("View", "Print")] {
            let off = by_use(event, category, view("OFF")).unwrap();
            assert_layers(&off, &[None], 1);
            let on = by_use(event, category, view("ON")).unwrap();
            assert_layers(&on, &[Some("A"), None], 0);
        }
        let mut file = File::new(&["A"]);
        let layer = file.doc.get_dictionary_mut(file.layers[0]).unwrap();
        layer.set("Usage", view("OFF"));
        let artwork = file.read(&format!("/OC /A BDC {SQUARE} EMC {SQUARE}"));
        assert_layers(&artwork.unwrap(), &[None], 1);
    }

    #[test]
    fn a_layer_that_is_switched_on_and_off_is_hidden() {
        let layered = format!("/OC /A BDC {SQUARE} EMC {SQUARE}");
        let both = File::new(&["A"]).switch("ON", &[0]).switch("OFF", &[0]);
        assert_layers(&both.read(&layered).unwrap(), &[None], 1);
        // Its use on screen does not bring it back.
        let mut file = File::new(&["A"]).switch("OFF", &[0]);
        let layer = file.doc.get_dictionary_mut(file.layers[0]).unwrap();
        layer.set(
            "Usage",
            dictionary! {"View" => dictionary! {"ViewState" => "ON"}},
        );
        let asked = dictionary! {
            "Event" => "View", "OCGs" => file.refs(&[0]),
            "Category" => vec![Object::Name(b"View".to_vec())],
        };
        file.config.set("AS", vec![Object::Dictionary(asked)]);
        assert_layers(&file.read(&layered).unwrap(), &[None], 1);
    }

    #[test]
    fn conflicting_states_cannot_reveal_inverse_memberships() {
        for policy in ["AllOff", "AnyOff"] {
            let mut view = File::new(&["A"]);
            view.doc.get_dictionary_mut(view.layers[0]).unwrap().set(
                "Usage",
                dictionary! {"View" => dictionary! {"ViewState" => "OFF"}},
            );
            let conflict = File::new(&["A"]).switch("ON", &[0]).switch("OFF", &[0]);
            for file in [view, conflict] {
                let layers = file.refs(&[0]);
                let file = file.membership(dictionary! {"OCGs" => layers, "P" => policy});
                let art = file
                    .read(&format!("/OC /M BDC {SQUARE} EMC {SQUARE}"))
                    .unwrap();
                assert_layers(&art, &[None], 1);
            }
        }
    }

    #[test]
    fn broken_usage_on_an_unused_layer_does_not_remove_visible_layers() {
        let mut file = File::new(&["A", "B"]);
        file.doc
            .get_dictionary_mut(file.layers[1])
            .unwrap()
            .set("Usage", dictionary! {"View" => Object::Null});
        file.config.set(
            "AS",
            vec![Object::Dictionary(dictionary! {
                "Event" => "View", "OCGs" => file.refs(&[1]),
                "Category" => vec![Object::Name(b"View".to_vec())],
            })],
        );
        let art = file.read(&format!("/OC /A BDC {SQUARE} EMC")).unwrap();
        assert_layers(&art, &[Some("A")], 0);
    }

    #[test]
    fn print_and_export_rules_can_apply_on_screen() {
        for (category, key) in [("Print", "PrintState"), ("Export", "ExportState")] {
            let usage = dictionary! {category => dictionary! {key => "OFF"}};
            assert_layers(&by_use("View", category, usage).unwrap(), &[None], 1);
        }
    }

    #[test]
    fn a_hidden_path_cannot_be_painted_by_leaving_the_layer() {
        let file = File::new(&["A"]).switch("OFF", &[0]);
        let art = file
            .read(&format!("/OC /A BDC 0 0 10 10 re EMC f {SQUARE}"))
            .unwrap();
        assert_layers(&art, &[None], 1);
    }

    #[test]
    fn a_tag_that_ends_inside_a_hidden_layer_does_not_end_the_layer() {
        let content = format!("/OC /A BDC /P BMC {SQUARE} EMC {SQUARE} EMC {SQUARE}");
        let hidden = File::new(&["A"]).switch("OFF", &[0]).read(&content);
        assert_layers(&hidden.unwrap(), &[None], 1);
    }

    #[test]
    fn a_path_a_hidden_layer_never_paints_stays_out() {
        // A path that is never painted still comes in, but not a hidden one.
        let loose = "20 20 10 10 re";
        for content in [
            format!("{SQUARE} /OC /A BDC {loose} EMC"),
            format!("{SQUARE} /OC /A BDC {loose} EMC 50 50 10 10 re"),
        ] {
            let shown = File::new(&["A"]).read(&content).unwrap();
            assert!(shown.paths.len() > 1);
            let hidden = File::new(&["A"]).switch("OFF", &[0]).read(&content);
            assert_layers(&hidden.unwrap(), &[None], 1);
        }
        // One that is only a clip is not artwork.
        let clip = format!("/OC /A BDC {loose} W n EMC 20 20 5 5 re f");
        let artwork = File::new(&["A"]).switch("OFF", &[0]).read(&clip);
        assert_layers(&artwork.unwrap(), &[None], 0);
    }

    #[test]
    fn a_layer_shown_only_at_some_zoom_is_turned_away() {
        let usage = dictionary! {"Zoom" => dictionary! {"min" => 2}};
        let error = by_use("View", "Zoom", usage).unwrap_err();
        assert!(error.contains("optional-content"), "{error}");
    }

    #[test]
    fn a_list_of_layers_that_cannot_be_read_is_not_guessed_at() {
        for (key, value) in [
            ("OFF", Object::Integer(7)),
            ("ON", Object::Boolean(true)),
            ("AS", Object::Integer(7)),
            ("BaseState", "Unchanged".into()),
            ("BaseState", text_string("OFF")),
        ] {
            let mut file = File::new(&["A"]);
            file.config.set(key, value);
            let error = file
                .read(&format!("{SQUARE} /OC /A BDC {SQUARE} EMC"))
                .unwrap_err();
            assert!(error.contains("optional-content"), "{key}: {error}");
        }
    }

    #[test]
    fn a_path_left_unpainted_stays_on_a_layer_left_open() {
        let content = format!("{SQUARE} /OC /A BDC 20 20 10 10 re");
        let shown = File::new(&["A"]).read(&content).unwrap();
        assert_layers(&shown, &[None, Some("A")], 0);
        let hidden = File::new(&["A"]).switch("OFF", &[0]).read(&content);
        assert_layers(&hidden.unwrap(), &[None], 1);
    }

    #[test]
    fn hidden_artwork_may_be_more_than_can_be_brought_in() {
        // Cutting this at the edge of the page takes more than the reader does.
        let teeth: String = (0..3000)
            .map(|x| format!("{} {} l ", x % 200, (x * 7) % 200))
            .collect();
        let content = format!("{SQUARE} /OC /A BDC 0 0 m {teeth} f EMC");
        assert!(File::new(&["A"]).read(&content).is_err());
        let hidden = File::new(&["A"]).switch("OFF", &[0]).read(&content);
        assert_layers(&hidden.unwrap(), &[None], 1);
    }

    #[test]
    fn a_hidden_layer_that_draws_nothing_is_not_mentioned() {
        let artwork = File::new(&["A", "B"])
            .switch("OFF", &[1])
            .read(&format!("{SQUARE} /OC /B BDC 1 0 0 rg EMC"))
            .unwrap();
        assert_layers(&artwork, &[None], 0);
    }

    #[test]
    fn a_file_whose_artwork_is_all_hidden_says_so() {
        let error = File::new(&["A"])
            .switch("OFF", &[0])
            .read(&format!("/OC /A BDC {SQUARE} EMC"))
            .unwrap_err();
        assert!(error.contains("switched off"), "{error}");
    }

    #[test]
    fn a_form_and_an_image_can_be_on_a_layer() {
        let file = |hidden: &[usize]| {
            let form = Stream::new(
                dictionary! {
                    "Subtype" => "Form",
                    "BBox" => vec![0.into(), 0.into(), 50.into(), 50.into()],
                },
                // Neither the layer left open nor the stray end reach the page.
                format!("EMC {SQUARE} /OC /C BDC {SQUARE}").into_bytes(),
            );
            let image = Stream::new(
                dictionary! {
                    "Subtype" => "Image", "Width" => 1, "Height" => 1,
                    "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8,
                },
                vec![0],
            );
            let mut file = File::new(&["Form", "Image", "Within", "Round"])
                .object("F", 0, form)
                .object("I", 1, image)
                .switch("OFF", hidden);
            let known = file.properties.clone();
            let form = file.objects.get(b"F").unwrap().as_reference().unwrap();
            file.doc
                .get_object_mut(form)
                .and_then(Object::as_stream_mut)
                .unwrap()
                .dict
                .set("Resources", dictionary! {"Properties" => known});
            file.read(&format!(
                "/OC /D BDC /F Do {SQUARE} q 9 0 0 9 0 0 cm /I Do Q EMC {SQUARE}"
            ))
            .unwrap()
        };
        let shown = file(&[]);
        let round = Some("Round");
        assert_layers(&shown, &[Some("Form"), Some("Within"), round, None], 0);
        assert_eq!(shown.images.len(), 1);

        let hidden = file(&[0, 1]);
        assert_layers(&hidden, &[round, None], 2);
        assert!(hidden.images.is_empty());

        // Hiding what is round them hides them too.
        let round = file(&[3]);
        assert_layers(&round, &[None], 1);
        assert!(round.images.is_empty());
    }

    #[test]
    fn several_layers_at_once_follow_their_rule() {
        for (rule, shown) in [
            (None, true),
            (Some("AnyOn"), true),
            (Some("AllOn"), false),
            (Some("AnyOff"), true),
            (Some("AllOff"), false),
        ] {
            let file = File::new(&["On", "Off"]).switch("OFF", &[1]);
            let mut dict = dictionary! {"OCGs" => file.refs(&[0, 1])};
            if let Some(rule) = rule {
                dict.set("P", rule);
            }
            let artwork = file
                .membership(dict)
                .read(&format!("/OC /M BDC {SQUARE} EMC {SQUARE}"))
                .unwrap();
            assert_eq!(artwork.paths.len(), 1 + usize::from(shown), "{rule:?}");
            assert_eq!(artwork.hidden_layers, usize::from(!shown), "{rule:?}");
            assert!(artwork.layer_names.iter().all(Option::is_none), "{rule:?}");
        }
        // Artwork shown while a layer is off is not that layer's.
        let file = File::new(&["Off"]).switch("OFF", &[0]);
        let layers = file.refs(&[0]);
        let artwork = file
            .membership(dictionary! {"OCGs" => layers, "P" => "AllOff"})
            .read(&format!("/OC /M BDC {SQUARE} EMC"))
            .unwrap();
        assert_layers(&artwork, &[None], 0);
        // One layer named this way is still that layer. Deleted ones have no say.
        let file = File::new(&["Only"]);
        let only = vec![file.layers[0].into(), Object::Reference((999, 0))];
        let artwork = file
            .membership(dictionary! {"OCGs" => only})
            .read(&format!("/OC /M BDC {SQUARE} EMC"))
            .unwrap();
        assert_layers(&artwork, &[Some("Only")], 0);
    }

    #[test]
    fn a_formula_or_a_layer_the_file_does_not_describe_is_turned_away() {
        let marked = format!("/OC /M BDC {SQUARE} EMC");
        let formula = File::new(&["A"]);
        let layers = formula.refs(&[0]);
        let formula = formula.membership(dictionary! {
            "OCGs" => layers, "VE" => vec![Object::Name(b"Not".to_vec())],
        });
        // It is a layer, but the file never lists it as one of its own.
        let mut stranger = File::new(&["A"]);
        let id = stranger
            .doc
            .add_object(dictionary! {"Type" => "OCG", "Name" => text_string("B")});
        stranger.properties.set("M", id);
        let mut by_stranger = File::new(&["A"]);
        let strangers = vec![by_stranger.layers[0].into(), {
            let layer = dictionary! {"Type" => "OCG", "Name" => text_string("B")};
            by_stranger.doc.add_object(layer).into()
        }];
        let by_stranger = by_stranger.membership(dictionary! {"OCGs" => strangers});
        let missing = File::new(&["A"]);
        let odd = File::new(&["A"]);
        let layers = odd.refs(&[0]);
        let odd = odd.membership(dictionary! {"OCGs" => layers, "P" => "Sometimes"});
        // Its list of layers only refers to itself.
        let mut round = File::new(&["A"]);
        let id = round.doc.new_object_id();
        round.doc.objects.insert(id, Object::Reference(id));
        let round = round.membership(dictionary! {"OCGs" => id});
        for file in [formula, stranger, by_stranger, missing, odd, round] {
            let error = file.read(&marked).unwrap_err();
            assert!(error.contains("optional-content"), "{error}");
        }
    }

    #[test]
    fn a_use_the_file_only_refers_to_still_counts() {
        let layered = format!("/OC /A BDC {SQUARE} EMC 20 20 10 10 re f");
        let used = |usage: Dictionary, category: &str| {
            let mut file = File::new(&["A"]);
            let layers = file.refs(&[0]);
            let category = file
                .doc
                .add_object(Object::Name(category.as_bytes().to_vec()));
            file.config.set(
                "AS",
                vec![Object::Dictionary(dictionary! {
                    "Event" => "View", "OCGs" => layers,
                    "Category" => vec![category.into()],
                })],
            );
            let layer = file.layers[0];
            let layer = file.doc.get_dictionary_mut(layer).unwrap();
            layer.set("Usage", usage);
            file.read(&layered)
        };
        let view = |state: Object| dictionary! {"View" => dictionary! {"ViewState" => state}};
        assert_layers(&used(view("OFF".into()), "View").unwrap(), &[None], 1);
        let shown = used(view("ON".into()), "View").unwrap();
        assert_layers(&shown, &[Some("A"), None], 0);
        // It asks about a zoom, or says neither on nor off.
        let zoom = dictionary! {"Zoom" => dictionary! {"min" => 2}};
        for unclear in [
            used(zoom, "Zoom"),
            used(view("Off".into()), "View"),
            used(view(text_string("OFF")), "View"),
            used(dictionary! {"View" => dictionary! {}}, "View"),
        ] {
            let error = unclear.unwrap_err();
            assert!(error.contains("optional-content"), "{error}");
        }
    }

    #[test]
    fn a_damaged_entry_in_a_list_is_not_passed_over() {
        let marked = format!("/OC /A BDC {SQUARE} EMC");
        let mut round = File::new(&["A"]);
        let id = round.doc.new_object_id();
        round.doc.objects.insert(id, Object::Reference(id));
        round.config.set("OFF", vec![id.into()]);
        let mut number = File::new(&["A"]);
        number.config.set("OFF", vec![Object::Integer(7)]);
        for file in [round, number] {
            let error = file.read(&marked).unwrap_err();
            assert!(error.contains("optional-content"), "{error}");
        }
        // One that was deleted from the file has no say.
        let mut deleted = File::new(&["A"]);
        let gone = vec![Object::Reference((999, 0)), Object::Null];
        deleted.config.set("OFF", gone);
        assert_layers(&deleted.read(&marked).unwrap(), &[Some("A")], 0);
    }

    #[test]
    fn a_rule_listed_as_a_layer_is_still_a_rule() {
        let file = File::new(&["Off"]).switch("OFF", &[0]);
        let layers = file.refs(&[0]);
        let mut file = file.membership(dictionary! {"OCGs" => layers});
        let rule = file.properties.get(b"M").unwrap().as_reference().unwrap();
        file.layers.push(rule);
        let artwork = file
            .read(&format!("/OC /M BDC {SQUARE} EMC {SQUARE}"))
            .unwrap();
        assert_layers(&artwork, &[None], 1);
    }

    #[test]
    fn a_file_cannot_ask_for_endless_work() {
        let started = std::time::Instant::now();
        // One long list of layers, gone through again and again.
        let mut file = File::new(&["A"]);
        let many = |object: Object| Object::Array(vec![object; 10_000]);
        let layers = many(file.layers[0].into());
        let layers = file.doc.add_object(layers);
        let uses = file.doc.add_object(many("View".into()));
        let asked = file.doc.add_object(dictionary! {
            "Event" => "View", "OCGs" => layers, "Category" => uses,
        });
        file.config.set("AS", many(asked.into()));
        assert_layers(&file.read(SQUARE).unwrap(), &[None], 0);

        let file = File::new(&["Off"]).switch("OFF", &[0]);
        let layers = Object::Array(vec![file.layers[0].into(); 1024]);
        let error = file
            .membership(dictionary! {"OCGs" => layers})
            .read(&"/OC /M BDC\n".repeat(90_000))
            .unwrap_err();
        assert!(error.contains("optional-content"), "{error}");
        assert!(started.elapsed().as_secs() < 20);
    }

    #[test]
    fn a_long_name_is_cut_between_characters() {
        let long = "木".repeat(230);
        let artwork = File::new(&[&long, " \n"])
            .read(&format!("/OC /A BDC {SQUARE} EMC /OC /B BDC {SQUARE} EMC"))
            .unwrap();
        // A name of nothing but spaces is no name.
        assert_layers(&artwork, &[Some(&"木".repeat(200)), None], 0);
    }

    #[test]
    fn a_pdf_without_layers_is_what_it_was() {
        let content = format!("/P BMC {SQUARE} EMC EMC 20 20 10 10 re f");
        let artwork = File::new(&[]).read(&content).unwrap();
        assert_layers(&artwork, &[None, None], 0);
        // A broken list of layers matters only to a page that uses one.
        let mut broken = File::new(&["A"]);
        broken.config.set("OFF", 7);
        assert_layers(&broken.read(&content).unwrap(), &[None, None], 0);
    }
}
