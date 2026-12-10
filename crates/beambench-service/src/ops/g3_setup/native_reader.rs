//! Reads a G3's settings files without the software that wrote them.
use super::factory_values::{SettingsReader, fail};
use super::*;
use serde_json::Value;

/// Decodes the settings files itself. Lens maps come later.
pub(super) struct NativeReader;

impl SettingsReader for NativeReader {
    fn read(&self, file: &Path) -> ServiceResult<Value> {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let bytes = fs::read(file).map_err(|e| fail(format!("{name}: {e}")))?;
        beambench_galvo::bsl::settings_file::decode_settings(&bytes)
            .map_err(|e| fail(format!("{name}: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::super::factory_values::{
        read_folder,
        tests::{folder, settings},
    };
    use super::*;
    use beambench_galvo::bsl::settings_file::encode_settings;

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
        assert!(area.red.unwrap().lens_map.is_none());
        assert!(area.blue.unwrap().lens_map.is_none());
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
