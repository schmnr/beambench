//! Setup from the files a galvo laser keeps on its own board, with no other software.
use super::factory_values::read_folder;
use super::native_reader::NativeReader;
use super::*;
use beambench_galvo::bsl::board_files::BoardFile;

/// Where the files last read from a laser are kept, inside the app's data.
const STAGING: &str = "bsl-board-read";

/// Read the connected laser's own settings into a draft. Nothing is saved to a
/// machine until the owner applies the draft.
pub fn read_bsl_from_board(
    ctx: &ServiceContext,
    selected: Option<&str>,
) -> ServiceResult<BslSetupDraft> {
    read_bsl_from_board_with_record_id(ctx, selected, None)
}

/// Read the connected laser's own settings into a draft, tagging the recorded
/// setup outcome with an optional caller-chosen `record_id` for correlation.
pub fn read_bsl_from_board_with_record_id(
    ctx: &ServiceContext,
    selected: Option<&str>,
    record_id: Option<&str>,
) -> ServiceResult<BslSetupDraft> {
    let data = crate::persist::data_dir()
        .ok_or_else(|| ServiceError::persistence("Could not determine the app data folder"))?;
    read_with_record_id(ctx, &data, selected, record_id, || {
        crate::bsl_runtime::read_board_files(ctx, selected)
    })
}

/// Read the selected board again rather than copying a possibly stale draft.
/// A backup is a new, private settings folder. No parameters are sent to the board.
pub fn backup_bsl_board(
    ctx: &ServiceContext,
    selected: Option<&str>,
    destination: &Path,
) -> ServiceResult<PathBuf> {
    let files = crate::bsl_runtime::read_board_files(ctx, selected)?;
    save_backup(destination, &files).map_err(|err| {
        ServiceError::persistence(format!("Could not back up the laser settings: {err}"))
    })
}

fn save_backup(destination: &Path, files: &[BoardFile]) -> std::io::Result<PathBuf> {
    use beambench_galvo::bsl::board_files::{MAX_FILE_BYTES, NAMES};
    let mut seen = std::collections::HashSet::new();
    if files.is_empty()
        || files.iter().any(|file| {
            !NAMES.contains(&file.path.as_str())
                || !seen.insert(&file.path)
                || file.bytes.len() > MAX_FILE_BYTES
        })
    {
        return Err(std::io::Error::other("unexpected controller file set"));
    }
    let dir = tempfile::Builder::new()
        .prefix("Beam-Bench-galvo-")
        .tempdir_in(destination)?;
    write_files(dir.path(), files)?;
    for file in files {
        if fs::read(dir.path().join(&file.path))? != file.bytes {
            return Err(std::io::Error::other("settings verification failed"));
        }
    }
    Ok(dir.keep())
}

#[cfg(test)]
pub(super) fn read_with(
    ctx: &ServiceContext,
    data: &Path,
    selected: Option<&str>,
    read: impl FnOnce() -> ServiceResult<Vec<BoardFile>>,
) -> ServiceResult<BslSetupDraft> {
    read_with_record_id(ctx, data, selected, None, read)
}

fn read_with_record_id(
    ctx: &ServiceContext,
    data: &Path,
    selected: Option<&str>,
    record_id: Option<&str>,
    read: impl FnOnce() -> ServiceResult<Vec<BoardFile>>,
) -> ServiceResult<BslSetupDraft> {
    let draft = match read() {
        Err(error) => Err(with_findings(
            error,
            &["step: reading from the laser".into()],
        )),
        Ok(files) => {
            // Names and sizes only: a bug report never carries the files.
            let mut listed: Vec<String> = files
                .iter()
                .map(|file| format!("from the laser: {} {} bytes", file.path, file.bytes.len()))
                .collect();
            listed.extend(
                beambench_galvo::bsl::board_files::NAMES
                    .iter()
                    .filter(|name| !files.iter().any(|file| file.path == **name))
                    .map(|name| format!("not on the laser: {name}")),
            );
            named_as_settings_say(files)
                .and_then(|files| stage(data, &files))
                .and_then(|root| read_folder(&root, &NativeReader))
                .map(|mut draft| {
                    draft.findings.splice(0..0, listed.iter().cloned());
                    draft
                })
                .map_err(|error| with_findings(error, &listed))
        }
    };
    record_read_with_id(ctx, draft, selected, record_id)
}

