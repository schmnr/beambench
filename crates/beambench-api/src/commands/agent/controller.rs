//! Calculation-only counterparts of the controller editors. Never open a connection.
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn number(v: &Value) -> Result<f64, String> {
    v.as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| "Expected a finite number.".to_string())
}
fn imported(v: &Value) -> Option<f64> {
    if let Some(s) = v.as_str() {
        let s = s.trim();
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            return u32::from_str_radix(hex, 16).ok().map(f64::from);
        }
        return s.parse::<f64>().ok().filter(|v| v.is_finite());
    }
    v.as_f64()
}
fn calibrate(data: &Value, ruida: bool) -> Result<Value, String> {
    let (current, requested, measured) = (
        number(&data["current"])?,
        number(&data["requested"])?,
        number(&data["measured"])?,
    );
    let ratio = if ruida {
        measured / requested
    } else {
        requested / measured
    };
    let raw = (current * ratio * 1000.).round();
    let next = raw / 1000.;
    let reason = if current <= 0. {
        "invalid_current"
    } else if [requested, measured]
        .iter()
        .any(|v| *v <= 0. || *v > 10000.)
    {
        "invalid_distance"
    } else if !(0.2..=5.).contains(&ratio) {
        "ratio_out_of_bounds"
    } else if ruida && !(0.1..=500.).contains(&next) {
        "step_out_of_bounds"
    } else if !ruida && !(1.0..=100000.).contains(&next) {
        "steps_out_of_bounds"
    } else if ruida {
        return Ok(json!({"ok":true,"newStepLengthUm":next,"newRaw":raw as u64,"ratio":ratio}));
    } else {
        return Ok(json!({"ok":true,"newStepsPerMm":next,"ratio":ratio}));
    };
    Ok(json!({"ok":false,"reason":reason}))
}

fn parse_document(text: &str, grbl: bool) -> Option<Value> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if grbl && !text.starts_with(['{', '[']) {
        let lines = text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with([';', '#']))
            .map(|s| {
                s.split_once('=').map_or(
                    Value::Null,
                    |(key, v)| json!({"ID":key.trim(),"Value":v.trim()}),
                )
            })
            .collect::<Vec<_>>();
        return (!lines.is_empty()).then_some(Value::Array(lines));
    }
    let mut doc: Value = serde_json::from_str(text).ok()?;
    if doc["Settings"].is_array() {
        return Some(doc["Settings"].take());
    }
    if doc["settings"].is_array() || doc["settings"].is_object() {
        return Some(doc["settings"].take());
    }
    (doc.is_array() || doc.is_object()).then_some(doc)
}
fn first<'a>(row: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter()
        .find_map(|k| row.get(k).filter(|v| !v.is_null()))
        .unwrap_or(&Value::Null)
}

fn import_grbl(doc: Value, live: &Value) -> Value {
    let mut staged = BTreeMap::new();
    let mut skipped = 0;
    let mut consume = |key: &str, value: &Value| {
        let key = key.trim().strip_prefix('$').unwrap_or(key.trim());
        let id = key
            .parse::<u16>()
            .ok()
            .filter(|_| key.bytes().all(|b| b.is_ascii_digit()));
        let n = imported(value).or_else(|| value.as_bool().map(|v| f64::from(u8::from(v))));
        if let (Some(id), Some(n)) = (id, n) {
            staged.insert(id, n);
        } else {
            skipped += 1
        }
    };
    if let Some(map) = doc.as_object() {
        for (k, v) in map {
            consume(k, v)
        }
    }
    if let Some(rows) = doc.as_array() {
        for row in rows {
            let key = first(row, &["ID", "id", "key", "Key"]);
            let value = first(row, &["Value", "value"]);
            if let Some(id) = key.as_u64() {
                consume(&id.to_string(), value)
            } else {
                consume(key.as_str().unwrap_or(""), value)
            }
        }
    }
    if staged.is_empty() {
        return json!({"ok":false,"error":"no_grbl_settings"});
    }
    let mut settings = json!({});
    let mut changes = vec![];
    let mut values = Some(Vec::new());
    for (id, n) in staged {
        let key = format!("${id}");
        let old = live[&key].as_str().unwrap_or("");
        let text = n.to_string();
        settings[&key] = json!(text);
        if imported(&live[&key]) == Some(n) {
            continue;
        }
        if old.is_empty() {
            values = None
        }
        if let Some(pairs) = &mut values {
            pairs.push((id, n))
        }
        changes.push(json!({"key":key,"id":id,"oldValue":old,"newValue":text,"numericValue":n}));
    }
    json!({"ok":true,"settings":settings,"skippedCount":skipped,"changes":changes,"values":values})
}

