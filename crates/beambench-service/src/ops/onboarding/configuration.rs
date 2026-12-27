//! Read-only, opt-in evidence from a selected installation. Never return source paths,
//! unparsed text, library output or the contents of unrelated settings.
use crate::ops::{
    bsl_setup,
    camera::{bsl_height, bsl_lens},
};
use serde_json::{Map, Value, json};
use std::{fs, io::Read, path::Path};

pub(super) fn eligible(p: &Path, dir: bool) -> bool {
    let Ok(m) = fs::symlink_metadata(p) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !m.is_symlink() && if dir { m.is_dir() } else { m.is_file() }
}
fn read(p: &Path, cap: usize) -> Option<Vec<u8>> {
    if !eligible(p, false) {
        return None;
    }
    let mut out = vec![];
    fs::File::open(p)
        .ok()?
        .take(cap as u64 + 1)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() <= cap).then_some(out)
}

// Temporary isolated input ensures grid references cannot select other user files.
fn factory(root: &Path) -> Option<Value> {
    let config = root.join("config");
    if !eligible(&config, true) {
        return None;
    }
    let dir = tempfile::tempdir().ok()?;
    let target = dir.path();
    fs::create_dir(target.join("config")).ok()?;
    let mut count = 0;
    for name in ["lcsparam.cfg", "lcsparam_red.cfg"] {
        if let Some(data) = read(&config.join(name), 1024 * 1024) {
            fs::write(target.join("config").join(name), data).ok()?;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    for file in fs::read_dir(root)
        .ok()?
        .flatten()
        .take(1024)
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("cor"))
        })
        .take(12)
    {
        if let Some(data) = read(&file.path(), 1024 * 1024) {
            fs::write(target.join(file.file_name()), data).ok()?;
        }
    }
    let ccd = root.join("ccd");
    if eligible(&ccd, true)
        && let Ok(entries) = fs::read_dir(ccd)
    {
        for (n, entry) in entries.flatten().take(12).enumerate() {
            if !eligible(&entry.path(), true) {
                continue;
            }
            for name in ["hcalib.cfg", "calib.calib"] {
                if let Some(data) = read(&entry.path().join(name), 1024 * 1024) {
                    let dest = target.join("ccd").join(n.to_string());
                    fs::create_dir_all(&dest).ok()?;
                    fs::write(dest.join(name), data).ok()?;
                }
            }
        }
    }
    let Ok(draft) = bsl_setup::evidence_draft(target) else {
        return partial(target);
    };
    let g = draft.galvo;
    let mut fields = Map::new();
    let areas = draft
        .area
        .into_iter()
        .flat_map(|a| [a.red, a.blue])
        .flatten()
        .map(|area| {
            let p = area.profile;
            json!({"workAreaMm":p.work_area_mm,"sizeMm":p.galvo_size_mm,"swapXY":p.swap_xy,
            "reverseX":p.reverse_x,"reverseY":p.reverse_y,"rotationDeg":p.rotation_deg,
            "offsetMm":[p.offset_x_mm,p.offset_y_mm],"correctionSha256":p.grid_sha256,
            "lensMap":area.lens_map})
        })
        .collect::<Vec<_>>();
    let sources=g.sources.iter().map(|s|json!({"kind":s.kind,"mode":s.g3_laser_mode,
        "pwmCurve":s.pwm_duty_map_percent,"fiberCurve":s.fiber_power_map_percent,
        "pulseWidthsNs":s.pulse_widths_ns,"pulseDefaults":s.g3_pen_pulses,
        "frequencyKHz":if draft.provenance.iter().any(|p|p.field==format!("sources.{}.frequency_khz_min",s.id)){
          Some([s.frequency_khz_min,s.frequency_khz_max])}else{None}
    })).collect::<Vec<_>>();
    fields.insert(
        "travelMm".into(),
        json!([g.field_width_mm, g.field_height_mm]),
    );
    fields.insert("sourceProfiles".into(), json!(sources));
    fields.insert("calibration".into(), json!(areas));
    fields.insert(
        "lift".into(),
        json!({"index":g.g3_z_axis_index,"halfMmPulses":g.g3_lift_half_mm_pulses}),
    );
    fields.insert("sourceSelector".into(), json!(g.g3_source_selector));
    fields.insert("coverSetting".into(),json!({"input":g.cover_input_bit,"alarmHigh":g.cover_alarm_high,"physicallyVerified":false}));
    add_camera(&mut fields, draft.height_table, draft.camera_calibration);
    Some(
        json!({"kind":"factory","fields":fields,"unresolved":draft.unresolved,"warnings":draft.warnings.len()}),
    )
}

