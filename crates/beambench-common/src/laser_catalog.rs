//! A laser catalog: data about lasers, published between releases and
//! signed by the project. It carries data only. It cannot change firing
//! power and cannot mark a laser Supported.
//!
//! The catalog is read entry by entry, so one entry a newer app wrote, or
//! one that is wrong, is skipped and the rest still count.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::onboarding::{BslShapeFile, ProgressEntry};

/// The catalog format this app reads.
pub const LASER_CATALOG_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaserCatalog {
    pub schema: u32,
    /// Counts up with every publish. A catalog never replaces a newer one.
    pub serial: u64,
    pub published: String,
    /// The oldest app version this catalog is meant for.
    pub min_app_version: String,
    #[serde(default)]
    pub progress: Vec<ProgressEntry>,
    #[serde(default)]
    pub galvo_facts: Vec<GalvoFact>,
    #[serde(default)]
    pub presets: Vec<CatalogPreset>,
    /// Entries left out while reading, as `"<list>[<index>]: <reason>"`.
    #[serde(skip)]
    pub skipped: Vec<String>,
}

/// What is known about one kind of galvo laser setup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GalvoFact {
    pub id: String,
    pub matches: GalvoShapeMatch,
    pub effect: GalvoFactEffect,
}

/// Which settings a galvo fact is about, matched on what galvo setup reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GalvoShapeMatch {
    pub laser_type: u32,
    #[serde(default)]
    pub groups_include: Vec<String>,
    #[serde(default)]
    pub serializer_info: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GalvoFactEffect {
    /// Galvo setup saves this laser with its jobs off, and says why. The
    /// note is by language code; English is required.
    Refuse { note: BTreeMap<String, String> },
    /// The pulse frequency range this laser's source accepts.
    FrequencyRange { min_khz: f64, max_khz: f64 },
}

/// A machine preset published between releases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogPreset {
    pub id: String,
    pub name: String,
    pub setup: CatalogPresetSetup,
    /// The preset this one is listed after, when it should not go last.
    #[serde(default)]
    pub after: Option<String>,
    /// The description by language code. English is required.
    pub description: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogPresetSetup {
    /// Set up with galvo laser setup.
    Bsl,
}

/// Read a catalog. The whole file is refused only when it is not a catalog
/// this app can read at all; a bad entry is skipped and noted.
pub fn parse_laser_catalog(bytes: &[u8]) -> Result<LaserCatalog, String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| format!("not a catalog: {error}"))?;
    let Value::Object(root) = value else {
        return Err("not a catalog: a catalog is a JSON object".into());
    };
    let schema = root
        .get("schema")
        .and_then(Value::as_u64)
        .ok_or("not a catalog: schema is missing")?;
    if schema != u64::from(LASER_CATALOG_SCHEMA) {
        return Err(format!(
            "catalog schema {schema} is not {LASER_CATALOG_SCHEMA}, which this app reads"
        ));
    }
    let serial = root
        .get("serial")
        .and_then(Value::as_u64)
        .ok_or("not a catalog: serial is missing")?;
    let min_app_version = root
        .get("min_app_version")
        .and_then(Value::as_str)
        .filter(|version| semver::Version::parse(version).is_ok())
        .ok_or("not a catalog: min_app_version is not a version")?
        .to_string();
    let published = root
        .get("published")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let mut skipped = Vec::new();
    let progress = entries(&root, "progress", &mut skipped, |_: &ProgressEntry| Ok(()));
    let galvo_facts = entries(&root, "galvo_facts", &mut skipped, check_fact);
    let presets = entries(&root, "presets", &mut skipped, check_preset);
    Ok(LaserCatalog {
        schema: LASER_CATALOG_SCHEMA,
        serial,
        published,
        min_app_version,
        progress,
        galvo_facts,
        presets,
        skipped,
    })
}

/// Read one list entry by entry, noting each entry left out and why.
fn entries<T: DeserializeOwned>(
    root: &Map<String, Value>,
    list: &str,
    skipped: &mut Vec<String>,
    check: impl Fn(&T) -> Result<(), String>,
) -> Vec<T> {
    let items = match root.get(list) {
        None | Some(Value::Null) => return Vec::new(),
        Some(Value::Array(items)) => items,
        Some(_) => {
            skipped.push(format!("{list}: not a list"));
            return Vec::new();
        }
    };
    let mut read = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match T::deserialize(item)
            .map_err(|error| error.to_string())
            .and_then(|entry| check(&entry).map(|()| entry))
        {
            Ok(entry) => read.push(entry),
            Err(reason) => skipped.push(format!("{list}[{index}]: {reason}")),
        }
    }
    read
}

