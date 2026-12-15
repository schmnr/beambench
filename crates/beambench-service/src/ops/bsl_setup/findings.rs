//! What a settings folder holds, in a few plain lines for a bug report.
//!
//! Beam Bench has been run on one kind of laser with this board. When setup
//! meets another, its owner cannot be expected to say how it differs, so
//! setup notes it: which settings files are there, what kind of source each
//! one describes, and which inputs and outputs the laser's own software has
//! switched on. Names and settings only. Nothing here copies a file, a
//! correction table or a power curve.
use crate::error::ServiceResult;
use beambench_common::onboarding::{BslSetupShape, BslShapeFile};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// What a read noted, carried with a draft or behind a failure's message.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Notes {
    #[serde(default)]
    pub findings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<BslSetupShape>,
}

/// One settings file as setup met it: `None` when it is not there.
pub(super) type Doc<'a> = (&'a str, Option<ServiceResult<Value>>);

/// The longest software version kept from a settings file.
const MAX_SERIALIZER_INFO: usize = 200;

/// Starts the line that carries the notes behind the message of a failure.
/// The reader runs in a program of its own, and that program's error text is
/// all that comes back from it.
const MARK: &str = "\n#found ";
const MAX_LINE: usize = 600;
const MAX_NAMES: usize = 24;

fn clip(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .take(MAX_LINE)
        .collect()
}

/// A name the software chose, as it is, or a placeholder for anything else.
fn plain(name: &str) -> String {
    let ok = !name.is_empty()
        && name.len() <= 48
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        name.to_owned()
    } else {
        "(other)".to_owned()
    }
}

fn shown(value: Option<&Value>) -> String {
    match value {
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(_) => "(set)".to_owned(),
        None => "missing".to_owned(),
    }
}

/// The inputs and outputs the software has switched on, by its own names.
fn ports(io: Option<&Value>) -> String {
    let Some(entries) = io.and_then(Value::as_object) else {
        return "missing".to_owned();
    };
    let on: Vec<String> = entries
        .iter()
        .filter(|(_, entry)| entry.get("bEnable").and_then(Value::as_bool) == Some(true))
        .take(MAX_NAMES)
        .map(|(name, entry)| {
            format!(
                "{} index {} level {}",
                plain(name),
                shown(entry.get("index")),
                shown(entry.get("bLevel"))
            )
        })
        .collect();
    if on.is_empty() {
        "none on".to_owned()
    } else {
        on.join("; ")
    }
}

fn describe(doc: &Value) -> String {
    let records = doc.pointer("/lmcPars/params").and_then(Value::as_array);
    let pens = doc.pointer("/penPars/params").and_then(Value::as_array);
    let mut parts = vec![format!(
        "{} source record(s), {} pen(s)",
        records.map_or(0, Vec::len),
        pens.map_or(0, Vec::len)
    )];
    if let Some(record) = records.and_then(|records| records.first()) {
        let laser = record.get("laserParam");
        parts.push(format!(
            "laser type {}",
            shown(laser.and_then(|laser| laser.get("laserType")))
        ));
        // Which kinds of source the software can describe, by its own names.
        let groups: Vec<String> = laser
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, value)| value.is_object())
            .take(MAX_NAMES)
            .map(|(name, _)| plain(name))
            .collect();
        parts.push(format!("laser settings groups: {}", groups.join(" ")));
        let galvo = record.get("galvoParam");
        let at = |key: &str| shown(galvo.and_then(|galvo| galvo.pointer(key)));
        parts.push(format!(
            "field {} x {} mm, correction file used: {}",
            at("/workSize/x"),
            at("/workSize/y"),
            at("/bUseCorFile")
        ));
        let table = galvo
            .and_then(|galvo| galvo.get("szCorFile"))
            .and_then(Value::as_str)
            .and_then(|path| Path::new(path).extension()?.to_str().map(plain));
        parts.push(format!(
            "correction file type: {}",
            table.unwrap_or_else(|| "missing".to_owned())
        ));
        parts.push(format!(
            "ports: {}",
            ports(record.pointer("/lmcExtParam/IOExtPara"))
        ));
    }
    let axis = doc.pointer("/extMarkerPar/axisZParExt/setting");
    let at = |key: &str| shown(axis.and_then(|axis| axis.get(key)));
    parts.push(format!(
        "Z axis on: {}, id {}, rotary: {}",
        at("axisEnable"),
        at("axisId"),
        at("bRotAxis")
    ));
    parts.join(", ")
}