fn scanner(root: &Path, g: &Value) -> Option<Value> {
    use beambench_galvo::bsl::calibration::AreaProfile;
    use sha2::{Digest, Sha256};
    let file = g["szCorFile"].as_str()?.rsplit(['\\', '/']).next()?;
    if !file.to_ascii_lowercase().ends_with(".cor") || file.contains(':') || file.is_empty() {
        return None;
    }
    let path = root.join(file);
    let bytes = read(&path, 1024 * 1024)?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let numeric = beambench_galvo::bsl::lens_model::CorrectionTable::parse(&bytes).ok();
    let profile = AreaProfile {
        work_area_mm: g["workSize"]["x"].as_f64()?,
        galvo_size_mm: g["galvoSize"].as_f64()?,
        swap_xy: g["bXYFlip"].as_bool()?,
        reverse_x: g["bXInvert"].as_bool()?,
        reverse_y: g["bYInvert"].as_bool()?,
        rotation_deg: g["rotateAngle"].as_f64()?,
        offset_x_mm: g["offset"]["x"].as_f64()?,
        offset_y_mm: g["offset"]["y"].as_f64()?,
        grid_file: file.into(),
        grid_sha256: hash.clone(),
        lens_map_file: None,
    };
    let setup = profile.load(root).ok()?.setup();
    let map = bsl_setup::evidence_map(g, &path, &setup);
    Some(
        json!({"workAreaMm":profile.work_area_mm,"scanner":setup.scanner,
        "resolution":g["nResolution"].as_u64(),"correctionType":g["corType"].as_i64(),
        "usesCorrection":g["bUseCorFile"].as_bool(),"numericTable":numeric,"correctionSha256":hash,"lensMap":map}),
    )
}

// Unsupported source modes must not discard unrelated evidence or become runnable profiles.
fn partial(root: &Path) -> Option<Value> {
    use beambench_galvo::bsl::settings_file::decode_settings;
    let mut profiles = vec![];
    let mut calibration = vec![];
    let mut fields = Map::new();
    let mut unresolved = vec!["factoryProfile".to_owned()];
    for name in ["lcsparam.cfg", "lcsparam_red.cfg"] {
        let Some(bytes) = read(&root.join("config").join(name), 1024 * 1024) else {
            continue;
        };
        let Ok(doc) = decode_settings(&bytes) else {
            unresolved.push("sourceFile".into());
            continue;
        };
        let Some(records) = doc.pointer("/lmcPars/params").and_then(Value::as_array) else {
            continue;
        };
        for p in records.iter().take(2) {
            let laser = &p["laserParam"];
            let mode = laser["laserType"].as_u64();
            if !matches!(mode, Some(0 | 3)) {
                unresolved.push("sourceMode".into());
            }
            let curve =
                |k: &str| serde_json::from_value::<[f64; 11]>(laser[k]["powerMap"].clone()).ok();
            let g = &p["galvoParam"];
            let size = [g["workSize"]["x"].as_f64(), g["workSize"]["y"].as_f64()];
            let channel = profiles.len();
            if let Some(mut area) = scanner(root, g) {
                area["sourceIndex"] = json!(channel);
                if area["usesCorrection"] == false {
                    unresolved.push("correctionDisabledInFile".into());
                }
                if area["lensMap"].is_null() {
                    unresolved.push("lensMap".into());
                }
                calibration.push(area);
            } else {
                unresolved.push("correctionTable".into());
            }
            let pin = |k: &str| {
                let io = &p["lmcExtParam"]["IOExtPara"][k];
                json!({"enabled":io["bEnable"].as_bool(),"index":io["index"].as_u64(),"level":io["bLevel"].as_bool()})
            };
            let axis = &doc["extMarkerPar"]["axisZParExt"]["setting"];
            profiles.push(json!({"mode":mode,"workMm":size,"mopaCurve":curve("mopaPar"),"pwmCurve":curve("co2Par"),
                "coverSetting":pin("doorGpi"),"sourceSelector":pin("laserSourceGpo"),
                "lift":{"axis":axis["axisId"].as_u64(),"pitchPulse":axis["pitchPulse"].as_f64(),"screwPitch":axis["screwPitch"].as_f64()}}));
        }
    }
    if profiles.is_empty() {
        return None;
    }
    if profiles
        .iter()
        .all(|v| v["workMm"] == profiles[0]["workMm"])
        && profiles[0]["workMm"][0].is_number()
        && profiles[0]["workMm"][1].is_number()
    {
        fields.insert("travelMm".into(), profiles[0]["workMm"].clone());
    }
    if !calibration.is_empty() {
        fields.insert("calibration".into(), json!(calibration));
    }
    fields.insert("sourceProfiles".into(), json!(profiles));
    unresolved.sort();
    unresolved.dedup();
    let (height, camera) = bsl_setup::evidence_camera(root);
    add_camera(&mut fields, height, camera);
    Some(json!({"kind":"factory","fields":fields,"unresolved":unresolved,"warnings":1}))
}

