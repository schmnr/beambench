//! A G3's factory values, read from the settings files its own software
//! saved on this computer.
use super::*;
use beambench_core::galvo::{
    G3MasterOscillatorTiming, G3PenPulseDefaults, G3ProvenanceKind, G3SourceSelector,
};
use beambench_galvo::bsl::calibration::CorrectionSetup;
use beambench_galvo::bsl::lens_map::LensMap;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The two settings files, one for each laser source.
pub(super) const FILES: [&str; 2] = ["lcsparam.cfg", "lcsparam_red.cfg"];

/// Reads settings files with the software that wrote them.
pub(super) trait SettingsReader {
    /// One settings file as JSON.
    fn read(&self, file: &Path) -> ServiceResult<Value>;

    /// The lens map of one source, on a computer whose jobs need one. `doc`
    /// is the source's settings file, `galvo` its scanner settings in it and
    /// `grid` its correction table, which `table` describes.
    fn lens_map(
        &self,
        _doc: &Value,
        _galvo: &Value,
        _grid: &Path,
        _table: &CorrectionSetup,
    ) -> ServiceResult<Option<LensMap>> {
        Ok(None)
    }
}

pub(super) fn fail(message: impl std::fmt::Display) -> ServiceError {
    ServiceError::invalid_input(format!("Reading the saved G3 setup: {message}"))
}

fn value<T: DeserializeOwned>(v: &Value, key: &str) -> ServiceResult<T> {
    serde_json::from_value(
        v.pointer(key)
            .cloned()
            .ok_or_else(|| fail(format!("Missing {key}")))?,
    )
    .map_err(|e| fail(format!("{key}: {e}")))
}