/// The names of the keys in `group`, and one level further in, sorted.
fn key_names(group: &Value) -> String {
    let Some(entries) = group.as_object() else {
        return "none".to_owned();
    };
    let mut names = Vec::new();
    for (name, value) in entries {
        match value.as_object() {
            Some(inner) if !inner.is_empty() => names.extend(
                inner
                    .keys()
                    .map(|inner| format!("{}.{}", plain(name), plain(inner))),
            ),
            _ => names.push(plain(name)),
        }
    }
    names.truncate(MAX_NAMES * 2);
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

/// Lines a catalog entry for a kind of laser can be written from: what each
/// settings group holds, by name, and a few flags. Never a value that is
/// this one laser's own.
fn details(file: &str, doc: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let record = doc.pointer("/lmcPars/params/0");
    for parent in ["laserParam", "lmcExtParam"] {
        let groups = record
            .and_then(|record| record.get(parent))
            .and_then(Value::as_object);
        // The ports have a line of their own.
        for (name, group) in groups
            .into_iter()
            .flatten()
            .filter(|(name, group)| group.is_object() && name.as_str() != "IOExtPara")
        {
            lines.push(format!(
                "{file}: keys in {}: {}",
                plain(name),
                key_names(group)
            ));
        }
    }
    if let Some(pen) = doc.pointer("/penPars/params/0") {
        lines.push(format!("{file}: pen keys: {}", key_names(pen)));
    }
    // Only numeric and boolean capabilities, never file paths or table data.
    for (group, keys) in [
        (
            "/lmcPars/params/0/lmcExtParam/laserExtPara/laserExtParaMOPA",
            &["fMinPWMFreq", "fMaxPWMFreq"][..],
        ),
        ("/lmcPars/params/0/galvoParam", &["corType", "nResolution"]),
        (
            "/lmcPars/params/0/laserParam/co2Par",
            &["pwmEnable", "daEnable", "preionEnable"],
        ),
        (
            "/extMarkerPar/axisZParExt/setting",
            &["bRevRot", "pitchPulse", "screwPitch"],
        ),
    ] {
        if let Some(values) = doc.pointer(group) {
            let fields = keys
                .iter()
                .filter_map(|key| values.get(key).map(|v| format!("{key}={}", shown(Some(v)))))
                .collect::<Vec<_>>();
            if !fields.is_empty() {
                lines.push(format!("{file}: {}", fields.join(", ")));
            }
        }
    }
    let changeable = record
        .and_then(|record| {
            record.pointer("/lmcExtParam/laserExtPara/laserExtParaMOPA/bPulseWidthEnable")
        })
        .and_then(Value::as_bool);
    lines.push(format!(
        "{file}: pulse width changeable: {}",
        match changeable {
            Some(true) => "yes",
            Some(false) => "no",
            None => "missing",
        }
    ));
    if let Some(leak) = record.and_then(|record| record.pointer("/laserParam/mopaPar/leakType")) {
        lines.push(format!("{file}: leak type: {}", shown(Some(leak))));
    }
    if let Some(info) = serializer_info(doc) {
        lines.push(format!("{file}: software: {info}"));
    }
    lines.into_iter().map(|line| clip(&line)).collect()
}

/// What the laser's software says about the version that wrote a file.
fn serializer_info(doc: &Value) -> Option<String> {
    doc.get("__SERIALIZE__INFORMATION__").map(|info| {
        info.to_string()
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_SERIALIZER_INFO)
            .collect()
    })
}

/// The top-level key names of the laser software's own settings file, which
/// may say what kind of laser this is.
fn uiparam_keys(config: &Path) -> Option<String> {
    let bytes = std::fs::read(config.join("uiparam.cfg")).ok()?;
    let doc = beambench_galvo::bsl::settings_file::decode_settings(&bytes).ok()?;
    let mut names: Vec<String> = doc.as_object()?.keys().map(|name| plain(name)).collect();
    names.truncate(MAX_NAMES * 2);
    Some(clip(&format!("uiparam.cfg keys: {}", names.join(", "))))
}

/// The settings groups of a source, by the software's own names, sorted.
fn groups(doc: &Value) -> Vec<String> {
    let mut groups: Vec<String> = doc
        .pointer("/lmcPars/params/0/laserParam")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, value)| value.is_object())
        .take(MAX_NAMES)
        .map(|(name, _)| plain(name))
        .collect();
    groups.sort();
    groups
}

/// What kind of laser the files that were read describe: names, laser types
/// and groups, never a value. No file read gives no shape.
pub(super) fn shape(docs: &[Doc]) -> Option<BslSetupShape> {
    let files: Vec<BslShapeFile> = docs
        .iter()
        .filter_map(|(name, doc)| match doc {
            Some(Ok(doc)) => Some(BslShapeFile {
                name: plain(name),
                laser_type: doc
                    .pointer("/lmcPars/params/0/laserParam/laserType")
                    .and_then(Value::as_u64)
                    .and_then(|kind| u32::try_from(kind).ok()),
                groups: groups(doc),
                serializer_info: serializer_info(doc),
            }),
            _ => None,
        })
        .collect();
    (!files.is_empty()).then_some(BslSetupShape {
        board_name: None,
        files,
    })
}