fn named(field: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} is empty"));
    }
    Ok(())
}

/// Whether a galvo fact is about this settings file: the same laser type,
/// every listed settings group, and the same software version when it names one.
pub fn fact_matches_file(fact: &GalvoFact, file: &BslShapeFile) -> bool {
    let wanted = &fact.matches;
    file.laser_type == Some(wanted.laser_type)
        && wanted
            .groups_include
            .iter()
            .all(|group| file.groups.contains(group))
        && wanted
            .serializer_info
            .as_ref()
            .is_none_or(|info| file.serializer_info.as_ref() == Some(info))
}

fn check_fact(fact: &GalvoFact) -> Result<(), String> {
    named("id", &fact.id)?;
    match &fact.effect {
        GalvoFactEffect::Refuse { note } => match note.get("en") {
            Some(text) if !text.trim().is_empty() => Ok(()),
            _ => Err("an English note is required".into()),
        },
        GalvoFactEffect::FrequencyRange { min_khz, max_khz } => {
            if !min_khz.is_finite() || !max_khz.is_finite() || *min_khz <= 0.0 || min_khz > max_khz
            {
                return Err(format!(
                    "{min_khz} to {max_khz} kHz is not a frequency range"
                ));
            }
            Ok(())
        }
    }
}

fn check_preset(preset: &CatalogPreset) -> Result<(), String> {
    named("id", &preset.id)?;
    named("name", &preset.name)?;
    match preset.description.get("en") {
        Some(text) if !text.trim().is_empty() => Ok(()),
        _ => Err("an English description is required".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog(lists: serde_json::Value) -> serde_json::Value {
        let mut root = json!({
            "schema": 1, "serial": 7, "published": "2026-12-15T00:00:00Z", "min_app_version": "0.2.53",
        });
        root.as_object_mut()
            .unwrap()
            .extend(lists.as_object().unwrap().clone());
        root
    }

    fn parse(value: serde_json::Value) -> Result<LaserCatalog, String> {
        parse_laser_catalog(value.to_string().as_bytes())
    }

    fn fact(id: &str, effect: serde_json::Value) -> serde_json::Value {
        json!({ "id": id, "matches": { "laser_type": 3 }, "effect": effect })
    }

    fn preset(id: &str, name: &str, description: serde_json::Value) -> serde_json::Value {
        json!({ "id": id, "name": name, "setup": "bsl", "description": description })
    }

    #[test]
    fn an_entry_with_an_unknown_field_is_skipped_and_the_rest_kept() {
        let mut odd = fact("odd", json!({ "kind": "refuse", "note": { "en": "No." } }));
        odd["extra"] = json!(1);
        let read = parse(catalog(json!({ "galvo_facts": [
            odd,
            fact("ok", json!({ "kind": "frequency_range", "min_khz": 1.0, "max_khz": 4000.0 })),
        ] })))
        .unwrap();
        assert_eq!(read.galvo_facts.len(), 1);
        assert_eq!(read.galvo_facts[0].id, "ok");
        assert_eq!(read.skipped.len(), 1);
        assert!(
            read.skipped[0].starts_with("galvo_facts[0]: "),
            "{:?}",
            read.skipped
        );
    }

    #[test]
    fn an_unknown_fact_kind_is_skipped() {
        let read = parse(catalog(json!({ "galvo_facts": [
            fact("power", json!({ "kind": "set_power", "percent": 100 })),
        ] })))
        .unwrap();
        assert!(read.galvo_facts.is_empty());
        assert!(
            read.skipped[0].starts_with("galvo_facts[0]: "),
            "{:?}",
            read.skipped
        );
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let mut newer = catalog(json!({}));
        newer["schema"] = json!(2);
        assert!(parse(newer).is_err());
        assert!(parse_laser_catalog(b"[1, 2]").is_err());
        assert!(parse_laser_catalog(b"not json").is_err());
    }

    #[test]
    fn a_catalog_without_a_serial_or_version_is_refused() {
        let mut no_serial = catalog(json!({}));
        no_serial.as_object_mut().unwrap().remove("serial");
        assert!(parse(no_serial).is_err());
        let mut bad_version = catalog(json!({}));
        bad_version["min_app_version"] = json!("soon");
        assert!(parse(bad_version).is_err());
    }

    #[test]
    fn a_preset_needs_an_english_description() {
        let read = parse(catalog(json!({ "presets": [
            preset("acmer-pm", "ACMER PM", json!({ "de": "Ein Galvo-Laser." })),
            preset("acmer-pm-2", "ACMER PM 2", json!({ "en": "A galvo laser.", "de": "Ein Galvo-Laser." })),
        ] })))
        .unwrap();
        assert_eq!(read.presets.len(), 1);
        assert_eq!(read.presets[0].id, "acmer-pm-2");
        assert!(
            read.skipped[0].starts_with("presets[0]: "),
            "{:?}",
            read.skipped
        );
    }

    #[test]
    fn a_refuse_note_is_in_every_language_with_english_required() {
        let read = parse(catalog(json!({ "galvo_facts": [
            fact("german-only", json!({ "kind": "refuse", "note": { "de": "Nein." } })),
            fact("both", json!({ "kind": "refuse", "note": { "en": "No.", "de": "Nein." } })),
        ] })))
        .unwrap();
        assert_eq!(read.galvo_facts.len(), 1, "{:?}", read.skipped);
        assert_eq!(read.galvo_facts[0].id, "both");
        assert!(
            read.skipped[0].starts_with("galvo_facts[0]: "),
            "{:?}",
            read.skipped
        );
    }

    #[test]
    fn empty_names_are_skipped() {
        let read = parse(catalog(json!({
            "galvo_facts": [
                fact("", json!({ "kind": "refuse", "note": { "en": "No." } })),
                fact("quiet", json!({ "kind": "refuse", "note": { "en": " " } })),
            ],
            "presets": [
                preset("", "ACMER PM", json!({ "en": "A galvo laser." })),
                preset("acmer-pm", " ", json!({ "en": "A galvo laser." })),
            ],
        })))
        .unwrap();
        assert!(read.galvo_facts.is_empty());
        assert!(read.presets.is_empty());
        assert_eq!(read.skipped.len(), 4, "{:?}", read.skipped);
    }

    #[test]
    fn a_bad_frequency_range_is_skipped() {
        let range = |min: f64, max: f64| {
            fact(
                "range",
                json!({ "kind": "frequency_range", "min_khz": min, "max_khz": max }),
            )
        };
        let read = parse(catalog(json!({ "galvo_facts": [
            range(0.0, 100.0),
            range(-1.0, 100.0),
            range(200.0, 100.0),
            range(20.0, 20.0),
        ] })))
        .unwrap();
        assert_eq!(read.galvo_facts.len(), 1);
        assert_eq!(read.skipped.len(), 3, "{:?}", read.skipped);
    }

    #[test]
    fn a_catalog_round_trips() {
        let written = LaserCatalog {
            schema: LASER_CATALOG_SCHEMA,
            serial: 12,
            published: "2026-12-15T00:00:00Z".into(),
            min_app_version: "0.2.53".into(),
            progress: vec![ProgressEntry {
                fingerprint_key: "usb:04b4:1004".into(),
                reply_signature: None,
                controller_label: "BSL".into(),
                wave: 1,
                steps: vec![crate::onboarding::OnboardingStepKind::ReadStatus],
                recording_requests: vec![],
            }],
            galvo_facts: vec![GalvoFact {
                id: "mopa".into(),
                matches: GalvoShapeMatch {
                    laser_type: 3,
                    groups_include: vec!["mopaPar".into()],
                    serializer_info: None,
                },
                effect: GalvoFactEffect::FrequencyRange {
                    min_khz: 1.0,
                    max_khz: 4000.0,
                },
            }],
            presets: vec![CatalogPreset {
                id: "acmer-pm".into(),
                name: "ACMER PM".into(),
                setup: CatalogPresetSetup::Bsl,
                after: None,
                description: BTreeMap::from([("en".into(), "A galvo laser.".into())]),
            }],
            skipped: vec![],
        };
        let bytes = serde_json::to_vec(&written).unwrap();
        assert_eq!(parse_laser_catalog(&bytes).unwrap(), written);
    }
}
