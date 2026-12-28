//! A galvo laser's factory values, read from the settings files its own software
//! saved on this computer.
use super::*;
use beambench_core::galvo::{
    BslFocusDistance, BslMasterOscillatorTiming, BslPenPulseDefaults, BslProvenanceKind,
    BslSourceSelector, GalvoSourceKind,
};
use beambench_galvo::bsl::calibration::CorrectionSetup;
use beambench_galvo::bsl::lens_map::LensMap;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The two settings files, one for each laser source. A Gweike G3 has both. A laser
/// with one source has one of them.
pub(super) const FILES: [&str; 2] = ["lcsparam.cfg", "lcsparam_red.cfg"];

/// Reads settings files with the software that wrote them.
pub(super) trait SettingsReader {
    /// One settings file as JSON.
    fn read(&self, file: &Path) -> ServiceResult<Value>;

    /// Whether a settings file is there to read.
    fn has(&self, file: &Path) -> bool {
        file.is_file()
    }

    /// The lens map of one source, on a computer whose jobs need one. `doc`
    /// is the source's settings file, `galvo` its scanner settings in it and
    /// `grid` its correction table, which `table` describes. Why there is no
    /// map, when the owner should know, goes in `warnings`.
    fn lens_map(
        &self,
        _doc: &Value,
        _galvo: &Value,
        _grid: &Path,
        _table: &CorrectionSetup,
        _warnings: &mut Vec<String>,
    ) -> ServiceResult<Option<LensMap>> {
        Ok(None)
    }
}

use super::HEIGHT_TABLE_FILE;

/// The height table saved beside the settings, with the name of the camera
/// folder it is in. Left out unless there is exactly one and it reads as one.
pub(super) fn height_table(root: &Path) -> Option<(String, BslHeightTableDraft)> {
    const MAX_BYTES: u64 = 1024 * 1024;
    let mut found = fs::read_dir(root.join("ccd"))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path().join(HEIGHT_TABLE_FILE)))
        .filter(|path| path.is_file());
    let path = found.next()?;
    if found.next().is_some() || fs::metadata(&path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    crate::ops::camera::bsl_height::check_table(std::str::from_utf8(&bytes).ok()?).ok()?;
    let folder = path.parent()?.file_name()?.to_string_lossy().into_owned();
    Some((
        folder,
        BslHeightTableDraft {
            path: path.to_string_lossy().into_owned(),
            sha256: format!("{:x}", Sha256::digest(&bytes)),
        },
    ))
}

/// Read the optional nominal distance only with a matching, usable height
/// table. Zero denotes an unset value. Neither source offset can be inferred
/// from the second field or from the extension axis counter.
fn focus_distance(root: &Path, table: &BslHeightTableDraft) -> Option<BslFocusDistance> {
    use std::io::Read;
    let cfg = root.join("config/uiparam.cfg");
    let mut bytes = Vec::new();
    fs::File::open(cfg)
        .ok()?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    let doc = beambench_galvo::bsl::settings_file::decode_settings(&bytes).ok()?;
    let mm = doc.get("fBestFocalDistance")?.as_f64()?;
    let [lo, hi] = crate::ops::camera::bsl_height::inspect(Path::new(&table.path), None)
        .ok()?
        .table_height_range_mm;
    (mm > 0. && (lo..=hi).contains(&mm)).then(|| BslFocusDistance {
        mm,
        table_sha256: table.sha256.clone(),
    })
}

pub(super) fn fail(message: impl std::fmt::Display) -> ServiceError {
    ServiceError::invalid_input(format!("Reading the saved galvo setup: {message}"))
}

fn value<T: DeserializeOwned>(v: &Value, key: &str) -> ServiceResult<T> {
    serde_json::from_value(
        v.pointer(key)
            .cloned()
            .ok_or_else(|| fail(format!("Missing {key}")))?,
    )
    .map_err(|e| fail(format!("{key}: {e}")))
}

/// Read the settings files of the installation in `root` into a draft.
///
/// What the folder holds is noted on the way, in the draft or behind the
/// message of a failure, so that a bug report can say what kind of laser this
/// was without anyone being asked.
pub(super) fn read_folder(
    root: &Path,
    reader: &dyn SettingsReader,
) -> ServiceResult<BslSetupDraft> {
    // Each settings file is read once, and for everything setup notes.
    let config = root.join("config");
    let docs: Vec<super::findings::Doc> = FILES
        .iter()
        .map(|file| {
            let path = config.join(file);
            (*file, reader.has(&path).then(|| reader.read(&path)))
        })
        .collect();
    let findings = super::findings::survey(root, &docs);
    let shape = super::findings::shape(&docs);
    match read_values(
        root,
        &ReadOnce {
            reader,
            config: &config,
            docs: &docs,
        },
    ) {
        Ok(mut draft) => {
            draft.findings = findings;
            draft.shape = shape;
            Ok(draft)
        }
        Err(mut error) => {
            error.message = super::findings::attach(
                &error.message,
                &super::findings::Notes { findings, shape },
            );
            Err(error)
        }
    }
}

/// The settings files as they were already read, and the reader for the rest.
struct ReadOnce<'a> {
    reader: &'a dyn SettingsReader,
    config: &'a Path,
    docs: &'a [super::findings::Doc<'a>],
}

impl ReadOnce<'_> {
    fn doc(&self, file: &Path) -> Option<&Option<ServiceResult<Value>>> {
        self.docs
            .iter()
            .find(|(name, _)| self.config.join(name) == file)
            .map(|(_, doc)| doc)
    }
}

impl SettingsReader for ReadOnce<'_> {
    fn read(&self, file: &Path) -> ServiceResult<Value> {
        match self.doc(file) {
            Some(Some(doc)) => doc.clone(),
            _ => self.reader.read(file),
        }
    }

    fn has(&self, file: &Path) -> bool {
        match self.doc(file) {
            Some(doc) => doc.is_some(),
            None => self.reader.has(file),
        }
    }

    fn lens_map(
        &self,
        doc: &Value,
        galvo: &Value,
        grid: &Path,
        table: &CorrectionSetup,
        warnings: &mut Vec<String>,
    ) -> ServiceResult<Option<LensMap>> {
        self.reader.lens_map(doc, galvo, grid, table, warnings)
    }
}