/// Note what the settings folder holds. Never fails: what cannot be read is
/// itself a note. `docs` are the settings files as setup met them.
pub(super) fn survey(root: &Path, docs: &[Doc]) -> Vec<String> {
    let config = root.join("config");
    let mut names: Vec<String> = std::fs::read_dir(&config)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.to_ascii_lowercase().ends_with(".cfg"))
        .map(|name| plain(&name))
        .collect();
    names.sort();
    names.dedup();
    let more = names.len().saturating_sub(MAX_NAMES);
    names.truncate(MAX_NAMES);
    let mut found = vec![clip(&format!(
        "settings files in the folder: {}{}",
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(" ")
        },
        if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        }
    ))];
    for (file, doc) in docs {
        let note = match doc {
            None => "not there".to_owned(),
            Some(Ok(doc)) => describe(doc),
            Some(Err(error)) => format!("could not be read: {}", error.message),
        };
        found.push(clip(&format!("{file}: {note}")));
        if let Some(Ok(doc)) = doc {
            found.extend(details(file, doc));
        }
    }
    found.extend(uiparam_keys(&config));
    found
}

/// Put the notes behind the message of a failure.
pub(crate) fn attach(message: &str, notes: &Notes) -> String {
    if notes.findings.is_empty() && notes.shape.is_none() {
        return message.to_owned();
    }
    match serde_json::to_string(notes) {
        Ok(line) => format!("{message}{MARK}{line}"),
        Err(_) => message.to_owned(),
    }
}