fn add_camera(
    fields: &mut Map<String, Value>,
    height: Option<bsl_setup::BslHeightTableDraft>,
    camera_table: Option<bsl_setup::BslCameraCalibrationDraft>,
) {
    if let Some(t) = height
        && let Ok(text) = fs::read_to_string(t.path)
        && let Ok(points) = bsl_height::parse_points(&text)
    {
        fields.insert("focus".into(), json!({"sha256":t.sha256,"points":points}));
    }
    if let Some(c) = camera_table
        && let Ok(data) = fs::read(c.path)
        && let Ok(camera) = bsl_lens::parse_factory(&data)
    {
        fields.insert("camera".into(),json!({"sha256":c.sha256,"size":camera.size,"lens":camera.lens,"surface":camera.surface}));
    }
}
fn add(fields: &mut Map<String, Value>, key: &str, val: &str) {
    let k = key.trim().to_ascii_lowercase().replace(['_', ' ', '-'], "");
    let key = match k.as_str() {
        "workwidth" | "bedwidth" | "widthmm" | "travelxmm" | "workareax" | "$130" => "widthMm",
        "workheight" | "bedheight" | "heightmm" | "travelymm" | "workareay" | "$131" => "heightMm",
        "travelzmm" | "$132" => "depthMm",
        "baud" | "baudrate" => "baud",
        "svaluemax" | "spindlemaxrpm" | "$30" => "sMax",
        "svaluemin" | "$31" => "sMin",
        "lasermode" | "$32" => "laserMode",
        "xstepspermm" | "$100" => "stepsX",
        "ystepspermm" | "$101" => "stepsY",
        "zstepspermm" | "$102" => "stepsZ",
        "maxfeedx" | "$110" => "maxFeedX",
        "maxfeedy" | "$111" => "maxFeedY",
        "maxspeedmmpersec" => "maxSpeedMmPerSec",
        "maxpowerpercent" => "powerLimitPercent",
        "rotarydiametermm" => "rotaryDiameterMm",
        "focallengthmm" => "focalLengthMm",
        "firmwareversion" => "firmwareVersion",
        "softwareversion" => "softwareVersion",
        "protocol" | "controllerfamily" => "protocol",
        _ => return,
    };
    let v = val.trim().trim_matches('"');
    let value = match key {
        "protocol"
            if matches!(
                v.to_ascii_lowercase().as_str(),
                "grbl"
                    | "grblhal"
                    | "fluidnc"
                    | "marlin"
                    | "smoothieware"
                    | "bsl"
                    | "jcz"
                    | "lihuiyu"
            ) =>
        {
            json!(v.to_ascii_lowercase())
        }
        "protocol" => return,
        "softwareVersion" | "firmwareVersion" => {
            let parts = v
                .trim_start_matches(['v', 'V'])
                .split('.')
                .collect::<Vec<_>>();
            if !(2..=4).contains(&parts.len())
                || parts
                    .iter()
                    .any(|x| x.is_empty() || x.len() > 5 || !x.bytes().all(|b| b.is_ascii_digit()))
            {
                return;
            }
            json!(parts.join("."))
        }
        _ => {
            let Ok(n) = v.parse::<f64>() else { return };
            if !n.is_finite() || !(0.0..=10_000_000.).contains(&n) {
                return;
            }
            json!(n)
        }
    };
    if fields.get(key).is_some_and(|old| *old != value) {
        fields.insert(key.into(), Value::Null);
    } else {
        fields.insert(key.into(), value);
    }
}
fn values(v: &Value, out: &mut Map<String, Value>, depth: u8) {
    if depth > 4 {
        return;
    }
    if let Some(obj) = v.as_object() {
        for (k, v) in obj {
            match v {
                Value::String(s) => add(out, k, s),
                Value::Number(n) => add(out, k, &n.to_string()),
                Value::Object(_)
                    if matches!(
                        k.to_ascii_lowercase().as_str(),
                        "machine"
                            | "device"
                            | "laser"
                            | "controller"
                            | "workspace"
                            | "settings"
                            | "motion"
                            | "axes"
                            | "camera"
                            | "rotary"
                    ) =>
                {
                    values(v, out, depth + 1)
                }
                _ => {}
            }
        }
    }
}
fn generic(data: &str, json_file: bool) -> Option<Value> {
    let mut fields = Map::new();
    if json_file {
        values(
            &serde_json::from_str(data.trim_start_matches('\u{feff}')).ok()?,
            &mut fields,
            0,
        );
    } else {
        for line in data.lines().filter(|l| l.len() <= 256) {
            let Some((k, v)) = line.split_once(['=', ':']) else {
                continue;
            };
            add(&mut fields, k, v.split([';', '#']).next().unwrap_or(""));
        }
    }
    let conflicts = fields
        .iter()
        .filter(|(_, v)| v.is_null())
        .map(|(k, _)| k.clone())
        .collect::<Vec<_>>();
    fields.retain(|_, v| !v.is_null());
    (!fields.is_empty()).then(|| json!({"kind":"settings","fields":fields,"unresolved":conflicts}))
}

