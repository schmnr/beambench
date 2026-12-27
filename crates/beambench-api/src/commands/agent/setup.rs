//! Offline inputs for the device setup and first-connection dialogs.
use beambench_core::{
    galvo::{GalvoSourceKind, JCZ_MOPA_PRESET_WIDTHS_NS},
    import_galvo_cfg::GalvoConfigImportReport,
};
use serde_json::{Value, json};

/// Merge only the fields the import identified. A setup draft may still be
/// incomplete, so applying a finished profile here would lose unresolved data.
pub(super) fn merge(data: &Value) -> Result<Value, String> {
    let report: GalvoConfigImportReport =
        serde_json::from_value(data["report"].clone()).map_err(|e| e.to_string())?;
    let config = report.config;
    let mut draft = if data["draft"].is_null() {
        json!({"schema_version":1,"unresolved":[],
        "galvo":{"swap_xy":false,"flip_x":false,"flip_y":false,"pointer_offset_x_mm":0,"pointer_offset_y_mm":0,"sources":[],"timing":{}}})
    } else {
        data["draft"].clone()
    };
    let err = "Malformed setup draft.";
    let galvo = draft
        .get_mut("galvo")
        .and_then(Value::as_object_mut)
        .ok_or(err)?;
    let mut imported = serde_json::to_value(&config).map_err(|e| e.to_string())?;
    for key in [
        "field_width_mm",
        "field_height_mm",
        "swap_xy",
        "flip_x",
        "flip_y",
        "pointer_offset_x_mm",
        "pointer_offset_y_mm",
    ] {
        if !imported[key].is_null() {
            galvo.insert(key.to_owned(), imported[key].take());
        }
    }
    let timing = galvo
        .entry("timing")
        .or_insert(json!({}))
        .as_object_mut()
        .ok_or(err)?;
    if let Value::Object(fields) = imported["timing"].take() {
        timing.extend(fields);
    }
    if let Some(kind) = config.source_kind {
        use GalvoSourceKind::*;
        let sources = galvo
            .get_mut("sources")
            .and_then(Value::as_array_mut)
            .ok_or(err)?;
        let widths = if kind == Fiber && config.mopa_pulse_width_capable == Some(true) {
            json!(JCZ_MOPA_PRESET_WIDTHS_NS)
        } else {
            json!([])
        };
        if let Some(s) = sources
            .iter_mut()
            .find(|s| s["kind"] == imported["source_kind"])
        {
            for k in [
                "frequency_khz_min",
                "frequency_khz_max",
                "default_frequency_khz",
            ] {
                if !imported[k].is_null() {
                    s[k] = imported[k].take();
                }
            }
            if kind == Fiber
                && config.mopa_pulse_width_capable.is_some()
                && (config.mopa_pulse_width_capable == Some(false)
                    || !s["pulse_widths_ns"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty()))
            {
                s["pulse_widths_ns"] = widths;
            }
        } else {
            let low = config
                .frequency_khz_min
                .unwrap_or(if kind == Fiber { 20. } else { 1. });
            let high = config
                .frequency_khz_max
                .unwrap_or(if kind == Co2 { 100. } else { 200. });
            let name = match kind {
                Fiber => "Fiber",
                Co2 => "CO2",
                Uv => "UV",
                Diode => "Diode",
            };
            sources.push(json!({"id":format!("source-{}",sources.len()+1),"kind":kind,"name":name,"max_power_percent":100,
                "frequency_khz_min":low,"frequency_khz_max":high,"default_frequency_khz":config.default_frequency_khz.unwrap_or(30.).max(low).min(high),"pulse_widths_ns":widths}));
        }
    }
    let draft_fields = draft.as_object_mut().ok_or(err)?;
    let provenance = draft_fields
        .entry("provenance")
        .or_insert(json!([]))
        .as_array_mut()
        .ok_or(err)?;
    provenance.extend(report.fields.iter().map(
        |f| json!({"field":f.field,"file":report.file_name,"key":f.source_key,"kind":"copied"}),
    ));
    let warnings = draft_fields
        .entry("warnings")
        .or_insert(json!([]))
        .as_array_mut()
        .ok_or(err)?;
    warnings.extend(report.warnings.into_iter().map(Value::String));
    if let Some(file) = config.referenced_cor_file {
        warnings.push(json!(format!(
            "Load lens correction file {file} separately."
        )))
    }
    Ok(draft)
}

pub(super) fn events(data: &Value) -> Result<Value, String> {
    let text = data["text"].as_str().ok_or("Expected event CSV.")?;
    let mut lines = text.trim().lines();
    if text.len() > 512 * 1024 || lines.next().map(str::trim) != Some("ms,direction,length") {
        return Err("format".into());
    }
    let mut samples = vec![];
    let (mut elapsed, mut bytes, mut inbound, mut count) = (0, 0_u64, 0, 0);
    for line in lines {
        let mut fields = line.trim().split(',');
        let parse = |s: &str, max: usize| {
            if s.len() > max || !s.bytes().all(|b| b.is_ascii_digit()) {
                return Err("format");
            }
            s.parse::<u64>().map_err(|_| "format")
        };
        let ms = parse(fields.next().ok_or("format")?, 6)?;
        let incoming = match fields.next() {
            Some("in") => true,
            Some("out") => false,
            _ => return Err("format".into()),
        };
        let length = parse(fields.next().ok_or("format")?, 7)?;
        if fields.next().is_some() || count >= 20000 {
            return Err("format".into());
        }
        if ms < elapsed || ms > 120000 || !(1..=1048576).contains(&length) {
            return Err("range".into());
        }
        elapsed = ms;
        bytes += length;
        count += 1;
        inbound += i32::from(incoming);
        if samples.len() < 16 {
            samples.push(json!({"ms":ms,"endpoint":if incoming{128}else{0},"length":length}))
        }
    }
    if count == 0 {
        return Err("format".into());
    }
    Ok(json!({"count":count,"inbound":inbound,"bytes":bytes,"elapsed":elapsed,"samples":samples}))
}

pub(super) fn qr(task: &str, data: &Value) -> Result<Value, String> {
    let field = |key: &str| data[key].as_str().unwrap_or_default();
    let payload = if task == "qr_wifi" {
        let escape = |s: &str| {
            s.replace('\\', "\\\\")
                .replace(';', "\\;")
                .replace(',', "\\,")
                .replace(':', "\\:")
                .replace('"', "\\\"")
        };
        let security = data["security"].as_str().unwrap_or("WPA");
        if field("ssid").is_empty() {
            return Err("Supply a Wi-Fi ssid".into());
        }
        format!(
            "WIFI:T:{};S:{};P:{};;",
            escape(security),
            escape(field("ssid")),
            escape(field("password"))
        )
    } else {
        let mut lines = vec!["BEGIN:VCARD".to_owned(), "VERSION:3.0".to_owned()];
        for (key, name) in [
            ("name", "FN"),
            ("org", "ORG"),
            ("phone", "TEL"),
            ("email", "EMAIL"),
        ] {
            let value = field(key);
            if !value.is_empty() {
                lines.push(format!("{name}:{value}"))
            }
        }
        lines.push("END:VCARD".into());
        lines.join("\n")
    };
    Ok(json!({"payload":payload}))
}
