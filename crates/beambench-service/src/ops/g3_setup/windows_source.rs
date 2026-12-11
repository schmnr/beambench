use super::factory_values::{FILES, SettingsReader, fail, read_folder};
use super::*;
use serde_json::Value;
use std::collections::BTreeSet;
use winreg::{RegKey, enums::*};

mod serializer;
pub(super) struct WindowsSource;
const READER_ARG: &str = "--read-g3-parameter-folder";

/// The reader that is installed with the settings in a folder.
struct Installed<'a>(&'a Path);

impl SettingsReader for Installed<'_> {
    fn read(&self, file: &Path) -> ServiceResult<Value> {
        serializer::read(self.0, file)
    }

    /// Jobs without the controller library need lens maps, worked out the
    /// same way as for a laser read over USB.
    fn lens_map(
        &self,
        doc: &Value,
        galvo: &Value,
        grid: &Path,
        table: &beambench_galvo::bsl::calibration::CorrectionSetup,
        warnings: &mut Vec<String>,
    ) -> ServiceResult<Option<beambench_galvo::bsl::lens_map::LensMap>> {
        super::native_reader::NativeReader.lens_map(doc, galvo, grid, table, warnings)
    }
}

fn candidates() -> BTreeSet<PathBuf> {
    let mut roots = BTreeSet::new();
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let reg = RegKey::predef(hive);
        for path in [
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ] {
            if let Ok(list) = reg.open_subkey(path) {
                for entry in list.enum_keys().flatten() {
                    if let Ok(key) = list.open_subkey(entry)
                        && let Ok(folder) = key.get_value::<String, _>("InstallLocation")
                    {
                        roots.insert(PathBuf::from(folder));
                    }
                }
            }
        }
    }
    // Portable installations appear here after the owner opens the application.
    if let Ok(cache) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache")
    {
        for (key, _) in cache.enum_values().flatten() {
            if let Some((exe, _)) = key.rsplit_once('.')
                && Path::new(exe)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                && let Some(folder) = Path::new(exe).parent()
            {
                roots.insert(folder.to_owned());
            }
        }
    }
    roots
}

impl G3FactorySource for WindowsSource {
    fn discover(&self) -> ServiceResult<Vec<G3ParameterRoot>> {
        let mut result = Vec::new();
        for root in candidates() {
            let config = root.join("config");
            // A G3 has both settings files. A laser with one source has one.
            if !root.is_absolute() || !FILES.iter().any(|f| config.join(f).is_file()) {
                continue;
            }
            let modified = FILES
                .iter()
                .filter_map(|f| fs::metadata(config.join(f)).ok()?.modified().ok())
                .max()
                .map(|time| chrono::DateTime::<Utc>::from(time).to_rfc3339());
            result.push(G3ParameterRoot {
                dir: root.to_string_lossy().into_owned(),
                modified,
                sources: vec!["fiber".into(), "diode".into()],
            });
        }
        result.sort_by(|a, b| b.modified.cmp(&a.modified));
        Ok(result)
    }

    fn inspect(&self, selection: &G3SetupSelection) -> ServiceResult<G3SetupDraft> {
        use std::os::windows::process::CommandExt;
        // The controller library and the reader have dependencies with identical
        // names but different ABIs. Never load them into the same process.
        let child = std::process::Command::new(std::env::current_exe().map_err(fail)?)
            .arg(READER_ARG)
            .arg(&selection.parameter_root)
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .output()
            .map_err(fail)?;
        if !child.status.success() {
            return Err(fail(format!(
                "Parameter reader exited with {}. {}",
                child.status,
                String::from_utf8_lossy(&child.stderr).trim()
            )));
        }
        let mut draft: G3SetupDraft = serde_json::from_slice(&child.stdout).map_err(fail)?;
        draft.library_dir.clone_from(&selection.library_dir);
        // The warnings say why jobs cannot run without the library. With the
        // library chosen here they run anyway.
        if library_holds_runtime(selection.library_dir.as_deref()) {
            draft.warnings.clear();
        }
        Ok(draft)
    }
}

fn library_holds_runtime(dir: Option<&str>) -> bool {
    dir.map(Path::new)
        .is_some_and(|dir| dir.is_absolute() && dir.join(sdk::LIBRARY_FILE).is_file())
}

pub fn handle_reader_invocation() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(READER_ARG)) {
        return;
    }
    let result = (|| {
        let root = args
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| fail("Missing parameter folder."))?;
        if args.next().is_some() {
            return Err(fail("Expected one parameter folder."));
        }
        let draft = read_folder(&root, &Installed(&root))?;
        serde_json::to_writer(std::io::stdout().lock(), &draft).map_err(fail)
    })();
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
    std::process::exit(0);
}