// A version-looking folder suffix is a hint only. Do not expose the folder itself.
fn version_hint(root: &Path) -> Option<String> {
    let name = root.file_name()?.to_str()?;
    let v = name
        .split(['_', ' ', '-'])
        .filter_map(|token| token.strip_prefix(['v', 'V']))
        .find(|token| {
            let parts = token.split('.').collect::<Vec<_>>();
            (2..=4).contains(&parts.len())
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit()))
        })?;
    Some(v.into())
}

// The generic path intentionally has no controller-specific parser or SDK.
// Only extract numeric presets. The container format says nothing about the active driver or units.
fn pen_evidence(doc: &Value) -> Option<Value> {
    let mut groups = Map::new();
    for (path, group) in [
        ("/penPars/params", "saved"),
        ("/defalutPenPars/params", "defaults"),
        (
            "/lmcPars/params/0/lmcExtParam/penParsLibrary/params",
            "library",
        ),
    ] {
        let Some(pens) = doc.pointer(path).and_then(Value::as_array) else {
            continue;
        };
        let mut rows = vec![];
        for (slot, p) in pens.iter().take(256).enumerate() {
            let mut row = Map::new();
            for key in ["laserPower", "laserFreq", "pulseWidth", "mopaPulse"] {
                if let Some(n) = p[key].as_f64().filter(|x| (0.0..=1e9).contains(x)) {
                    row.insert(key.into(), json!(n));
                }
            }
            if row.len() >= 2 {
                row.insert("slot".into(), json!(slot));
                rows.push(row);
            }
        }
        if !rows.is_empty() {
            groups.insert(group.into(), json!(rows));
        }
    }
    if groups.is_empty() {
        None
    } else {
        Some(Value::Object(groups))
    }
}