fn address(id: &Value) -> Option<u16> {
    if let Some(n) = id.as_u64() {
        return n.try_into().ok();
    }
    let s = id.as_str()?.trim();
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    u16::from_str_radix(hex, 16).ok()
}
fn import_ruida(doc: Value, settings: &[Value]) -> Result<Value, String> {
    let mut known = BTreeMap::new();
    let mut keys = BTreeMap::new();
    for spec in settings {
        let addr = address(&spec["address"]).ok_or("Invalid Ruida register.")?;
        if number(&spec["scale"])? <= 0. {
            return Err("Invalid scale.".into());
        }
        number(&spec["raw_min"])?;
        number(&spec["raw_max"])?;
        known.insert(addr, spec);
        keys.insert(spec["key"].as_str().ok_or("Expected setting key.")?, addr);
    }
    let mut staged = BTreeMap::new();
    let mut skipped = 0;
    let mut consume = |addr: Option<u16>, v: &Value, explicit: bool| {
        let Some((addr, spec)) = addr.and_then(|a| known.get_key_value(&a)) else {
            skipped += 1;
            return;
        };
        let Some(mut n) = imported(v) else {
            skipped += 1;
            return;
        };
        if !explicit && spec["value_kind"] == "number" {
            n *= spec["scale"].as_f64().unwrap()
        }
        let raw = n.round();
        if raw < spec["raw_min"].as_f64().unwrap()
            || raw > spec["raw_max"].as_f64().unwrap()
            || (spec["value_kind"] == "return_position" && (raw as u64 & 0xc000) == 0xc000)
        {
            skipped += 1;
            return;
        }
        staged.insert(*addr, raw as u64);
    };
    if let Some(map) = doc.as_object() {
        for (key, v) in map {
            consume(
                address(&json!(key)).or_else(|| keys.get(key.as_str()).copied()),
                v,
                false,
            );
        }
    }
    if let Some(rows) = doc.as_array() {
        for row in rows {
            let addr = address(first(row, &["address", "ID", "id"]))
                .or_else(|| keys.get(row["key"].as_str()?).copied());
            if let Some(raw) = row.get("raw_value") {
                consume(addr, raw, true)
            } else {
                consume(
                    addr,
                    first(row, &["Value", "value", "display_value"]),
                    false,
                )
            }
        }
    }
    if staged.is_empty() {
        return Ok(json!({"ok":false,"error":"no_allowlisted_settings"}));
    }
    let mut changes = vec![];
    for spec in settings {
        let Some(&raw) = staged.get(&address(&spec["address"]).unwrap()) else {
            continue;
        };
        let old = &spec["raw_value"];
        if old.as_f64() == Some(raw as f64) {
            continue;
        }
        let scale = if spec["value_kind"] == "number" {
            number(&spec["scale"])?
        } else {
            1.
        };
        let shown = (raw as f64 / scale * 1000.).round() / 1000.;
        let new_raw = (shown * scale).round();
        if old.as_f64() == Some(new_raw) {
            continue;
        }
        let next = (new_raw >= number(&spec["raw_min"])? && new_raw <= number(&spec["raw_max"])?)
            .then_some(new_raw as u64);
        changes
            .push(json!({"setting":spec,"oldRaw":old,"newRaw":next,"inputText":shown.to_string()}));
    }
    Ok(json!({"ok":true,"rawByAddress":staged,"skippedCount":skipped,"changes":changes}))
}
pub(super) fn calculate(task: &str, data: &Value) -> Result<Value, String> {
    let grbl = task.starts_with("grbl_");
    let settings = &data["settings"];
    if matches!(task, "grbl_calibrate" | "ruida_calibrate") {
        return calibrate(data, !grbl);
    }
    if !matches!(
        task,
        "grbl_import" | "grbl_export" | "grbl_profile" | "ruida_import" | "ruida_export"
    ) {
        return Err(
            "Unknown calculation on this host. Use task list or host serve --workspace.".into(),
        );
    }
    if grbl
        && !settings
            .as_object()
            .is_some_and(|o| o.values().all(Value::is_string))
    {
        return Err("Expected a map of GRBL setting strings.".into());
    }
    if !grbl && !settings.is_array() {
        return Err("Expected an array of Ruida settings.".into());
    }
    if task == "grbl_profile" {
        let mut result = json!({});
        let positive = |key: &str| imported(&settings[key]).filter(|n| *n > 0.);
        if let Some(s) = positive("$30") {
            result["s_value_max"] = json!(s.round())
        }
        if let Some(speed) = ["$110", "$111"]
            .into_iter()
            .filter_map(positive)
            .reduce(f64::min)
        {
            result["max_speed_mm_min"] = json!(speed.round())
        }
        return Ok(result);
    }
    if task.ends_with("_export") {
        let rows = if grbl {
            settings.clone()
        } else {
            Value::Array(settings.as_array().unwrap().iter().map(|s|json!({
            "address":s["address"],"id":s["id"],"key":s["key"],"raw_value":s["raw_value"],"display_value":s["display_value"]
        })).collect())
        };
        return Ok(
            json!({"format":if grbl{"beambench-grbl-settings"}else{"beambench-ruida-settings"},"version":1,
            "profile_name":data["profile_name"],"exported_at":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true),"settings":rows}),
        );
    }
    let Some(doc) = parse_document(
        data["text"].as_str().ok_or("Expected settings text.")?,
        grbl,
    ) else {
        return Ok(json!({"ok":false,"error":"invalid_format"}));
    };
    if grbl {
        Ok(import_grbl(doc, settings))
    } else {
        import_ruida(doc, settings.as_array().unwrap())
    }
}