/// The board keeps each lens table under a fixed name. Settings that name
/// their table differently get a copy under that name, so setup finds it.
fn named_as_settings_say(mut files: Vec<BoardFile>) -> ServiceResult<Vec<BoardFile>> {
    for (settings, table) in [
        ("config/lcsparam.cfg", "lcsparam.cor"),
        ("config/lcsparam_red.cfg", "lcsparam_red.cor"),
    ] {
        let named = files
            .iter()
            .find(|file| file.path == settings)
            .and_then(|file| beambench_galvo::bsl::settings_file::decode_settings(&file.bytes).ok())
            .and_then(|doc| {
                doc.pointer("/lmcPars/params/0/galvoParam/szCorFile")?
                    .as_str()?
                    .rsplit(['/', '\\'])
                    .next()
                    .map(str::to_owned)
            });
        // A plain file name only, and one the board does not already have.
        let Some(named) = named.filter(|name| {
            matches!(
                Path::new(name).components().collect::<Vec<_>>().as_slice(),
                [std::path::Component::Normal(_)]
            )
        }) else {
            continue;
        };
        if let Some(bytes) = files
            .iter()
            .find(|file| file.path == table)
            .map(|file| file.bytes.clone())
        {
            if let Some(known) = files.iter().find(|f| f.path.eq_ignore_ascii_case(&named)) {
                if known.bytes != bytes {
                    return Err(ServiceError::invalid_input(
                        "Two different controller files share the same lens filename. Import the separate lens folders to verify each calibration.",
                    ));
                }
            } else {
                files.push(BoardFile { path: named, bytes });
            }
        }
    }
    Ok(files)
}

/// `error` with `first` in front of what it already noted.
pub(super) fn with_findings(mut error: ServiceError, first: &[String]) -> ServiceError {
    let (message, mut notes) = findings::detach(&error.message);
    notes.findings.splice(0..0, first.iter().cloned());
    error.message = findings::attach(&message, &notes);
    error
}

/// Write `files` to a fresh folder in `data`, replacing the last read only
/// once every file is written.
fn stage(data: &Path, files: &[BoardFile]) -> ServiceResult<PathBuf> {
    let root = data.join(STAGING);
    let partial = data.join(format!("{STAGING}.partial"));
    let _ = fs::remove_dir_all(&partial);
    let staged = write_files(&partial, files).and_then(|()| {
        if root.exists() {
            fs::remove_dir_all(&root)?;
        }
        fs::rename(&partial, &root)
    });
    if let Err(error) = staged {
        let _ = fs::remove_dir_all(&partial);
        return Err(ServiceError::persistence(format!(
            "Keeping the files read from the laser: {error}"
        )));
    }
    Ok(root)
}