/// Read both settings files of the installation in `root` into a draft.
pub(super) fn read_folder(root: &Path, reader: &dyn SettingsReader) -> ServiceResult<G3SetupDraft> {
    if !root.is_absolute() {
        return Err(fail("Select an absolute installation folder."));
    }
    let mut draft = G3SetupDraft {
        schema_version: SCHEMA_VERSION,
        galvo: basic_galvo(),
        area: None,
        library_dir: None,
        provenance: Vec::new(),
        warnings: Vec::new(),
        unresolved: vec![
            "sources.fiber.pulse_widths_ns (hardware range)".into(),
            "sources.diode.frequency_khz_min".into(),
            "sources.diode.frequency_khz_max".into(),
        ],
    };
    let mut areas = [None, None];
    let mut saved_axis = None;
    for file in FILES {
        let doc = reader.read(&root.join("config").join(file))?;
        let records = doc
            .pointer("/lmcPars/params")
            .and_then(Value::as_array)
            .ok_or_else(|| fail("Missing source records."))?;
        let [p] = records.as_slice() else {
            return Err(fail("Expected one source record in each file."));
        };
        let mode: u32 = value(p, "/laserParam/laserType")?;
        let idx = match mode {
            3 => 0,
            0 => 1,
            _ => return Err(fail(format!("Unsupported laser mode {mode}."))),
        };
        if areas[idx].is_some() {
            return Err(fail("Both files specify the same source."));
        }
        let s = &mut draft.galvo.sources[idx];
        let mut trace = |field: &str, key: &str, units: Option<&str>, kind| {
            draft.provenance.push(G3FieldProvenance {
                field: field.into(),
                file: file.into(),
                key: key.into(),
                units: units.map(str::to_owned),
                kind,
            })
        };
        use G3ProvenanceKind::{Copied, Derived};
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
        let mut common = None;
        for pen in pens {
            let defaults = G3PenPulseDefaults {
                pulse_width_us: value(pen, "/pulseWidth")?,
                mopa_width_ns: value(pen, "/mopaPulse")?,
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
        if idx == 0 {
            s.name = "MOPA fiber (red)".into();
            let m = &p["laserParam"]["mopaPar"];
            let limits = &p["lmcExtParam"]["laserExtPara"]["laserExtParaMOPA"];
            s.fiber_power_map_percent = Some(value(m, "/powerMap")?);
            s.g3_mo_timing = Some(G3MasterOscillatorTiming {
                open_us: value(m, "/moOnTime")?,
                close_us: value(m, "/moOffTime")?,
                leak_type: Some(value(m, "/leakType")?),
            });
            s.frequency_khz_min = value(limits, "/fMinPWMFreq")?;
            s.frequency_khz_max = value(limits, "/fMaxPWMFreq")?;
            let adjustable = value::<bool>(limits, "/bPulseWidthEnable")?;
            if adjustable {
                let saved = u32::from(defaults.mopa_width_ns);
                s.pulse_widths_ns = vec![saved];
                s.pulse_widths_ns.extend(
                    [100, 10, 30, 50, 150, 170, 180, 200]
                        .into_iter()
                        .filter(|width| *width != saved),
                );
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
            // Editor bounds from the G3 preset. The saved diode settings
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
        let saved_path = PathBuf::from(value::<String>(g, "/szCorFile")?);
        let grid = PathBuf::from(
            saved_path
                .file_name()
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
        let lens_map = reader.lens_map(&doc, g, &grid_path, &table)?;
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
        for key in ["doorGpi", "laserSourceGpo"] {
            if !value::<bool>(&io[key], "/bEnable")? {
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
                let selector = G3SourceSelector {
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
        let signature = (
            value::<bool>(axis, "/axisEnable")?,
            value::<u8>(axis, "/axisId")?,
            value::<f64>(axis, "/pitchPulse")?,
            value::<f64>(axis, "/screwPitch")?,
            value::<bool>(axis, "/bRevRot")?,
            value::<bool>(axis, "/bRotAxis")?,
        );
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
                && (1.0..=f64::from(i32::MAX)).contains(&step)
            {
                draft.galvo.g3_lift_half_mm_pulses = Some(-(step as i32));
                trace(
                    "g3_lift_half_mm_pulses",
                    "axisZParExt.setting.pitchPulse / screwPitch × 0.5; measured Up sign for non-reversed G3 Z",
                    Some("pulses"),
                    Derived,
                );
            }
        }
        draft.provenance.push(G3FieldProvenance {
            field: format!("area.{color}.grid_sha256"),
            file: profile.grid_file.to_string_lossy().into_owned(),
            key: "SHA-256 of file bytes".into(),
            units: None,
            kind: Derived,
        });
        areas[idx] = Some(G3AreaDraft {
            profile,
            grid_path: grid_path.to_string_lossy().into_owned(),
            lens_map,
        });
    }
    let [Some(red), Some(blue)] = areas else {
        return Err(fail("Both source records are required."));
    };
    if draft.galvo.cover_input_bit.is_none() || draft.galvo.g3_source_selector.is_none() {
        return Err(fail("Missing enabled door input or source selector."));
    }
    if draft.galvo.g3_z_axis_index.is_none() {
        draft.unresolved.push("g3_z_axis_index".into());
    }
    if draft.galvo.g3_lift_half_mm_pulses.is_none() {
        draft.unresolved.push("g3_lift_half_mm_pulses".into());
    }
    draft.galvo.field_width_mm = red.profile.work_area_mm.min(blue.profile.work_area_mm);
    draft.galvo.field_height_mm = draft.galvo.field_width_mm;
    draft.area = Some(G3AreaDrafts { red, blue });
    if !draft.galvo.sources[0].pulse_widths_ns.is_empty() {
        draft.provenance.push(G3FieldProvenance {
            field: "sources.fiber.pulse_widths_ns".into(),
            file: "G3 User Manual".into(),
            key: "Printed page 25, G3 Pro/Ultra red-source material examples".into(),
            units: Some("ns".into()),
            kind: G3ProvenanceKind::Copied,
        });
    }
    // The values this reader could not find are listed in `unresolved`, which
    // the setup screen shows in the app language.
    Ok(draft)
}