/// Fit the same orientation-preserving rigid correction as the nine-point editor.
pub(super) fn alignment(data: &Value) -> Result<Value, String> {
    let lens = &data["lens"];
    let center = &data["center"];
    let (cx, cy) = (number(&center["x"])?, number(&center["y"])?);
    let (ox, oy) = (number(&lens["offset_x_mm"])?, number(&lens["offset_y_mm"])?);
    let half = number(&lens["work_area_mm"])? / 2.;
    let mut rows = Vec::<[f64; 4]>::new();
    let mut mean = [0.; 4];
    let invalid = "Invalid nine-point grid.";
    for line in data["text"].as_str().ok_or(invalid)?.trim().lines() {
        let mut row = [0.; 4];
        let mut words = line.split_whitespace();
        for (i, value) in row.iter_mut().enumerate() {
            let word = words.next().ok_or(invalid)?;
            if word.contains(['e', 'E']) {
                return Err(invalid.into());
            }
            *value = word.replace(',', ".").parse::<f64>().map_err(|_| invalid)?;
            if !value.is_finite() || value.abs() > half + if i < 2 { 0. } else { 2. } {
                return Err(invalid.into());
            }
            mean[i] += *value;
        }
        if rows.len() >= 9 || words.next().is_some() || rows.iter().any(|r| r[..2] == row[..2]) {
            return Err(invalid.into());
        }
        rows.push(row);
    }
    for i in 0..2 {
        let mut axis = rows.iter().map(|r| r[i]).collect::<Vec<_>>();
        axis.sort_by(f64::total_cmp);
        axis.dedup();
        if axis.len() != 3 || rows.len() != 9 {
            return Err(invalid.into());
        }
    }
    let [tx, ty, mx, my] = mean.map(|v| v / 9.);
    let (mut dot, mut cross) = (0., 0.);
    for &[x, y, u, v] in &rows {
        dot += (x - tx) * (u - mx) + (y - ty) * (v - my);
        cross += (x - tx) * (v - my) - (y - ty) * (u - mx);
    }
    if dot <= 0. || !dot.is_finite() || !cross.is_finite() {
        return Err(invalid.into());
    }
    let angle = cross.atan2(dot);
    let (s, c) = angle.sin_cos();
    let rotate = |x: f64, y: f64| (x * c - y * s, x * s + y * c);
    let (x, y) = rotate(tx + ox - cx, ty + oy - cy);
    let (dx, dy) = (x + cx - mx, y + cy - my);
    let mut max = 0_f64;
    let mut sum = 0.;
    for [x, y, u, v] in rows {
        let (a, b) = rotate(x - tx, y - ty);
        let error = (a + mx - u).hypot(b + my - v);
        max = max.max(error);
        sum += error * error;
    }
    Ok(
        json!({"correction":{"offset_x_mm":dx,"offset_y_mm":dy,"rotation_deg":number(&lens["rotation_deg"])?-angle.to_degrees()},
        "rms":(sum/9.).sqrt(),"max":max,"allowed": angle.abs()<=2_f64.to_radians() && max<=0.1 && (dx-ox).hypot(dy-oy)<=2.}),
    )
}
