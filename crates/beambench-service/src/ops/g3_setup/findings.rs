//! What a settings folder holds, in a few plain lines for a bug report.
//!
//! Beam Bench has been run on one kind of laser with this board. When setup
//! meets another, its owner cannot be expected to say how it differs, so
//! setup notes it: which settings files are there, what kind of source each
//! one describes, and which inputs and outputs the laser's own software has
//! switched on. Names and settings only. Nothing here copies a file, a
//! correction table or a power curve.
use serde_json::Value;
use std::path::Path;

/// The settings files setup reads, one for each laser source.
const FILES: [&str; 2] = ["lcsparam.cfg", "lcsparam_red.cfg"];
/// The reader is built for Intel only. Elsewhere the survey is still tested.
macro_rules! reader_only {
    ($item:item) => {
        #[cfg_attr(
            not(all(any(windows, target_os = "macos"), target_arch = "x86_64")),
            allow(dead_code)
        )]
        $item
    };
}

/// Starts the line that carries the notes behind the message of a failure.
/// The reader runs in a program of its own, and that program's error text is
/// all that comes back from it.
const MARK: &str = "\n#found ";
reader_only! {
    const MAX_LINE: usize = 600;
}
reader_only! {
    const MAX_NAMES: usize = 24;
}

reader_only! {
fn clip(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .take(MAX_LINE)
        .collect()
}
}

reader_only! {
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
}

reader_only! {
fn shown(value: Option<&Value>) -> String {
    match value {
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(_) => "(set)".to_owned(),
        None => "missing".to_owned(),
    }
}
}

reader_only! {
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
}

reader_only! {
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
}

reader_only! {
/// Note what the settings folder holds. Never fails: what cannot be read is
/// itself a note. `has` says whether a settings file is there and `read`
/// gives it as JSON, or says why it could not.
pub(super) fn survey(
    root: &Path,
    has: &dyn Fn(&Path) -> bool,
    read: &dyn Fn(&Path) -> Result<Value, String>,
) -> Vec<String> {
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
    for file in FILES {
        let path = config.join(file);
        let note = if !has(&path) {
            "not there".to_owned()
        } else {
            match read(&path) {
                Ok(doc) => describe(&doc),
                Err(error) => format!("could not be read: {error}"),
            }
        };
        found.push(clip(&format!("{file}: {note}")));
    }
    found
}
}

/// Put the notes behind the message of a failure.
pub(super) fn attach(message: &str, findings: &[String]) -> String {
    if findings.is_empty() {
        return message.to_owned();
    }
    match serde_json::to_string(findings) {
        Ok(line) => format!("{message}{MARK}{line}"),
        Err(_) => message.to_owned(),
    }
}

/// Take the notes out of a message again: the message as its reader should
/// see it, and the notes.
pub(super) fn detach(message: &str) -> (String, Vec<String>) {
    let Some(at) = message.rfind(MARK) else {
        return (message.to_owned(), Vec::new());
    };
    let line = &message[at + MARK.len()..];
    let (line, rest) = line.split_once('\n').unwrap_or((line, ""));
    match serde_json::from_str::<Vec<String>>(line.trim()) {
        Ok(findings) => {
            let rest = rest.trim();
            let mut text = message[..at].trim_end().to_owned();
            if !rest.is_empty() {
                text.push('\n');
                text.push_str(rest);
            }
            (text, findings)
        }
        Err(_) => (message.to_owned(), Vec::new()),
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

        let found = survey(root.path(), &|_| true, &|file| {
            if file.ends_with("lcsparam.cfg") {
                Ok(doc.clone())
            } else {
                Err("made-up failure\nsecond line".to_owned())
            }
        });

        assert_eq!(
            found,
            [
                "settings files in the folder: (other) lcsparam.cfg other.CFG",
                "lcsparam.cfg: 1 source record(s), 2 pen(s), laser type 1, \
                 laser settings groups: co2Par fiberPar, field 110.0 x 110.0 mm, \
                 correction file used: true, correction file type: cor, \
                 ports: redLightGpo index 2 level true, \
                 Z axis on: false, id 0, rotary: missing",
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
            &|file| file.is_file(),
            &|_| unreachable!("a file that is not there is not read"),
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
        let notes = vec!["one \"quoted\" note".to_owned(), "two".to_owned()];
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
        assert_eq!(attach("Plain.", &[]), "Plain.");
        assert_eq!(detach("Plain."), ("Plain.".to_owned(), Vec::new()));
        // A line that only looks like notes is left where it is.
        let odd = "Message\n#found not json";
        assert_eq!(detach(odd), (odd.to_owned(), Vec::new()));
    }
}