/// A fiber of a type Beam Bench does not know: power and frequency only,
/// with whatever the file holds for them. Returns the fields it copied, with
/// their keys and units.
fn standard_fiber_values(
    s: &mut GalvoSource,
    p: &Value,
    unresolved: &mut Vec<String>,
) -> ServiceResult<Vec<(&'static str, String, Option<&'static str>)>> {
    let mut copied = Vec::new();
    s.name = "Fiber".into();
    s.pulse_widths_ns.clear();
    s.g3_mo_timing = None;
    // It has no MOPA pulse width to look for.
    unresolved.retain(|field| field != "sources.fiber.pulse_widths_ns (hardware range)");
    // A curve this app cannot read is left out: setup then says jobs will
    // not start, instead of failing to read the laser at all.
    if let Some(Ok(map)) = p
        .pointer("/laserParam/mopaPar/powerMap")
        .map(|map| value(map, ""))
    {
        s.fiber_power_map_percent = Some(map);
        copied.push((
            "fiber_power_map_percent",
            "laserParam.mopaPar.powerMap".to_owned(),
            Some("%"),
        ));
    }
    let limits = p.pointer("/lmcExtParam/laserExtPara/laserExtParaMOPA");
    let limit = |key: &str| limits.and_then(|limits| value::<f64>(limits, key).ok());
    for (field, key) in [
        ("frequency_khz_min", "fMinPWMFreq"),
        ("frequency_khz_max", "fMaxPWMFreq"),
    ] {
        let Some(khz) = limit(&format!("/{key}")) else {
            unresolved.push(format!("sources.fiber.{field}"));
            continue;
        };
        if field == "frequency_khz_min" {
            s.frequency_khz_min = khz;
        } else {
            s.frequency_khz_max = khz;
        }
        copied.push((
            field,
            format!("lmcExtParam.laserExtPara.laserExtParaMOPA.{key}"),
            Some("kHz"),
        ));
    }
    if s.frequency_khz_min.is_finite()
        && s.frequency_khz_max.is_finite()
        && s.frequency_khz_min <= s.frequency_khz_max
    {
        s.default_frequency_khz = s
            .default_frequency_khz
            .clamp(s.frequency_khz_min, s.frequency_khz_max);
    }
    Ok(copied)
}

// A single machine default can only represent matching pens on all sources.
fn pen_timing(pen: &Value) -> Option<beambench_core::galvo::GalvoTiming> {
    let delay = |key: &str| -> Option<u32> {
        let v = pen.get(key)?.as_f64()?;
        (v.fract() == 0.0 && (0.0..=10000.0).contains(&v)).then_some(v as u32)
    };
    let timing = beambench_core::galvo::GalvoTiming {
        jump_speed_mm_min: pen.get("jumpSpeed")?.as_f64()? * 60.0,
        jump_delay_short_us: delay("jumpMinDelay")?,
        jump_delay_long_us: delay("jumpMaxDelay")?,
        jump_delay_long_distance_mm: pen.get("jumpMaxDist")?.as_f64()?,
        laser_on_delay_us: delay("openDelay")? as i32,
        laser_off_delay_us: delay("shutDelay")?,
        polygon_delay_us: delay("cornerDelay")?,
        ..Default::default()
    };
    super::super::profiles::validate_bsl_timing(&timing).ok()?;
    Some(timing)
}