fn neutral(root: &Path) -> Option<Value> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    let mut fields = Map::new();
    let mut bins = vec![];
    let mut presets = vec![];
    let mut used = 0;
    let mut cameras = vec![];
    let mut tables = vec![];
    let mut dirs = vec![root.to_owned()];
    for folder in [
        "config",
        "settings",
        "calibration",
        "camera",
        "ccd",
        "profiles",
        "logs",
    ] {
        let dir = root.join(folder);
        if !eligible(&dir, true) {
            continue;
        }
        dirs.push(dir.clone());
        if matches!(folder, "ccd" | "camera" | "calibration")
            && let Ok(iter) = fs::read_dir(&dir)
        {
            dirs.extend(
                iter.flatten()
                    .take(64)
                    .map(|e| e.path())
                    .filter(|p| eligible(p, true))
                    .take(8),
            );
        }
    }
    let mut history = std::collections::BTreeMap::<&str, usize>::new();
    let mut log_versions = std::collections::BTreeSet::new();
    let mut budget = 16 * 1024 * 1024;
    for dir in dirs {
        let Ok(iter) = fs::read_dir(&dir) else {
            continue;
        };
        let mut files = iter
            .flatten()
            .take(1024)
            .map(|e| e.path())
            .collect::<Vec<_>>();
        files.sort();
        for p in files.into_iter().rev() {
            let ext = p
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            let name = p
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            let log = dir == root.join("logs") && matches!(ext.as_str(), "log" | "txt");
            let lens = matches!(ext.as_str(), "cor" | "ctb");
            let related = [
                "calib",
                "param",
                "focus",
                "lens",
                "galvo",
                "laser",
                "machine",
                "axis",
                "motor",
                "source",
                "controller",
                "power",
                "rotary",
                "pulse",
                "camera",
                "device",
                "pen",
                "frequency",
            ]
            .iter()
            .any(|s| name.contains(s));
            if !(log
                || lens
                || ext == "calib"
                || (related
                    && matches!(ext.as_str(), "cfg" | "ini" | "json" | "dat" | "csv" | "txt")))
            {
                continue;
            }
            if [
                "key",
                "licen",
                "account",
                "password",
                "token",
                "secret",
                "login",
                "user",
                "network",
                "uiparam",
                "profilepic",
            ]
            .iter()
            .any(|s| name.contains(s))
            {
                continue;
            }
            let Some(b) = read(&p, 1024 * 1024) else {
                continue;
            };
            if b.is_empty() || b.len() > budget {
                continue;
            }
            budget -= b.len();
            let text = std::str::from_utf8(&b).unwrap_or("");
            if log {
                for line in text.lines().take(5000) {
                    if line.len() <= 4096
                        && line.contains("==>")
                        && let Some(tag) = super::actions::classify(line)
                    {
                        *history.entry(tag).or_default() += 1;
                    }
                    if let Some((k, v)) = line.trim().split_once(':')
                        && matches!(
                            k.trim().to_ascii_lowercase().as_str(),
                            "version" | "app version" | "software version" | "firmware version"
                        )
                    {
                        let mut a = Map::new();
                        let tag = if k.to_lowercase().starts_with("firmware") {
                            "firmwareVersion"
                        } else {
                            "softwareVersion"
                        };
                        add(
                            &mut a,
                            tag,
                            v.trim()
                                .trim_start_matches(|c: char| c.is_ascii_alphabetic()),
                        );
                        if let Some(s) = a.get(tag).and_then(Value::as_str)
                            && log_versions.len() < 12
                        {
                            log_versions.insert((tag, s.to_owned()));
                        }
                    }
                }
                continue;
            }
            if presets.len() < 8 && matches!(ext.as_str(), "cfg" | "dat" | "json") {
                let decoded = if b.starts_with(&[1, 0, 0, 0, 0, 0, 0, 0]) {
                    beambench_galvo::bsl::settings_file::decode_settings(&b).ok()
                } else {
                    serde_json::from_slice::<Value>(&b).ok()
                };
                if let Some(rows) = decoded.as_ref().and_then(pen_evidence) {
                    presets
                        .push(json!({"sha256":format!("{:x}",Sha256::digest(&b)),"groups":rows}));
                }
            }
            if lens
                || (matches!(ext.as_str(), "cfg" | "dat") && (text.is_empty() || b.contains(&0)))
            {
                if bins.len() >= 16 {
                    continue;
                }
                let mut item = json!({"role":if lens{"correctionCandidate"}else{"opaqueParameters"},"format":ext,"bytes":b.len(),"sha256":format!("{:x}",Sha256::digest(&b))});
                if used + b.len() <= 2 * 1024 * 1024 {
                    item["privateBase64"] = json!(STANDARD.encode(&b));
                    used += b.len();
                }
                bins.push(item);
                continue;
            }
            if tables.len() < 8 {
                let mut rows = std::collections::BTreeMap::new();
                for line in text.lines().take(4096) {
                    let Some((k, v)) = line.split_once('=') else {
                        continue;
                    };
                    let key = k.trim().to_ascii_lowercase();
                    let Some(n) = key
                        .strip_prefix("point")
                        .and_then(|x| x.parse::<usize>().ok())
                    else {
                        continue;
                    };
                    let Some(values) = v
                        .split(',')
                        .map(|s| {
                            s.trim()
                                .parse::<f64>()
                                .ok()
                                .filter(|v| v.is_finite() && v.abs() < 1e8)
                        })
                        .collect::<Option<Vec<_>>>()
                    else {
                        continue;
                    };
                    if (2..=4).contains(&values.len()) && n <= 1024 {
                        rows.insert(n, values);
                    }
                }
                if rows.len() >= 3
                    && rows.keys().copied().eq(0..rows.len())
                    && rows.values().all(|v| v.len() == rows[&0].len())
                {
                    tables.push(rows.into_values().collect::<Vec<_>>());
                }
            }
            if cameras.len() < 4
                && let Ok(obj) = serde_json::from_slice::<Value>(&b)
            {
                let mut c = Map::new();
                for k in [
                    "imgSize",
                    "CameraMatrix",
                    "DistCoeffs",
                    "TVec",
                    "RVec",
                    "RMSErr",
                    "FocusLength",
                    "CellSize",
                    "camera_matrix",
                    "distortion_coefficients",
                    "image_width",
                    "image_height",
                ] {
                    let v = &obj[k];
                    let data = v.get("data").unwrap_or(v);
                    if v["type_id"] == "opencv-matrix"
                        && v["dt"] == "d"
                        && let Some((rows, cols)) = v["rows"].as_u64().zip(v["cols"].as_u64())
                        && (1..=16).contains(&rows)
                        && (1..=16).contains(&cols)
                        && let Some(encoded) =
                            data.as_str().and_then(|x| x.strip_prefix("$base64$"))
                        && encoded.len() < 4096
                        && let Ok(bytes) = STANDARD.decode(encoded)
                        && bytes.len() == 24 + (rows * cols) as usize * 8
                        && bytes[..24] == *b"1d                      "
                    {
                        let values = bytes[24..]
                            .as_chunks::<8>()
                            .0
                            .iter()
                            .copied()
                            .map(f64::from_le_bytes)
                            .collect::<Vec<_>>();
                        if values.iter().all(|n| n.is_finite() && n.abs() < 1e12) {
                            c.insert(
                                k.into(),
                                json!({"rows":rows,"columns":cols,"values":values}),
                            );
                        }
                    }
                    if data.is_number()
                        || data.as_array().is_some_and(|a| {
                            !a.is_empty() && a.len() <= 64 && a.iter().all(Value::is_number)
                        })
                    {
                        c.insert(k.into(), data.clone());
                    }
                }
                if c.len() >= 2 {
                    cameras.push(c);
                }
            }
        }
    }
    if !presets.is_empty() {
        fields.insert("penEvidence".into(), json!(presets));
    }
    if !tables.is_empty() {
        fields.insert("pointTables".into(), json!(tables));
    }
    if !bins.is_empty() {
        fields.insert("binaryCandidates".into(), json!(bins));
    }
    if !cameras.is_empty() {
        fields.insert("cameraMatrices".into(), json!(cameras));
    }
    if !history.is_empty() {
        fields.insert("historicalActionCounts".into(), json!(history));
    }
    if !log_versions.is_empty() {
        fields.insert("versionHints".into(), json!(log_versions));
    }
    if fields.is_empty() {
        return None;
    }
    Some(json!({"kind":"settings","fields":fields,"unresolved":["unverifiedCandidates"]}))
}

