//! Reads a galvo laser's settings files without the software that wrote them.
use super::factory_values::{SettingsReader, fail};
use super::*;
use beambench_galvo::bsl::calibration::CorrectionSetup;
use beambench_galvo::bsl::lens_map::LensMap;
use beambench_galvo::bsl::lens_model::{CorrectionTable, GalvoSettings, LensModel};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Decodes the settings files and works out the lens maps itself.
pub(super) struct NativeReader;

impl SettingsReader for NativeReader {
    fn read(&self, file: &Path) -> ServiceResult<Value> {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let bytes = fs::read(file).map_err(|e| fail(format!("{name}: {e}")))?;
        beambench_galvo::bsl::settings_file::decode_settings(&bytes)
            .map_err(|e| fail(format!("{name}: {e}")))
    }

    /// A lens map Beam Bench works out from the table and the scanner
    /// settings. Where it cannot, the laser is set up without one, jobs stay
    /// off and the owner is told why.
    fn lens_map(
        &self,
        _doc: &Value,
        galvo: &Value,
        grid: &Path,
        table: &CorrectionSetup,
        warnings: &mut Vec<String>,
    ) -> ServiceResult<Option<LensMap>> {
        match native_lens_map(galvo, grid, table) {
            Ok(map) => Ok(Some(map)),
            Err(why) => {
                if !warnings.contains(&why) {
                    warnings.push(why);
                }
                Ok(None)
            }
        }
    }
}

