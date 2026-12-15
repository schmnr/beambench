//! Reads a galvo laser's saved settings on a Mac, with the software that came with the
//! laser. That software is built for Intel processors, so the reading runs in
//! a second copy of this program that is started for Intel.
use super::*;

#[cfg(target_arch = "x86_64")]
mod library;

pub(super) struct MacSource;
const READER_ARG: &str = "--read-bsl-parameter-folder";
const FILES: [&str; 2] = ["lcsparam.cfg", "lcsparam_red.cfg"];
/// Where an application keeps its data folder and its libraries.
const DATA: &str = "Contents/Resources/Data";
#[cfg(target_arch = "x86_64")]
const LIBRARIES: &str = "Contents/Frameworks";

fn fail(message: impl std::fmt::Display) -> ServiceError {
    ServiceError::invalid_input(format!("Reading the saved galvo setup: {message}"))
}

/// A Gweike G3 has both settings files. A laser with one source has one of them.
fn has_settings(data: &Path) -> bool {
    FILES.iter().any(|f| data.join("config").join(f).is_file())
}

/// The applications that hold laser settings in `dir`: the folder itself when it
/// is one, otherwise the applications directly inside it.
fn applications(dir: &Path) -> Vec<PathBuf> {
    if has_settings(&dir.join(DATA)) {
        return vec![dir.to_owned()];
    }
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| has_settings(&path.join(DATA)))
        .collect();
    found.sort();
    found
}

impl BslFactorySource for MacSource {
    fn data_dir(&self, root: &Path) -> PathBuf {
        root.join(DATA)
    }

    fn discover(&self) -> ServiceResult<Vec<BslParameterRoot>> {
        let mut folders = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            folders.push(Path::new(&home).join("Applications"));
        }
        let mut result = Vec::new();
        for application in folders.iter().flat_map(|folder| applications(folder)) {
            let config = application.join(DATA).join("config");
            let modified = FILES
                .iter()
                .filter_map(|f| fs::metadata(config.join(f)).ok()?.modified().ok())
                .max()
                .map(|time| chrono::DateTime::<Utc>::from(time).to_rfc3339());
            result.push(BslParameterRoot {
                dir: application.to_string_lossy().into_owned(),
                modified,
                sources: vec!["fiber".into(), "diode".into()],
            });
        }
        result.sort_by(|a, b| b.modified.cmp(&a.modified));
        Ok(result)
    }

    fn inspect(&self, selection: &BslSetupSelection) -> ServiceResult<BslSetupDraft> {
        let child = std::process::Command::new("/usr/bin/arch")
            .arg("-x86_64")
            .arg(std::env::current_exe().map_err(fail)?)
            .arg(READER_ARG)
            .arg(&selection.parameter_root)
            .output()
            .map_err(fail)?;
        if !child.status.success() {
            let said = String::from_utf8_lossy(&child.stderr);
            // `arch` itself reports a program or a Mac that cannot run Intel code.
            if said.contains("Bad CPU type") || said.contains("arch:") {
                return Err(fail(
                    "Your laser's software runs on Intel processors. On this Mac that needs Rosetta, and a copy of Beam Bench that includes its Intel part.",
                ));
            }
            // The reader's own message, and what most often is missing. What
            // the reader noted about the folder stays behind the message.
            let (said, notes) = super::findings::detach(said.trim());
            return Err(ServiceError::invalid_input(super::findings::attach(
                &format!(
                    "{} If these are not your laser's settings yet: open the software that came with your laser, connect to the laser and use Read Parameters. Then close it and try again.",
                    said.trim()
                ),
                &notes,
            )));
        }
        serde_json::from_slice(&child.stdout).map_err(fail)
    }
}

/// When this program was started to read a settings folder, do that, print
/// the draft and exit.
pub fn handle_reader_invocation() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(READER_ARG)) {
        return;
    }
    let result = (|| {
        let chosen = args
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| fail("Missing settings folder."))?;
        if args.next().is_some() || !chosen.is_absolute() {
            return Err(fail("Expected one settings folder."));
        }
        let [application] = applications(&chosen).try_into().map_err(|_| {
            fail("Choose the application that came with your laser, or the folder it is in.")
        })?;
        let draft = read(&application)?;
        serde_json::to_writer(std::io::stdout().lock(), &draft).map_err(fail)
    })();
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

#[cfg(target_arch = "x86_64")]
fn read(application: &Path) -> ServiceResult<BslSetupDraft> {
    let reader = library::Installed::open(&application.join(LIBRARIES))?;
    super::factory_values::read_folder(&application.join(DATA), &reader)
}

#[cfg(not(target_arch = "x86_64"))]
fn read(_application: &Path) -> ServiceResult<BslSetupDraft> {
    Err(fail("The settings reader must be started for Intel."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn application(folder: &Path, name: &str) -> PathBuf {
        let app = folder.join(name);
        let config = app.join(DATA).join("config");
        fs::create_dir_all(&config).unwrap();
        for file in FILES {
            fs::write(config.join(file), b"made up").unwrap();
        }
        app
    }

    #[test]
    fn settings_are_found_in_an_application_or_in_the_folder_it_is_in() {
        let folder = tempfile::tempdir().unwrap();
        let app = application(folder.path(), "Laser.app");
        fs::create_dir_all(folder.path().join("Other.app").join(DATA)).unwrap();
        assert_eq!(applications(folder.path()), vec![app.clone()]);
        assert_eq!(applications(&app), vec![app.clone()]);
        assert!(applications(&app.join("Contents")).is_empty());
        assert!(applications(&folder.path().join("missing")).is_empty());
    }
}