pub fn inspect_unknown(root: &Path) -> Result<Value, String> {
    scan(root, true)
}

pub fn inspect(root: &Path) -> Result<Value, String> {
    scan(root, false)
}
fn scan(root: &Path, unknown: bool) -> Result<Value, String> {
    if !root.is_absolute()
        || root.parent().is_none()
        || !eligible(root, true)
        || root.to_string_lossy().starts_with(r"\\")
    {
        return Err("Choose a local application or settings folder.".into());
    }
    let mut records = vec![];
    if let Some(record) = if unknown {
        neutral(root)
    } else {
        factory(root)
    } {
        records.push(record);
    }
    for dir in [root.to_owned(), root.join("config"), root.join("settings")] {
        if !eligible(&dir, true) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut candidates = entries
            .flatten()
            .take(1024)
            .map(|e| e.path())
            .filter(|path| {
                let stem = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                let ext = path
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                matches!(
                    stem.as_str(),
                    "machine"
                        | "device"
                        | "laser"
                        | "controller"
                        | "config"
                        | "settings"
                        | "grbl"
                        | "firmware"
                        | "workspace"
                        | "params"
                        | "printer"
                        | "rotary"
                        | "camera"
                        | "calibration"
                ) && matches!(
                    ext.as_str(),
                    "json" | "cfg" | "ini" | "yaml" | "yml" | "txt" | "conf" | "nc"
                )
            })
            .collect::<Vec<_>>();
        candidates.sort();
        for p in candidates.into_iter().take(16) {
            if let Some(bytes) = read(&p, 512 * 1024)
                && let Ok(text) = std::str::from_utf8(&bytes)
                && let Some(record) = generic(
                    text,
                    p.extension()
                        .unwrap_or_default()
                        .eq_ignore_ascii_case("json"),
                )
            {
                records.push(record);
            }
        }
    }
    if unknown && let Some(found) = super::software::inventory(root) {
        if let Some(record) = records.first_mut() {
            record["fields"]["inventory"] = found;
        } else {
            records.push(
                json!({"kind":"settings","fields":{"inventory":found},"unresolved":["settings"]}),
            );
        }
    }
    if records.is_empty() {
        return Err(
            "No supported settings found. Choose the installation folder or add details manually."
                .into(),
        );
    }
    if let Some(version) = version_hint(root) {
        records[0]["fields"]["softwareVersionHint"] = json!(version);
    }
    Ok(Value::Array(records))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generic_collection_is_bounded_and_separates_raw_data() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        fs::write(r.join("lens.cor"), [1, 0, 4]).unwrap();
        fs::write(r.join("laser_token.cfg"), [0, 1, 2]).unwrap();
        fs::write(
            r.join("camera.calib"),
            r#"{"imgSize":[10,20],"CameraMatrix":{"data":[1,2,3]},"private":"SECRET"}"#,
        )
        .unwrap();
        fs::write(
            r.join("focus.ini"),
            "point0=1,2,3\npoint1=4,5,6\npoint2=7,8,9\nprivate=SECRET",
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let v = export_fields(r, out.path());
        let f = &v[0]["fields"];
        assert_eq!(f["pointTables"][0][1][0], 4.0);
        assert_eq!(f["cameraMatrices"][0]["imgSize"][0], 10);
        assert_eq!(f["binaryCandidates"].as_array().unwrap().len(), 1);
        assert!(!v.to_string().contains("SECRET"));
        assert!(v[0]["fields"]["sourceProfiles"].is_null());
    }

    fn export_fields(root: &Path, out: &Path) -> Value {
        let fields = inspect_unknown(root).unwrap();
        let file = out.join("fields.json");
        fs::write(&file, serde_json::to_vec(&fields).unwrap()).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(saved, fields);
        saved
    }

    #[test]
    #[ignore = "local folder selected for an unknown device"]
    fn fresh_folder() {
        let root = std::env::var("BB_SELECTED").unwrap();
        let out = std::env::var("BB_OUT").unwrap();
        export_fields(Path::new(&root), Path::new(&out));
    }
    #[test]
    fn historical_counts_exclude_raw_log_values() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("logs")).unwrap();
        fs::write(dir.path().join("logs/20261214.txt"), "line ==> SaveFileToDevice 42 PRIVATE_PATH\nline ==> (app.cpp:1) updateDevHeartState failed\nline ==> PRIVATE_PATH").unwrap();
        let result = inspect_unknown(dir.path()).unwrap();
        let counts = &result[0]["fields"]["historicalActionCounts"];
        assert_eq!(counts["fileWrite"], 1);
        assert_eq!(counts["stateError"], 1);
        assert!(!result.to_string().contains("PRIVATE_PATH"));
    }
    #[test]
    fn unknown_mode_is_preserved_without_import_or_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("example_v2.0.65_2026");
        fs::create_dir_all(root.join("config")).unwrap();
        let doc = json!({"private":"SECRET","lmcPars":{"params":[{"laserParam":{"laserType":2},"galvoParam":{"workSize":{"x":170,"y":170}}}]}});
        let bytes = beambench_galvo::bsl::settings_file::encode_settings(&doc);
        fs::write(root.join("config/lcsparam.cfg"), bytes).unwrap();
        let result = inspect(&root).unwrap();
        assert_eq!(result[0]["fields"]["sourceProfiles"][0]["mode"], 2);
        assert_eq!(result[0]["fields"]["softwareVersionHint"], "2.0.65");
        assert!(
            result[0]["unresolved"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "sourceMode")
        );
        assert!(!result.to_string().contains("SECRET"));
        assert!(version_hint(Path::new("private_vsecret")).is_none());
    }
    #[test]
    fn private_presets_are_numeric_only() {
        let doc = json!({"penPars":{"params":[{"name":"SECRET","laserPower":45,"laserFreq":32,"pulseWidth":1.5,"mopaPulse":20},{"laserPower":"SECRET","pulseWidth":-1}]}});
        let out = pen_evidence(&doc).unwrap();
        assert_eq!(out["saved"].as_array().unwrap().len(), 1);
        assert_eq!(out["saved"][0]["mopaPulse"], 20.0);
        assert!(!out.to_string().contains("SECRET"));
    }
    #[test]
    fn scoped_and_sanitized() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("machine.json"),r#"{"laser":{"width_mm":100,"protocol":"Grbl","password":"SECRET","firmwareVersion":"v1.2.3"},"account":{"baud":999},"path":"SECRET"}"#).unwrap();
        fs::write(root.join("private.ini"), "baud=7200").unwrap();
        fs::write(
            root.join("grbl.txt"),
            "$130=300\n$131=200\n$100=10\n$100=20\nlicense=SECRET\nfirmwareVersion=SECRET",
        )
        .unwrap();
        let a = inspect(root).unwrap();
        assert_eq!(a.as_array().unwrap().len(), 2);
        assert_eq!(a[0]["fields"]["widthMm"], 300.0);
        assert_eq!(a[0]["unresolved"][0], "stepsX");
        assert_eq!(a[1]["fields"]["protocol"], "grbl");
        assert_eq!(a[1]["fields"]["firmwareVersion"], "1.2.3");
        let s = a.to_string();
        for secret in ["SECRET", "private", "7200", "999", "machine.json"] {
            assert!(!s.contains(secret));
        }
    }
    #[test]
    fn rejects_untrusted_strings_and_large_files() {
        assert!(generic("protocol=secret\nbaud=NaN\nwidth_mm=-123", false).is_none());
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("machine.ini"), "width_mm=5\n".repeat(60000)).unwrap();
        assert!(inspect(dir.path()).is_err());
    }
}