fn read_values(root: &Path, reader: &dyn SettingsReader) -> ServiceResult<BslSetupDraft> {
    if !root.is_absolute() {
        return Err(fail("Select an absolute installation folder."));
    }
    let mut times = Vec::new();
    let mut timing_files = Vec::new();
    let mut draft = BslSetupDraft {
        pen_timing: None,
        pen_timing_files: Vec::new(),
        use_pen_timing: false,
        schema_version: SCHEMA_VERSION,
        galvo: basic_galvo(),
        area: None,
        height_table: None,
        camera_calibration: None,
        provenance: Vec::new(),
        warnings: Vec::new(),
        findings: Vec::new(),
        shape: None,
        notices: Vec::new(),
        catalog_facts: Vec::new(),
        record_id: None,
        unresolved: vec![
            "sources.fiber.pulse_widths_ns (hardware range)".into(),
            "sources.diode.frequency_khz_min".into(),
            "sources.diode.frequency_khz_max".into(),
        ],
    };
    let mut areas = [None, None];
    let mut completion_files = Vec::new();
    let mut saved_axis = None;
    for file in FILES {
        let path = root.join("config").join(file);
        // A laser with one source has one settings file.
        if !reader.has(&path) {
            continue;
        }
        let doc = reader.read(&path)?;
        let records = doc
            .pointer("/lmcPars/params")
            .and_then(Value::as_array)
            .ok_or_else(|| fail("Missing source records."))?;
        let [p] = records.as_slice() else {
            return Err(fail("Expected one source record in each file."));
        };
        let mode: u32 = value(p, "/laserParam/laserType")?;
        // MOPA fiber (3) and PWM diode (0) are known. Any other type is read
        // as a standard fiber, which takes power and frequency only.
        let idx = match mode {
            0 => 1,
            _ => 0,
        };
        let standard_fiber = !matches!(mode, 0 | 3);
        if areas[idx].is_some() {
            return Err(fail("Both files specify the same source."));
        }
        let s = &mut draft.galvo.sources[idx];
        let mut trace = |field: &str, key: &str, units: Option<&str>, kind| {
            draft.provenance.push(BslFieldProvenance {
                field: field.into(),
                file: file.into(),
                key: key.into(),
                units: units.map(str::to_owned),
                kind,
            })
        };
        use BslProvenanceKind::{Copied, Derived};
        let sid = s.id.clone();
        let mut source_trace = |field: &str, key: &str, units| {
            trace(&format!("sources.{sid}.{field}"), key, units, Copied)
        };
        s.g3_laser_mode = Some(mode);
        source_trace("g3_laser_mode", "laserParam.laserType", None);
        let pens = doc
            .pointer("/penPars/params")
            .and_then(Value::as_array)
            .ok_or_else(|| fail("Missing saved pens."))?;
        if pens.is_empty() {
            times.push(None);
        } else {
            timing_files.push(file.to_owned());
            times.extend(pens.iter().map(pen_timing));
        }
        let mut common = None;
        for pen in pens {
            let defaults = BslPenPulseDefaults {
                pulse_width_us: value(pen, "/pulseWidth")?,
                // A standard fiber has no MOPA width to save.
                mopa_width_ns: if standard_fiber && pen.get("mopaPulse").is_none() {
                    0
                } else {
                    value(pen, "/mopaPulse")?
                },
            };
            if common.is_some_and(|previous| previous != defaults) {
                return Err(fail(
                    "Saved pens have different pulse defaults. Select a common default before importing.",
                ));
            }
            common = Some(defaults);
        }
        let defaults = common.ok_or_else(|| fail("No saved pulse defaults."))?;
        s.g3_pen_pulses = Some(defaults);
        source_trace(
            "g3_pen_pulses.pulse_width_us",
            "penPars.params[].pulseWidth",
            Some("µs"),
        );
        source_trace(
            "g3_pen_pulses.mopa_width_ns",
            "penPars.params[].mopaPulse",
            Some("ns"),
        );
        if standard_fiber {
            for (field, key, unit) in standard_fiber_values(s, p, &mut draft.unresolved)? {
                source_trace(field, &key, unit);
            }
        } else if idx == 0 {
            s.name = "MOPA fiber (red)".into();
            let m = &p["laserParam"]["mopaPar"];
            let limits = &p["lmcExtParam"]["laserExtPara"]["laserExtParaMOPA"];
            s.fiber_power_map_percent = Some(value(m, "/powerMap")?);
            s.g3_mo_timing = Some(BslMasterOscillatorTiming {
                open_us: value(m, "/moOnTime")?,
                close_us: value(m, "/moOffTime")?,
                leak_type: Some(value(m, "/leakType")?),
            });
            s.frequency_khz_min = value(limits, "/fMinPWMFreq")?;
            s.frequency_khz_max = value(limits, "/fMaxPWMFreq")?;
            // The usual default may lie outside this laser's own range.
            if s.frequency_khz_min.is_finite()
                && s.frequency_khz_max.is_finite()
                && s.frequency_khz_min <= s.frequency_khz_max
            {
                s.default_frequency_khz = s
                    .default_frequency_khz
                    .clamp(s.frequency_khz_min, s.frequency_khz_max);
            }
            let adjustable = value::<bool>(limits, "/bPulseWidthEnable")?;
            if adjustable {
                s.pulse_widths_ns = GalvoSource::bsl_pen_widths(defaults.mopa_width_ns);
            }
            for (field, key, unit) in [
                (
                    "fiber_power_map_percent",
                    "laserParam.mopaPar.powerMap",
                    Some("%"),
                ),
                (
                    "g3_mo_timing.open_us",
                    "laserParam.mopaPar.moOnTime",
                    Some("µs"),
                ),
                (
                    "g3_mo_timing.close_us",
                    "laserParam.mopaPar.moOffTime",
                    Some("µs"),
                ),
                (
                    "g3_mo_timing.leak_type",
                    "laserParam.mopaPar.leakType",
                    None,
                ),
                (
                    "frequency_khz_min",
                    "lmcExtParam.laserExtPara.laserExtParaMOPA.fMinPWMFreq",
                    Some("kHz"),
                ),
                (
                    "frequency_khz_max",
                    "lmcExtParam.laserExtPara.laserExtParaMOPA.fMaxPWMFreq",
                    Some("kHz"),
                ),
            ] {
                source_trace(field, key, unit);
            }
            trace(
                "sources.fiber.pulse_widths_ns",
                "penPars.params[].mopaPulse and bPulseWidthEnable",
                Some("ns"),
                Derived,
            );
        } else {
            let pwm = &p["laserParam"]["co2Par"];
            s.name = "Blue diode".into();
            // Editor bounds from the laser preset. The saved diode settings
            // supply a duty map but do not specify hardware frequency limits.
            s.frequency_khz_min = 30.0;
            s.frequency_khz_max = 200.0;
            if !value::<bool>(pwm, "/pwmEnable")?
                || value::<bool>(pwm, "/daEnable")?
                || value::<bool>(pwm, "/preionEnable")?
            {
                return Err(fail("Unsupported diode output configuration."));
            }
            s.pwm_duty_map_percent = Some(value(pwm, "/powerMap")?);
            source_trace(
                "pwm_duty_map_percent",
                "laserParam.co2Par.powerMap",
                Some("%"),
            );
        }
        let g = &p["galvoParam"];
        let field: f64 = value(g, "/workSize/x")?;
        if field != value::<f64>(g, "/workSize/y")? || !value::<bool>(g, "/bUseCorFile")? {
            return Err(fail("Expected a square corrected field."));
        }
        // The path was saved on whatever computer last wrote the file, often a
        // Windows one, so cut the name at either kind of separator.
        let saved_path: String = value(g, "/szCorFile")?;
        let grid = PathBuf::from(
            saved_path
                .rsplit(['/', '\\'])
                .next()
                .filter(|name| !name.is_empty())
                .ok_or_else(|| fail("Missing correction filename."))?,
        );
        if !grid
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cor"))
        {
            return Err(fail("Invalid correction filename."));
        }
        let grid_path = root.join(&grid);
        let profile = AreaProfile {
            work_area_mm: field,
            galvo_size_mm: value(g, "/galvoSize")?,
            swap_xy: value(g, "/bXYFlip")?,
            reverse_x: value(g, "/bXInvert")?,
            reverse_y: value(g, "/bYInvert")?,
            rotation_deg: value(g, "/rotateAngle")?,
            offset_x_mm: value(g, "/offset/x")?,
            offset_y_mm: value(g, "/offset/y")?,
            grid_file: grid,
            grid_sha256: file_sha256(&grid_path).map_err(fail)?,
            lens_map_file: None,
        };
        let table = profile.load(root).map_err(fail)?.setup();
        let lens_map = reader.lens_map(&doc, g, &grid_path, &table, &mut draft.warnings)?;
        let color = if idx == 0 { "red" } else { "blue" };
        for (name, key, units) in [
            ("work_area_mm", "workSize.x/y", Some("mm")),
            ("galvo_size_mm", "galvoSize", Some("mm")),
            ("swap_xy", "bXYFlip", None),
            ("reverse_x", "bXInvert", None),
            ("reverse_y", "bYInvert", None),
            ("rotation_deg", "rotateAngle", Some("deg")),
            ("offset_x_mm", "offset.x", Some("mm")),
            ("offset_y_mm", "offset.y", Some("mm")),
            ("grid_file", "szCorFile", None),
        ] {
            trace(
                &format!("area.{color}.{name}"),
                &format!("galvoParam.{key}"),
                units,
                if name == "grid_file" { Derived } else { Copied },
            );
        }
        for name in ["field_width_mm", "field_height_mm"] {
            trace(
                name,
                "minimum galvoParam.workSize across both sources",
                Some("mm"),
                Derived,
            );
        }
        let io = &p["lmcExtParam"]["IOExtPara"];
        // Only the confirmed X1 signal is known. Do not infer polarity,
        // wiring or duration for a missing, disabled or different assignment.
        let completion = &io["markEndGpo"];
        if completion["bEnable"] == true && completion["index"] == 0 && completion["bLevel"] == true
        {
            completion_files.push(file);
        }
        for key in ["doorGpi", "laserSourceGpo"] {
            // A laser without a door input or a second source may not name one.
            if io.get(key).is_none() || !value::<bool>(&io[key], "/bEnable")? {
                continue;
            }
            let bit: u8 = value(&io[key], "/index")?;
            let high: bool = value(&io[key], "/bLevel")?;
            if bit >= 32 {
                return Err(fail("Invalid port assignment."));
            }
            let base = format!("lmcExtParam.IOExtPara.{key}");
            if key == "doorGpi" {
                if draft.galvo.cover_input_bit.is_some()
                    && (draft.galvo.cover_input_bit != Some(bit)
                        || draft.galvo.cover_alarm_high != Some(high))
                {
                    return Err(fail("Conflicting door input assignments."));
                }
                draft.galvo.cover_input_bit = Some(bit);
                draft.galvo.cover_alarm_high = Some(high);
                trace("cover_input_bit", &format!("{base}.index"), None, Copied);
                trace("cover_alarm_high", &format!("{base}.bLevel"), None, Copied);
            } else {
                let selector = BslSourceSelector {
                    output_bit: bit,
                    active_high: high,
                };
                if draft
                    .galvo
                    .g3_source_selector
                    .is_some_and(|x| x != selector)
                {
                    return Err(fail("Conflicting source selectors."));
                }
                draft.galvo.g3_source_selector = Some(selector);
                trace(
                    "g3_source_selector.output_bit",
                    &format!("{base}.index"),
                    None,
                    Copied,
                );
                trace(
                    "g3_source_selector.active_high",
                    &format!("{base}.bLevel"),
                    None,
                    Copied,
                );
            }
        }
        let axis = &doc["extMarkerPar"]["axisZParExt"]["setting"];
        // A laser without a lift may not have these settings at all.
        let signature = if axis.is_null() || !value::<bool>(axis, "/axisEnable")? {
            (false, 0, 0.0, 0.0, false, false)
        } else {
            (
                true,
                value::<u8>(axis, "/axisId")?,
                value::<f64>(axis, "/pitchPulse")?,
                value::<f64>(axis, "/screwPitch")?,
                value::<bool>(axis, "/bRevRot")?,
                value::<bool>(axis, "/bRotAxis")?,
            )
        };
        if saved_axis.is_some_and(|v| v != signature) {
            return Err(fail("Conflicting Z settings between sources."));
        }
        saved_axis = Some(signature);
        let (enabled, index, pulses, pitch, reversed, rotary) = signature;
        if enabled && !rotary && index == 1 {
            draft.galvo.g3_z_axis_index = Some(index);
            trace(
                "g3_z_axis_index",
                "extMarkerPar.axisZParExt.setting.axisId",
                None,
                Copied,
            );
            let step = 0.5 * pulses / pitch;
            if !reversed
                && pulses > 0.0
                && pitch > 0.0
                && step.fract() == 0.0
                && (400.0..=6400.0).contains(&step)
            {
                draft.galvo.g3_lift_half_mm_pulses = Some(-(step as i32));
                trace(
                    "g3_lift_half_mm_pulses",
                    "axisZParExt.setting.pitchPulse / screwPitch × 0.5; measured Up sign for non-reversed Z",
                    Some("pulses"),
                    Derived,
                );
            }
        }
        draft.provenance.push(BslFieldProvenance {
            field: format!("area.{color}.grid_sha256"),
            file: profile.grid_file.to_string_lossy().into_owned(),
            key: "SHA-256 of file bytes".into(),
            units: None,
            kind: Derived,
        });
        areas[idx] = Some(BslAreaDraft {
            scanner_input: serde_json::from_value(g.clone()).ok(),
            alignment: None,
            profile,
            grid_path: grid_path.to_string_lossy().into_owned(),
            lens_map,
        });
    }
    draft.pen_timing = times
        .first()
        .copied()
        .flatten()
        .filter(|v| times.iter().all(|t| t.as_ref() == Some(v)));
    if draft.pen_timing.is_some() {
        draft.pen_timing_files = timing_files;
    }
    let [red, blue] = areas;
    let only = match (&red, &blue) {
        (None, None) => return Err(fail("No settings file was found in this folder.")),
        (Some(_), Some(_)) => None,
        (Some(_), None) => Some(0),
        (None, Some(_)) => Some(1),
    };
    match only {
        // A laser that switches between sources has a file for each of them.
        Some(_) if draft.galvo.g3_source_selector.is_some() => {
            return Err(fail("Both source records are required."));
        }
        // One source: nothing to switch.
        Some(kept) => {
            let gone = draft.galvo.sources.remove(1 - kept).id;
            let prefix = format!("sources.{gone}.");
            draft.unresolved.retain(|field| !field.starts_with(&prefix));
        }
        // Two sources. Every Gweike G3 has a door input and a switch between them.
        // Another laser may have neither: its jobs say so if they cannot
        // choose a source.
        None => {}
    }
    // Both source files must agree and the selector must remain independent.
    if completion_files.len() == FILES.len()
        && draft
            .galvo
            .g3_source_selector
            .is_none_or(|selector| selector.output_bit != 0)
    {
        draft.galvo.io = beambench_core::galvo::GalvoIoConfig::mecpow_x1();
        for file in completion_files {
            for (field, key) in [
                ("io.done_output_bit", "index"),
                ("io.done_active_high", "bLevel"),
            ] {
                draft.provenance.push(BslFieldProvenance {
                    field: field.into(),
                    file: file.into(),
                    key: format!("lmcExtParam.IOExtPara.markEndGpo.{key}"),
                    units: None,
                    kind: BslProvenanceKind::Copied,
                });
            }
        }
    }
    // No door input to watch: the door check is off.
    draft.galvo.cover_check_disabled = draft.galvo.cover_input_bit.is_none();
    if draft.galvo.g3_z_axis_index.is_none() {
        draft.unresolved.push("g3_z_axis_index".into());
    }
    if draft.galvo.g3_lift_half_mm_pulses.is_none() {
        draft.unresolved.push("g3_lift_half_mm_pulses".into());
    }
    draft.galvo.field_width_mm = red
        .iter()
        .chain(&blue)
        .map(|source| source.profile.work_area_mm)
        .fold(f64::INFINITY, f64::min);
    draft.galvo.field_height_mm = draft.galvo.field_width_mm;
    draft.area = Some(BslAreaDrafts { red, blue });
    if let Some((folder, table)) = height_table(root) {
        draft.provenance.push(BslFieldProvenance {
            field: "focus.height_table".into(),
            file: format!("ccd/{folder}/{HEIGHT_TABLE_FILE}"),
            key: "SHA-256 of file bytes".into(),
            units: None,
            kind: BslProvenanceKind::Derived,
        });
        if let Some(distance) = focus_distance(root, &table) {
            draft.galvo.g3_focus_distance = Some(distance);
            draft.provenance.push(BslFieldProvenance {
                field: "g3_focus_distance.mm".into(),
                file: "config/uiparam.cfg".into(),
                key: "fBestFocalDistance".into(),
                units: Some("mm".into()),
                kind: BslProvenanceKind::Copied,
            });
        }
        draft.height_table = Some(table);
    }
    if let Some((folder, calibration)) = super::camera_calibration_in(root) {
        draft.provenance.push(BslFieldProvenance {
            field: "camera.calibration".into(),
            file: format!(
                "{}/{folder}/{}",
                super::CAMERA_FOLDERS,
                super::CAMERA_CALIBRATION_FILE
            ),
            key: "SHA-256 of file bytes".into(),
            units: None,
            kind: BslProvenanceKind::Derived,
        });
        draft.camera_calibration = Some(calibration);
    }
    if draft
        .galvo
        .sources
        .iter()
        .any(|source| source.kind == GalvoSourceKind::Fiber && !source.pulse_widths_ns.is_empty())
    {
        draft.provenance.push(BslFieldProvenance {
            field: "sources.fiber.pulse_widths_ns".into(),
            file: "G3 User Manual".into(),
            key: "Printed page 25, G3 Pro/Ultra red-source material examples".into(),
            units: Some("ns".into()),
            kind: BslProvenanceKind::Copied,
        });
    }
    // The values this reader could not find are listed in `unresolved`, which
    // the setup screen shows in the app language.
    Ok(draft)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    /// Made-up settings files, as the software that wrote them would give them.
    struct MadeUp(HashMap<&'static str, Value>);

    impl MadeUp {
        fn name(file: &Path) -> &str {
            file.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("")
        }
    }

    impl SettingsReader for MadeUp {
        fn read(&self, file: &Path) -> ServiceResult<Value> {
            self.0
                .get(Self::name(file))
                .cloned()
                .ok_or_else(|| fail("made-up file missing"))
        }
        fn has(&self, file: &Path) -> bool {
            self.0.contains_key(Self::name(file))
        }
    }

    /// A folder with a made-up correction table: its header and nothing else.
    pub(in crate::ops::bsl_setup) fn folder() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let mut grid = vec![0u8; 256];
        grid[..7].copy_from_slice(b"BSLCLDT");
        grid[10..18].copy_from_slice(&200f64.to_le_bytes());
        grid[18..26].copy_from_slice(&150f64.to_le_bytes());
        fs::write(root.path().join("made-up.cor"), grid).unwrap();
        root
    }

    fn port(on: bool, index: u8) -> Value {
        json!({"bEnable": on, "index": index, "bLevel": false})
    }

    /// One source's settings: MOPA fiber for type 3, PWM diode for type 0.
    pub(in crate::ops::bsl_setup) fn settings(
        laser_type: u32,
        field_mm: f64,
        door: bool,
        selector: bool,
    ) -> Value {
        let curve: Vec<f64> = (0..11).map(|step| f64::from(step) * 9.0).collect();
        json!({
            "lmcPars": {"params": [{
                "laserParam": {
                    "laserType": laser_type,
                    "mopaPar": {"powerMap": curve, "moOnTime": 8000, "moOffTime": 100, "leakType": 1},
                    "co2Par": {"pwmEnable": true, "daEnable": false, "preionEnable": false, "powerMap": curve},
                },
                "lmcExtParam": {
                    "laserExtPara": {"laserExtParaMOPA": {
                        "fMinPWMFreq": 20.0, "fMaxPWMFreq": 400.0, "bPulseWidthEnable": true,
                    }},
                    "IOExtPara": {"doorGpi": port(door, 7), "laserSourceGpo": port(selector, 4)},
                },
                "galvoParam": {
                    "workSize": {"x": field_mm, "y": field_mm},
                    "bUseCorFile": true,
                    "szCorFile": "C:\\made-up\\made-up.cor",
                    "galvoSize": 200.0,
                    "bXYFlip": false, "bXInvert": false, "bYInvert": true,
                    "rotateAngle": 0.0,
                    "offset": {"x": 0.0, "y": 0.0},
                },
            }]},
            "penPars": {"params": [{"pulseWidth": 25.0, "mopaPulse": 100}]},
            "extMarkerPar": {"axisZParExt": {"setting": {
                "axisEnable": false, "axisId": 0, "pitchPulse": 0.0, "screwPitch": 0.0,
                "bRevRot": false, "bRotAxis": false,
            }}},
        })
    }

    fn read(files: &[(&'static str, Value)]) -> ServiceResult<BslSetupDraft> {
        let root = folder();
        read_folder(root.path(), &MadeUp(files.iter().cloned().collect()))
    }

    #[test]
    fn completion_needs_consistent_enabled_ports_separate_from_the_selector() {
        for (enabled, high, index, selector, expected) in [
            (true, true, 0, 4, true),
            (false, true, 0, 4, false),
            (true, false, 0, 4, false),
            (true, true, 1, 4, false),
            (true, true, 0, 0, false),
        ] {
            let source = |kind| {
                let mut doc = one(kind, true, true);
                let ports = &mut doc["lmcPars"]["params"][0]["lmcExtParam"]["IOExtPara"];
                ports["laserSourceGpo"]["index"] = json!(selector);
                ports["markEndGpo"] = if kind == 0 {
                    json!({"bEnable":true,"index":0,"bLevel":true})
                } else {
                    json!({"bEnable":enabled,"index":index,"bLevel":high})
                };
                doc
            };
            let draft =
                read(&[("lcsparam.cfg", source(0)), ("lcsparam_red.cfg", source(3))]).unwrap();
            let io = draft.galvo.io;
            assert_eq!(io.done_output_bit, expected.then_some(0));
            if expected {
                assert!(io.done_active_high);
                assert_eq!(io.done_pulse_ms, 50);
            }
        }
    }

    #[test]
    fn a_laser_with_two_sources_is_read_as_before() {
        // The correction file name is cut from a Windows path. Elsewhere the
        // made-up path is a plain name.
        let source = |kind, field| {
            let mut doc = settings(kind, field, true, true);
            if cfg!(not(windows)) {
                doc["lmcPars"]["params"][0]["galvoParam"]["szCorFile"] = "made-up.cor".into();
            }
            doc
        };
        let draft = read(&[
            ("lcsparam.cfg", source(0, 110.0)),
            ("lcsparam_red.cfg", source(3, 120.0)),
        ])
        .unwrap();

        let ids: Vec<_> = draft.galvo.sources.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["fiber", "diode"]);
        assert_eq!(draft.galvo.cover_input_bit, Some(7));
        assert!(!draft.galvo.cover_check_disabled);
        assert_eq!(
            draft.galvo.g3_source_selector.map(|s| s.output_bit),
            Some(4)
        );
        assert_eq!(draft.galvo.field_width_mm, 110.0);
        let area = draft.area.unwrap();
        assert_eq!(area.red.unwrap().profile.work_area_mm, 120.0);
        assert_eq!(area.blue.unwrap().profile.work_area_mm, 110.0);
        // The folder, then each file with what its groups hold.
        assert!(draft.findings[0].starts_with("settings files in the folder"));
        assert_eq!(
            draft
                .findings
                .iter()
                .filter(|line| line.contains("source record(s)"))
                .count(),
            2
        );
    }

    fn one(kind: u32, door: bool, selector: bool) -> Value {
        let mut doc = settings(kind, 110.0, door, selector);
        if cfg!(not(windows)) {
            doc["lmcPars"]["params"][0]["galvoParam"]["szCorFile"] = "made-up.cor".into();
        }
        doc
    }

    #[test]
    fn a_laser_with_one_fiber_source_is_read_from_its_one_file() {
        for file in FILES {
            let draft = read(&[(file, one(3, false, false))]).unwrap();

            let [source] = draft.galvo.sources.as_slice() else {
                panic!("expected one source: {:?}", draft.galvo.sources);
            };
            assert_eq!(
                (source.id.as_str(), source.kind),
                ("fiber", GalvoSourceKind::Fiber)
            );
            assert_eq!(source.g3_laser_mode, Some(3));
            assert!(source.fiber_power_map_percent.is_some());
            // Nothing to switch, and no door input to watch.
            assert_eq!(draft.galvo.g3_source_selector, None);
            assert_eq!(draft.galvo.cover_input_bit, None);
            assert!(draft.galvo.cover_check_disabled);
            assert_eq!(draft.galvo.field_width_mm, 110.0);
            let area = draft.area.unwrap();
            assert!(area.red.is_some() && area.blue.is_none());
            // The values a diode would still lack are not asked for.
            assert!(
                !draft.unresolved.iter().any(|field| field.contains("diode")),
                "{:?}",
                draft.unresolved
            );
            draft.galvo.validate().unwrap();
            if draft.pen_timing.is_some() {
                assert_eq!(draft.pen_timing_files, vec![file.to_owned()]);
            }
        }
    }

    #[test]
    fn a_laser_with_one_diode_source_keeps_the_door_input_it_has() {
        let draft = read(&[("lcsparam.cfg", one(0, true, false))]).unwrap();

        let [source] = draft.galvo.sources.as_slice() else {
            panic!("expected one source: {:?}", draft.galvo.sources);
        };
        assert_eq!(
            (source.id.as_str(), source.kind),
            ("diode", GalvoSourceKind::Diode)
        );
        assert_eq!(draft.galvo.cover_input_bit, Some(7));
        assert!(!draft.galvo.cover_check_disabled);
        let area = draft.area.unwrap();
        assert!(area.red.is_none() && area.blue.is_some());
        assert!(
            !draft.unresolved.iter().any(|field| field.contains("fiber")),
            "{:?}",
            draft.unresolved
        );
    }

    #[test]
    fn a_laser_with_two_sources_but_no_door_input_or_switch_is_still_read() {
        for (door, selector) in [(false, true), (true, false), (false, false)] {
            let draft = read(&[
                ("lcsparam.cfg", one(0, door, selector)),
                ("lcsparam_red.cfg", one(3, door, selector)),
            ])
            .unwrap();

            assert_eq!(draft.galvo.sources.len(), 2);
            // No door input to watch: the door check is off.
            assert_eq!(draft.galvo.cover_input_bit.is_some(), door);
            assert_eq!(draft.galvo.cover_check_disabled, !door);
            assert_eq!(draft.galvo.g3_source_selector.is_some(), selector);
            draft.galvo.validate().unwrap();
        }
    }

    #[test]
    fn a_fiber_whose_lowest_frequency_is_above_the_usual_default_is_still_read() {
        let mut doc = one(3, false, false);
        let limits =
            &mut doc["lmcPars"]["params"][0]["lmcExtParam"]["laserExtPara"]["laserExtParaMOPA"];
        limits["fMinPWMFreq"] = json!(40.0);
        limits["fMaxPWMFreq"] = json!(80.0);

        let draft = read(&[("lcsparam.cfg", doc)]).unwrap();

        let fiber = &draft.galvo.sources[0];
        assert_eq!(
            (fiber.frequency_khz_min, fiber.frequency_khz_max),
            (40.0, 80.0)
        );
        assert_eq!(fiber.default_frequency_khz, 40.0);
        draft.galvo.validate().unwrap();
    }

    #[test]
    fn a_laser_without_port_or_lift_settings_is_still_read() {
        let mut doc = one(3, false, false);
        doc["lmcPars"]["params"][0]["lmcExtParam"]["IOExtPara"] = json!({});
        doc["extMarkerPar"] = json!({});

        let draft = read(&[("lcsparam.cfg", doc)]).unwrap();

        assert_eq!(draft.galvo.g3_z_axis_index, None);
        assert!(
            draft
                .unresolved
                .iter()
                .any(|field| field == "g3_z_axis_index")
        );
    }

    #[test]
    fn an_unknown_laser_type_is_read_as_an_experimental_standard_fiber() {
        let mut doc = one(5, false, false);
        doc["lmcPars"]["params"][0]["laserParam"]
            .as_object_mut()
            .unwrap()
            .remove("mopaPar");
        let draft = read(&[("lcsparam.cfg", doc)]).unwrap();

        let [source] = draft.galvo.sources.as_slice() else {
            panic!("expected one source: {:?}", draft.galvo.sources);
        };
        assert_eq!(
            (source.id.as_str(), source.name.as_str(), source.kind),
            ("fiber", "Fiber", GalvoSourceKind::Fiber)
        );
        assert_eq!(source.g3_laser_mode, Some(5));
        assert!(source.pulse_widths_ns.is_empty());
        assert!(source.g3_mo_timing.is_none());
        assert!(source.fiber_power_map_percent.is_none());
        assert_eq!(
            (source.frequency_khz_min, source.frequency_khz_max),
            (20.0, 400.0)
        );
        assert_eq!(source.g3_pen_pulses.unwrap().mopa_width_ns, 100);
        assert!(
            !draft
                .unresolved
                .iter()
                .any(|field| field.starts_with("sources.fiber.")),
            "{:?}",
            draft.unresolved
        );
        draft.galvo.validate().unwrap();
        // With its power curve, the curve is kept.
        let draft = read(&[("lcsparam.cfg", one(5, false, false))]).unwrap();
        assert!(draft.galvo.sources[0].fiber_power_map_percent.is_some());
    }

    #[test]
    fn a_standard_fiber_with_one_frequency_limit_still_reads() {
        let mut doc = one(1, false, false);
        let limits =
            &mut doc["lmcPars"]["params"][0]["lmcExtParam"]["laserExtPara"]["laserExtParaMOPA"];
        let max = limits["fMaxPWMFreq"].clone();
        limits.as_object_mut().unwrap().remove("fMinPWMFreq");
        let draft = read(&[("lcsparam.cfg", doc)]).unwrap();

        let source = &draft.galvo.sources[0];
        assert_eq!(serde_json::json!(source.frequency_khz_max), max);
        assert!(
            draft
                .unresolved
                .iter()
                .any(|f| f == "sources.fiber.frequency_khz_min"),
            "{:?}",
            draft.unresolved
        );
        assert!(
            !draft
                .unresolved
                .iter()
                .any(|f| f == "sources.fiber.frequency_khz_max"),
            "{:?}",
            draft.unresolved
        );
    }

    #[test]
    fn a_standard_fiber_with_a_power_curve_it_cannot_read_still_reads() {
        let mut doc = one(1, false, false);
        doc["lmcPars"]["params"][0]["laserParam"]["mopaPar"]["powerMap"] =
            serde_json::json!(vec![0.0; 21]);
        let draft = read(&[("lcsparam.cfg", doc)]).unwrap();
        assert_eq!(draft.galvo.sources[0].fiber_power_map_percent, None);
    }

    #[test]
    fn a_standard_fiber_without_frequency_limits_says_they_are_missing() {
        let mut doc = one(1, false, false);
        let record = &mut doc["lmcPars"]["params"][0];
        record["lmcExtParam"]
            .as_object_mut()
            .unwrap()
            .remove("laserExtPara");
        doc["penPars"]["params"][0]
            .as_object_mut()
            .unwrap()
            .remove("mopaPulse");
        let draft = read(&[("lcsparam.cfg", doc)]).unwrap();

        let source = &draft.galvo.sources[0];
        let standard = GalvoSource::default();
        assert_eq!(
            (source.frequency_khz_min, source.frequency_khz_max),
            (standard.frequency_khz_min, standard.frequency_khz_max)
        );
        assert_eq!(source.g3_pen_pulses.unwrap().mopa_width_ns, 0);
        for field in [
            "sources.fiber.frequency_khz_min",
            "sources.fiber.frequency_khz_max",
        ] {
            assert!(
                draft.unresolved.iter().any(|f| f == field),
                "{:?}",
                draft.unresolved
            );
        }
        assert!(
            !draft
                .unresolved
                .iter()
                .any(|f| f.contains("pulse_widths_ns")),
            "{:?}",
            draft.unresolved
        );
        draft.galvo.validate().unwrap();
    }

    #[test]
    fn a_failure_carries_what_the_folder_held() {
        let notes = |error: ServiceError| {
            let (message, notes) = super::super::findings::detach(&error.message);
            (message, notes.findings)
        };
        // A laser that switches sources but has one file is missing a file.
        let (message, found) = notes(read(&[("lcsparam.cfg", one(3, true, true))]).unwrap_err());
        assert_eq!(
            message,
            "Reading the saved galvo setup: Both source records are required."
        );
        assert_eq!(found.last().unwrap(), "lcsparam_red.cfg: not there");
        // A second file for the same source is named in the notes.
        let (message, found) = notes(
            read(&[
                ("lcsparam.cfg", one(1, false, false)),
                ("lcsparam_red.cfg", one(3, false, false)),
            ])
            .unwrap_err(),
        );
        assert_eq!(
            message,
            "Reading the saved galvo setup: Both files specify the same source."
        );
        assert!(found[1].contains("laser type 1"), "{found:?}");
        let (message, found) = notes(read(&[]).unwrap_err());
        assert_eq!(
            message,
            "Reading the saved galvo setup: No settings file was found in this folder."
        );
        assert_eq!(found[1], "lcsparam.cfg: not there");
    }

    #[test]
    fn imports_only_a_positive_nominal_distance_in_the_camera_range() {
        let root = folder();
        let config = root.path().join("config");
        let camera = root.path().join("ccd/calib1");
        fs::create_dir_all(&camera).unwrap();
        fs::create_dir_all(&config).unwrap();
        fs::write(
            camera.join(HEIGHT_TABLE_FILE),
            "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,10",
        )
        .unwrap();
        let (_, table) = height_table(root.path()).unwrap();
        let path = config.join("uiparam.cfg");
        assert!(focus_distance(root.path(), &table).is_none());
        fs::write(&path, "broken").unwrap();
        assert!(focus_distance(root.path(), &table).is_none());
        for mm in [0., -1., 5., 120.5, 201.] {
            fs::write(
                &path,
                beambench_galvo::bsl::settings_file::encode_settings(
                    &json!({"fBestFocalDistance": mm, "fBestFocalDistance_B": 80.}),
                ),
            )
            .unwrap();
            assert_eq!(
                focus_distance(root.path(), &table),
                (mm == 120.5).then(|| BslFocusDistance {
                    mm,
                    table_sha256: table.sha256.clone(),
                })
            );
        }
    }

    #[test]
    fn the_height_table_is_taken_only_when_exactly_one_reads_as_one() {
        let root = tempfile::tempdir().unwrap();
        assert!(height_table(root.path()).is_none());
        let cameras = root.path().join("ccd");
        let camera = cameras.join("made-up-camera");
        fs::create_dir_all(&camera).unwrap();
        fs::create_dir_all(cameras.join("empty")).unwrap();
        let text = "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0\n";
        fs::write(camera.join(HEIGHT_TABLE_FILE), text).unwrap();

        let (folder, table) = height_table(root.path()).unwrap();

        assert_eq!(folder, "made-up-camera");
        assert_eq!(Path::new(&table.path), camera.join(HEIGHT_TABLE_FILE));
        assert_eq!(
            table.sha256,
            format!("{:x}", Sha256::digest(text.as_bytes()))
        );
        // A second table leaves it open which camera is the laser's.
        let other = cameras.join("other-camera");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join(HEIGHT_TABLE_FILE), text).unwrap();
        assert!(height_table(root.path()).is_none());
        fs::remove_dir_all(&other).unwrap();
        // A file that does not read as a height table is left out.
        fs::write(camera.join(HEIGHT_TABLE_FILE), "[HCALIB]\nPointCount=0\n").unwrap();
        assert!(height_table(root.path()).is_none());
    }

    #[test]
    fn the_setup_shape_names_types_and_groups_but_no_values() {
        let mut red = settings(3, 110.0, true, true);
        red["__SERIALIZE__INFORMATION__"] = json!({"version": "2.4.1"});
        let draft = read(&[
            ("lcsparam.cfg", settings(0, 110.0, true, true)),
            ("lcsparam_red.cfg", red),
        ])
        .unwrap();
        let shape = draft.shape.unwrap();
        assert_eq!(shape.board_name, None);
        let files: Vec<_> = shape
            .files
            .iter()
            .map(|file| (file.name.as_str(), file.laser_type, file.groups.clone()))
            .collect();
        assert_eq!(
            files,
            [
                (
                    "lcsparam.cfg",
                    Some(0),
                    vec!["co2Par".to_owned(), "mopaPar".to_owned()]
                ),
                (
                    "lcsparam_red.cfg",
                    Some(3),
                    vec!["co2Par".to_owned(), "mopaPar".to_owned()]
                ),
            ]
        );
        assert_eq!(shape.files[0].serializer_info, None);
        assert_eq!(
            shape.files[1].serializer_info.as_deref(),
            Some(r#"{"version":"2.4.1"}"#)
        );
        // Names and types only: no power curve, no field size, no version.
        assert_eq!(
            shape.signature(),
            "bsl1;board=-;lcsparam.cfg=0:co2Par,mopaPar;lcsparam_red.cfg=3:co2Par,mopaPar;"
        );
    }

    #[test]
    fn a_board_name_cannot_break_the_signature() {
        let shape = beambench_common::onboarding::BslSetupShape {
            board_name: Some("A;b=c:d\u{7}é".into()),
            files: Vec::new(),
        };
        assert_eq!(shape.signature(), "bsl1;board=A_b_c_d__;");
    }
}