pub(super) fn native_lens_map(
    galvo: &Value,
    grid: &Path,
    table: &CorrectionSetup,
) -> Result<LensMap, String> {
    let settings: GalvoSettings = serde_json::from_value(galvo.clone()).map_err(|e| {
        format!("Beam Bench cannot work out this laser's lens correction yet: its settings are incomplete ({e}).")
    })?;
    // Read once more, so check these are the bytes setup checked.
    let bytes =
        fs::read(grid).map_err(|e| format!("Reading the lens correction table failed: {e}"))?;
    if !table
        .grid_sha256
        .eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(&bytes)))
    {
        return Err(
            "The lens correction table changed while it was read. Run galvo setup again.".into(),
        );
    }
    let model = LensModel::new(&CorrectionTable::parse(&bytes)?, &settings)?;
    let mut complete = true;
    let map = LensMap::sample(
        table.grid_sha256.clone(),
        table.scanner,
        table.table_work_area_mm,
        |x, y| {
            model.counts(x, y).unwrap_or_else(|| {
                complete = false;
                (0, 0)
            })
        },
    );
    if !complete {
        return Err("Beam Bench cannot work out this laser's lens correction yet: its table gives no position for part of the field.".into());
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::super::factory_values::{
        read_folder,
        tests::{folder, settings},
    };
    use super::*;
    use beambench_galvo::bsl::settings_file::encode_settings;
    use serde_json::json;

    fn write(root: &Path, name: &str, doc: &Value) {
        let config = root.join("config");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join(name), encode_settings(doc)).unwrap();
    }

    fn source(kind: u32) -> Value {
        let mut doc = settings(kind, 110.0, true, true);
        doc["lmcPars"]["params"][0]["galvoParam"]["szCorFile"] = "made-up.cor".into();
        doc
    }

    #[test]
    fn reads_a_generated_folder_into_a_draft() {
        let root = folder();
        write(root.path(), "lcsparam.cfg", &source(0));
        write(root.path(), "lcsparam_red.cfg", &source(3));

        let draft = read_folder(root.path(), &NativeReader).unwrap();

        let ids: Vec<_> = draft.galvo.sources.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["fiber", "diode"]);
        let area = draft.area.unwrap();
        // The made-up table here is a header and nothing else.
        assert!(area.red.unwrap().lens_map.is_none());
        assert!(area.blue.unwrap().lens_map.is_none());
        assert!(
            draft.warnings.iter().any(|w| w.contains("lens correction")),
            "{:?}",
            draft.warnings
        );
    }

    /// A whole correction table that changes nothing: no smooth terms and no
    /// measured positions, over a 200 mm lens with a 150 mm table.
    fn plain_table(root: &Path) {
        let mut grid = vec![0u8; 65304];
        grid[..8].copy_from_slice(b"BSLCLDT4");
        grid[10..18].copy_from_slice(&200f64.to_le_bytes());
        grid[18..26].copy_from_slice(&150f64.to_le_bytes());
        for offset in [480, 488, 496, 504, 544, 568] {
            grid[offset..offset + 8].copy_from_slice(&1f64.to_le_bytes());
        }
        fs::write(root.join("made-up.cor"), grid).unwrap();
    }

    fn whole_source(kind: u32, correction_type: i64) -> Value {
        let mut doc = source(kind);
        let galvo = &mut doc["lmcPars"]["params"][0]["galvoParam"];
        galvo["nResolution"] = 65535.into();
        galvo["rotateCenter"] = json!({"x": 0.0, "y": 0.0});
        galvo["corType"] = correction_type.into();
        doc
    }

    #[test]
    fn a_laser_read_without_its_software_gets_lens_maps() {
        let root = folder();
        plain_table(root.path());
        write(root.path(), "lcsparam.cfg", &whole_source(0, 0));
        write(root.path(), "lcsparam_red.cfg", &whole_source(3, 0));

        let draft = read_folder(root.path(), &NativeReader).unwrap();

        assert!(draft.warnings.is_empty(), "{:?}", draft.warnings);
        let area = draft.area.unwrap();
        for source in [area.red.unwrap(), area.blue.unwrap()] {
            let map = source.lens_map.expect("a lens map");
            assert_eq!(map.grid_sha256, source.profile.grid_sha256);
            assert!(map.covers(source.profile.work_area_mm));
            assert_eq!(map.at(0.0, 0.0), Some((32768, 32768)));
            // 65535 counts over the 200 mm lens; the table's own flags are
            // off, so the settings' reversed Y does not apply.
            assert_eq!(map.at(9.375, -9.375), Some((35840, 29696)));
        }
    }

    #[test]
    fn a_table_that_changed_since_it_was_checked_gets_no_lens_map() {
        let root = folder();
        plain_table(root.path());
        let doc = whole_source(3, 0);
        let galvo = &doc["lmcPars"]["params"][0]["galvoParam"];
        let table = CorrectionSetup {
            scanner: beambench_galvo::bsl::calibration::ScannerSettings {
                galvo_size_mm: 200.0,
                swap_xy: false,
                reverse_x: false,
                reverse_y: true,
                rotation_deg: 0.0,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            },
            grid_sha256: "0".repeat(64),
            grid_bytes: 65304,
            work_area_mm: 110.0,
            table_galvo_size_mm: 200.0,
            table_work_area_mm: 150.0,
        };
        let error = native_lens_map(galvo, &root.path().join("made-up.cor"), &table).unwrap_err();
        assert!(error.contains("changed"), "{error}");
    }

    #[test]
    fn a_table_beam_bench_cannot_follow_gets_no_lens_map_and_says_why() {
        let root = folder();
        plain_table(root.path());
        write(root.path(), "lcsparam.cfg", &whole_source(0, 2));
        write(root.path(), "lcsparam_red.cfg", &whole_source(3, 2));

        let draft = read_folder(root.path(), &NativeReader).unwrap();

        let area = draft.area.unwrap();
        assert!(area.red.unwrap().lens_map.is_none());
        assert!(area.blue.unwrap().lens_map.is_none());
        // Said once, not once for each source.
        assert_eq!(draft.warnings.len(), 1, "{:?}", draft.warnings);
        assert!(
            draft.warnings[0].contains("correction type 2"),
            "{:?}",
            draft.warnings
        );
    }

    #[test]
    fn a_file_that_is_not_a_settings_file_is_refused_by_name() {
        let root = folder();
        let config = root.path().join("config");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("lcsparam.cfg"), b"not settings at all").unwrap();

        let error = NativeReader.read(&config.join("lcsparam.cfg")).unwrap_err();

        assert!(error.message.contains("lcsparam.cfg"), "{}", error.message);
    }

    #[test]
    fn a_windows_correction_path_names_the_table_on_every_computer() {
        let root = folder();
        // One fiber source, so one settings file is a whole laser.
        let mut doc = settings(3, 110.0, true, false);
        doc["lmcPars"]["params"][0]["galvoParam"]["szCorFile"] =
            "C:\\Users\\factory\\made-up.cor".into();
        write(root.path(), "lcsparam_red.cfg", &doc);

        let draft = read_folder(root.path(), &NativeReader).unwrap();

        let fiber = draft.area.unwrap().red.unwrap();
        assert_eq!(Path::new(&fiber.grid_path), root.path().join("made-up.cor"));
    }
}