/// Take the notes out of a message again: the message as its reader should
/// see it, and the notes.
pub(crate) fn detach(message: &str) -> (String, Notes) {
    let Some(at) = message.rfind(MARK) else {
        return (message.to_owned(), Notes::default());
    };
    let line = &message[at + MARK.len()..];
    let (line, rest) = line.split_once('\n').unwrap_or((line, ""));
    match serde_json::from_str::<Notes>(line.trim()) {
        Ok(findings) => {
            let rest = rest.trim();
            let mut text = message[..at].trim_end().to_owned();
            if !rest.is_empty() {
                text.push('\n');
                text.push_str(rest);
            }
            (text, findings)
        }
        Err(_) => (message.to_owned(), Notes::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_folder_is_described_by_names_and_settings_without_its_contents() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        std::fs::create_dir_all(&config).unwrap();
        for name in [
            "lcsparam.cfg",
            "other.CFG",
            "a name with spaces.cfg",
            "x.txt",
        ] {
            std::fs::write(config.join(name), b"made up").unwrap();
        }
        let doc = json!({
            "lmcPars": {"params": [{
                "laserParam": {
                    "laserType": 1,
                    "fiberPar": {"powerMap": [[0, 0], [100, 87]]},
                    "co2Par": {},
                    "name": "not a group",
                },
                "galvoParam": {
                    "workSize": {"x": 110.0, "y": 110.0},
                    "bUseCorFile": true,
                    "szCorFile": "C:\\Users\\made-up-name\\lens\\table.cor",
                },
                "lmcExtParam": {"IOExtPara": {
                    "doorGpi": {"bEnable": false, "index": 7, "bLevel": false},
                    "redLightGpo": {"bEnable": true, "index": 2, "bLevel": true},
                }},
            }]},
            "penPars": {"params": [{}, {}]},
            "extMarkerPar": {"axisZParExt": {"setting": {"axisEnable": false, "axisId": 0}}},
        });

        let found = survey(
            root.path(),
            &[
                ("lcsparam.cfg", Some(Ok(doc.clone()))),
                (
                    "lcsparam_red.cfg",
                    Some(Err(crate::error::ServiceError::invalid_input(
                        "made-up failure\nsecond line",
                    ))),
                ),
            ],
        );

        assert_eq!(
            found,
            [
                "settings files in the folder: (other) lcsparam.cfg other.CFG",
                "lcsparam.cfg: 1 source record(s), 2 pen(s), laser type 1, \
                 laser settings groups: co2Par fiberPar, field 110.0 x 110.0 mm, \
                 correction file used: true, correction file type: cor, \
                 ports: redLightGpo index 2 level true, \
                 Z axis on: false, id 0, rotary: missing",
                "lcsparam.cfg: keys in co2Par: none",
                "lcsparam.cfg: keys in fiberPar: powerMap",
                "lcsparam.cfg: pen keys: none",
                "lcsparam.cfg: pulse width changeable: missing",
                "lcsparam_red.cfg: could not be read: made-up failuresecond line",
            ]
        );
        // Neither the folder the table is in nor a power curve is noted.
        let all = found.join(" ");
        assert!(
            !all.contains("made-up-name") && !all.contains("87"),
            "{all}"
        );
    }

    #[test]
    fn a_folder_that_is_not_there_is_a_note_too() {
        let found = survey(
            Path::new("/made-up/missing"),
            &[("lcsparam.cfg", None), ("lcsparam_red.cfg", None)],
        );
        assert_eq!(
            found,
            [
                "settings files in the folder: none",
                "lcsparam.cfg: not there",
                "lcsparam_red.cfg: not there",
            ]
        );
    }

    #[test]
    fn notes_travel_behind_a_message_and_come_off_again() {
        let notes = Notes {
            findings: vec!["one \"quoted\" note".to_owned(), "two".to_owned()],
            shape: None,
        };
        let sent = attach("Unsupported laser mode 1.", &notes);
        assert_eq!(
            detach(&sent),
            ("Unsupported laser mode 1.".to_owned(), notes.clone())
        );
        // The program that started the reader may put its own words around it.
        let wrapped = format!("Parameter reader exited with 1. {sent}");
        assert_eq!(
            detach(&wrapped),
            (
                "Parameter reader exited with 1. Unsupported laser mode 1.".to_owned(),
                notes
            )
        );
        assert_eq!(attach("Plain.", &Notes::default()), "Plain.");
        assert_eq!(detach("Plain."), ("Plain.".to_owned(), Notes::default()));
        // A line that only looks like notes is left where it is.
        let odd = "Message\n#found not json";
        assert_eq!(detach(odd), (odd.to_owned(), Notes::default()));
    }

    fn mopa_doc(pulse_width_changeable: bool) -> Value {
        json!({
            "__SERIALIZE__INFORMATION__": {"version": "2.4.1"},
            "lmcPars": {"params": [{
                "laserParam": {
                    "laserType": 3,
                    "mopaPar": {"powerMap": [0, 87], "leakType": 1},
                    "co2Par": {},
                },
                "lmcExtParam": {
                    "laserExtPara": {"laserExtParaMOPA": {
                        "fMinPWMFreq": 20.0,
                        "bPulseWidthEnable": pulse_width_changeable,
                    }},
                    "IOExtPara": {"doorGpi": {"bEnable": true, "index": 7, "bLevel": false}},
                },
            }]},
            "penPars": {"params": [{"pulseWidth": 25.0, "mopaPulse": 100}]},
        })
    }

    fn survey_of(doc: Value) -> Vec<String> {
        survey(
            Path::new("/made-up/missing"),
            &[("lcsparam_red.cfg", Some(Ok(doc)))],
        )
    }

    #[test]
    fn findings_list_key_names_inside_each_group() {
        let found = survey_of(mopa_doc(true));
        for line in [
            "lcsparam_red.cfg: keys in co2Par: none",
            "lcsparam_red.cfg: keys in mopaPar: leakType, powerMap",
            "lcsparam_red.cfg: keys in laserExtPara: \
             laserExtParaMOPA.bPulseWidthEnable, laserExtParaMOPA.fMinPWMFreq",
            "lcsparam_red.cfg: pen keys: mopaPulse, pulseWidth",
            "lcsparam_red.cfg: leak type: 1",
            r#"lcsparam_red.cfg: software: {"version":"2.4.1"}"#,
        ] {
            assert!(
                found.iter().any(|found| found == line),
                "{line}\n{found:#?}"
            );
        }
        // The ports have a line of their own already, and power table values stay private.
        let all = found.join("\n");
        assert!(!all.contains("keys in IOExtPara"), "{all}");
        assert!(
            !all.contains("87") && all.contains("fMinPWMFreq=20.0"),
            "{all}"
        );
    }

    #[test]
    fn findings_say_whether_pulse_width_can_change() {
        assert!(
            survey_of(mopa_doc(true))
                .contains(&"lcsparam_red.cfg: pulse width changeable: yes".to_owned())
        );
        assert!(
            survey_of(mopa_doc(false))
                .contains(&"lcsparam_red.cfg: pulse width changeable: no".to_owned())
        );
    }

    #[test]
    fn findings_list_uiparam_key_names_only() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("uiparam.cfg"),
            beambench_galvo::bsl::settings_file::encode_settings(
                &json!({"fBestFocalDistance": 92.04, "szOwner": "private words"}),
            ),
        )
        .unwrap();
        let found = survey(root.path(), &[("lcsparam.cfg", None)]);
        assert_eq!(
            found.last().unwrap(),
            "uiparam.cfg keys: fBestFocalDistance, szOwner"
        );
        let all = found.join("\n");
        assert!(!all.contains("92.04") && !all.contains("private"), "{all}");
    }
}