fn write_files(dir: &Path, files: &[BoardFile]) -> std::io::Result<()> {
    for file in files {
        let relative = Path::new(&file.path);
        let inside = relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        if file.path.is_empty() || !inside {
            return Err(std::io::Error::other(format!(
                "the laser named a file outside its folder: {:?}",
                file.path
            )));
        }
        let path = dir.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, &file.bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::factory_values::tests::settings;
    use super::super::tests::setup_notes;
    use super::*;
    use beambench_core::AppSettings;
    use beambench_galvo::bsl::settings_file::encode_settings;

    fn file(path: &str, bytes: impl Into<Vec<u8>>) -> BoardFile {
        BoardFile {
            path: path.to_owned(),
            bytes: bytes.into(),
        }
    }

    fn grid() -> Vec<u8> {
        let mut grid = vec![0u8; 256];
        grid[..7].copy_from_slice(b"BSLCLDT");
        grid[10..18].copy_from_slice(&200.0f64.to_le_bytes());
        grid[18..26].copy_from_slice(&150.0f64.to_le_bytes());
        grid
    }

    fn settings_file(kind: u32, table: &str) -> Vec<u8> {
        let mut doc = settings(kind, 110.0, true, true);
        // As a board keeps it: the path on the factory's Windows computer.
        doc["lmcPars"]["params"][0]["galvoParam"]["szCorFile"] =
            format!("C:\\Factory\\Laser_v2/{table}").into();
        encode_settings(&doc)
    }

    /// The files a galvo laser keeps, made up, under the names the board gives them.
    fn board() -> Vec<BoardFile> {
        vec![
            file(
                "ccd/calib1/calib.calib",
                crate::ops::camera::bsl_lens::made_up_calibration(true),
            ),
            file(
                "ccd/calib1/hcalib.cfg",
                "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0\n",
            ),
            file("lcsparam.cor", grid()),
            file("lcsparam_red.cor", grid()),
            file("config/lcsparam.cfg", settings_file(0, "lcsparam.cor")),
            file(
                "config/lcsparam_red.cfg",
                settings_file(3, "lcsparam_red.cor"),
            ),
        ]
    }

    #[test]
    fn backups_are_independent_and_readable_without_factory_software() {
        let data = tempfile::tempdir().unwrap();
        let files = board();
        let first = save_backup(data.path(), &files).unwrap();
        let second = save_backup(data.path(), &files).unwrap();
        assert_ne!(first, second);
        for f in &files {
            assert_eq!(fs::read(first.join(&f.path)).unwrap(), f.bytes);
        }
        assert_eq!(
            read_folder(&first, &NativeReader)
                .unwrap()
                .galvo
                .sources
                .len(),
            2
        );
        assert!(save_backup(data.path(), &[]).is_err());
        assert!(save_backup(data.path(), &[file("../bad", vec![1])]).is_err());
        assert!(save_backup(data.path(), &[files[0].clone(), files[0].clone()]).is_err());
        assert_eq!(fs::read_dir(data.path()).unwrap().count(), 2);
    }

    fn ctx() -> ServiceContext {
        ServiceContext::with_settings(AppSettings::default())
    }

    #[test]
    fn different_calibrations_cannot_share_an_alias() {
        let mut files = board();
        files[3].bytes.push(1);
        files[4] = file("config/lcsparam.cfg", settings_file(0, "blue/lens.cor"));
        files[5] = file("config/lcsparam_red.cfg", settings_file(3, "red/LENS.cor"));
        assert!(named_as_settings_say(files).is_err());
    }

    #[test]
    fn a_laser_that_names_its_lens_file_differently_is_still_read() {
        let data = tempfile::tempdir().unwrap();
        let mut files = board();
        // The board keeps the table under its own name, whatever the
        // settings call it.
        files[4] = file("config/lcsparam.cfg", settings_file(0, "made-up-lens.cor"));

        let draft = read_with(&ctx(), data.path(), None, || Ok(files)).unwrap();

        let blue = draft.area.unwrap().blue.unwrap();
        assert_eq!(
            fs::read(&blue.grid_path).unwrap(),
            grid(),
            "{}",
            blue.grid_path
        );
    }

    /// A saved-settings reader that cannot read: the software that came with
    /// the laser is another build than the one Beam Bench knows.
    struct Unverified;

    impl super::super::BslFactorySource for Unverified {
        fn discover(&self) -> ServiceResult<Vec<BslParameterRoot>> {
            Ok(Vec::new())
        }
        fn inspect(&self, _: &BslSetupSelection) -> ServiceResult<BslSetupDraft> {
            Err(ServiceError::invalid_input(
                "This version of the installed parameter reader has not been verified.",
            ))
        }
    }

    fn selection(root: &Path) -> BslSetupSelection {
        BslSetupSelection {
            parameter_root: root.to_string_lossy().into_owned(),
        }
    }

    #[test]
    fn saved_settings_are_read_without_the_lasers_software_when_it_cannot_read_them() {
        let folder = tempfile::tempdir().unwrap();
        write_files(folder.path(), &board()).unwrap();

        for reader in [
            Some(&Unverified as &dyn super::super::BslFactorySource),
            None,
        ] {
            let draft =
                super::super::inspect_with(&ctx(), reader, &selection(folder.path())).unwrap();

            assert_eq!(draft.galvo.sources.len(), 2);
            assert_eq!(
                draft.findings[0],
                "read by Beam Bench, not by the laser's software"
            );
        }
        // Nothing to read: what the laser's software said is kept.
        let empty = tempfile::tempdir().unwrap();
        let error = super::super::inspect_with(&ctx(), Some(&Unverified), &selection(empty.path()))
            .unwrap_err();
        assert!(
            error.message.contains("has not been verified"),
            "{}",
            error.message
        );
    }

    #[test]
    fn board_files_become_a_draft() {
        let data = tempfile::tempdir().unwrap();

        let draft = read_with(&ctx(), data.path(), None, || Ok(board())).unwrap();

        let ids: Vec<_> = draft.galvo.sources.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["fiber", "diode"]);
        let staged = data.path().join(STAGING);
        let area = draft.area.unwrap();
        assert_eq!(
            Path::new(&area.red.unwrap().grid_path),
            staged.join("lcsparam_red.cor")
        );
        assert_eq!(
            Path::new(&area.blue.unwrap().grid_path),
            staged.join("lcsparam.cor")
        );
        assert!(Path::new(&draft.height_table.unwrap().path).starts_with(&staged));
        assert!(Path::new(&draft.camera_calibration.unwrap().path).starts_with(&staged));
        assert!(!data.path().join(format!("{STAGING}.partial")).exists());
        // What the laser did not have is said too, for a bug report.
        assert!(
            draft
                .findings
                .iter()
                .any(|f| f == "not on the laser: config/uiparam.cfg")
        );
        assert!(
            draft
                .findings
                .iter()
                .any(|f| f == "from the laser: lcsparam.cor 256 bytes")
        );
    }

    #[test]
    fn a_new_read_replaces_the_last_one() {
        let data = tempfile::tempdir().unwrap();
        let mut first = board();
        first.push(file("config/uiparam.cfg", "left from the last read"));
        read_with(&ctx(), data.path(), None, || Ok(first)).unwrap();

        read_with(&ctx(), data.path(), None, || Ok(board())).unwrap();

        assert!(
            !data
                .path()
                .join(STAGING)
                .join("config/uiparam.cfg")
                .exists()
        );
    }

    #[test]
    fn a_failed_read_leaves_no_partial_folder() {
        let data = tempfile::tempdir().unwrap();
        let mut files = board();
        files.insert(2, file("../outside.cfg", "x"));

        read_with(&ctx(), data.path(), None, || Ok(files)).unwrap_err();
        read_with(&ctx(), data.path(), None, || {
            Err(ServiceError::machine("timed out"))
        })
        .unwrap_err();

        let left: Vec<_> = fs::read_dir(data.path()).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_failed_read_is_recorded_for_bug_reports() {
        let data = tempfile::tempdir().unwrap();
        let ctx = ctx();
        read_with(&ctx, data.path(), None, || {
            Err(ServiceError::machine("timed out"))
        })
        .unwrap_err();
        let mut files = board();
        files[4] = file("config/lcsparam.cfg", "private words, not settings");
        read_with(&ctx, data.path(), None, || Ok(files)).unwrap_err();

        let notes = setup_notes(&ctx);
        assert_eq!(notes.len(), 2);
        let usb = notes[0].1.to_string();
        assert!(usb.contains("failed") && usb.contains("timed out"), "{usb}");
        assert!(usb.contains("reading from the laser"), "{usb}");
        let settings = notes[1].1.to_string();
        assert!(
            settings.contains("config/lcsparam.cfg 27 bytes"),
            "{settings}"
        );
        assert!(!settings.contains("private words"), "{settings}");
    }

    #[test]
    fn paths_outside_staging_are_never_written() {
        let data = tempfile::tempdir().unwrap();
        let inside = data.path().join("inside");
        for path in [
            "../outside.cfg",
            "ccd/../../outside.cfg",
            "/outside.cfg",
            "",
        ] {
            let mut files = board();
            files.push(file(path, "x"));
            read_with(&ctx(), &inside, None, || Ok(files)).unwrap_err();
        }
        assert!(!data.path().join("outside.cfg").exists());
        assert!(!Path::new("/outside.cfg").exists());
    }

    #[test]
    fn a_usb_read_that_failed_before_any_file_remembers_nothing() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let data = tempfile::tempdir().unwrap();
        let ctx = ctx();
        read_with(&ctx, data.path(), None, || {
            Err(ServiceError::machine("timed out"))
        })
        .unwrap_err();
        assert!(
            crate::ops::onboarding::list_remembered_lasers(&ctx)
                .unwrap()
                .is_empty()
        );

        // Files that were read are remembered, even when setup then fails.
        let mut files = board();
        files[4] = file("config/lcsparam.cfg", "private words, not settings");
        read_with(&ctx, data.path(), None, || Ok(files)).unwrap_err();
        let remembered = crate::ops::onboarding::list_remembered_lasers(&ctx).unwrap();
        assert_eq!(remembered.len(), 1);
        let shape = remembered[0].galvo_shape.clone().unwrap();
        assert_eq!(shape.files.len(), 1);
        assert_eq!(shape.files[0].name, "lcsparam_red.cfg");
    }
}
