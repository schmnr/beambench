//! Install only our own platform's binary from a newer stable release. The
//! signed checksum binds both the archive bytes and its versioned filename.
//! Never extract arbitrary paths or invoke a package manager or shell.
use sha2::{Digest, Sha256};
use std::{
    io::{self, Cursor, Read},
    path::Path,
    time::Duration,
};
use tempfile::NamedTempFile;
use tokio::sync::mpsc::UnboundedSender;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX: u64 = 256 * 1024 * 1024;

fn archive_name(version: &str) -> Result<String> {
    let version = semver::Version::parse(version.trim_start_matches('v'))?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || version <= semver::Version::parse(env!("CARGO_PKG_VERSION"))?
    {
        return Err("Expected a newer stable version".into());
    }
    let target = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu.tar.gz",
        ("macos", "aarch64" | "x86_64") => "universal-apple-darwin.zip",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc.zip",
        _ => return Err("No release archive for this platform".into()),
    };
    Ok(format!("Beam.Bench.CLI_{version}_{target}"))
}

fn verify(name: &str, bytes: &[u8], checksum: &[u8]) -> Result<()> {
    let expected = format!("{:x}  {name}", Sha256::digest(bytes));
    if std::str::from_utf8(checksum)?.trim_end() != expected {
        return Err("The signed checksum does not match this version, platform or download".into());
    }
    Ok(())
}

fn stage(dest: &Path, bytes: &[u8], name: &str) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dest.parent().ok_or("No installation directory")?)?;
    let copy = |reader: &mut dyn Read, output: &mut NamedTempFile| -> Result<()> {
        let count = io::copy(&mut reader.take(MAX + 1), output)?;
        if count == 0 || count > MAX {
            return Err("Unexpected executable size".into());
        }
        Ok(())
    };
    if name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
        let binary = if name.contains("windows-msvc") {
            "beambench-cli.exe"
        } else {
            "beambench-cli"
        };
        copy(&mut zip.by_name(binary)?, &mut file)?;
    } else {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
        let mut found = false;
        for entry in tar.entries()? {
            let mut entry = entry?;
            if entry.header().entry_type().is_file()
                && entry.path()?.as_ref() == Path::new("beambench-cli")
            {
                copy(&mut entry, &mut file)?;
                found = true;
                break;
            }
        }
        if !found {
            return Err("No CLI executable in release".into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o755))?;
    }
    file.as_file().sync_all()?;
    Ok(file)
}

fn replace(staged: NamedTempFile, dest: &Path) -> Result<Option<uuid::Uuid>> {
    // Windows allows renaming a running image but not overwriting it.
    #[cfg(windows)]
    let id = Some(uuid::Uuid::new_v4());
    #[cfg(not(windows))]
    let id = None;
    #[cfg(windows)]
    let backup = dest.with_file_name(format!(".beambench-previous-{}.exe", id.unwrap()));
    #[cfg(windows)]
    std::fs::rename(dest, &backup)?;
    if let Err(e) = staged.persist(dest) {
        #[cfg(windows)]
        {
            std::fs::rename(&backup, dest)
                .map_err(|e| format!("Previous executable at {}: {e}", backup.display()))?;
        }
        return Err(e.error.into());
    }
    Ok(id)
}

#[cfg(windows)]
pub(super) fn cleanup() {
    // Only a UUID crosses the restart. Never accept an arbitrary path.
    if let Some(id) = std::env::var("BEAMBENCH_RETIRED_CLI")
        .ok()
        .and_then(|s| uuid::Uuid::parse_str(&s).ok())
        && let Ok(exe) = std::env::current_exe()
    {
        let previous = exe.with_file_name(format!(".beambench-previous-{id}.exe"));
        std::thread::spawn(move || {
            for _ in 0..100 {
                match std::fs::remove_file(&previous) {
                    Ok(()) => return,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
            eprintln!(
                "Could not remove the old executable at {}",
                previous.display()
            );
        });
    }
}

pub(super) fn prepare(
    dest: &Path,
    version: &str,
    restart: UnboundedSender<(u16, bool, Option<uuid::Uuid>)>,
) -> Result<beambench_api::commands::Replace> {
    let version = version.trim_start_matches('v');
    let name = archive_name(version)?;
    let url = format!("https://github.com/schmnr/beambench/releases/download/v{version}/{name}");
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(180))
        .build()?;
    let fetch = |suffix: &str, max: u64| -> Result<Vec<u8>> {
        let mut data = Vec::new();
        client
            .get(format!("{url}{suffix}"))
            .send()?
            .error_for_status()?
            .take(max + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > max {
            return Err("Release file too large".into());
        }
        Ok(data)
    };
    let checksum = fetch(".sha256", 4096)?;
    let signature = fetch(".sha256.sig", 4096)?;
    let config: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tauri-app/src-tauri/tauri.conf.json"
    ))?;
    let key = config["plugins"]["updater"]["pubkey"]
        .as_str()
        .ok_or("No signing key")?;
    beambench_service::ops::laser_catalog::verify_signed(
        key,
        &checksum,
        std::str::from_utf8(&signature)?,
    )
    .map_err(|_| "Invalid CLI release signature")?;
    let bytes = fetch("", MAX)?;
    verify(&name, &bytes, &checksum)?;
    let staged = stage(dest, &bytes, &name)?;
    let dest = dest.to_owned();
    Ok(Box::new(move |port, local| {
        if restart.is_closed() {
            return Err("Host is stopping".into());
        }
        let retired = replace(staged, &dest).map_err(|e| e.to_string())?;
        restart
            .send((port, local, retired))
            .map_err(|e| e.to_string())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_binds_platform_and_version_and_installs_only_the_named_file() -> Result<()> {
        assert!(archive_name("0.0.1").is_err());
        assert!(archive_name("1.0.0/other").is_err());
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("app");
        std::fs::write(&file, b"previous")?;
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            Default::default(),
        ));
        for path in ["unrelated", "beambench-cli"] {
            let mut header = tar::Header::new_gnu();
            header.set_size(3);
            header.set_cksum();
            tar.append_data(&mut header, path, &b"new"[..])?;
        }
        let data = tar.into_inner()?.finish()?;
        let name = "example.tar.gz";
        let checksum = format!("{:x}  {name}\n", Sha256::digest(&data));
        assert!(verify("other", &data, checksum.as_bytes()).is_err());
        assert!(verify(name, b"changed", checksum.as_bytes()).is_err());
        verify(name, &data, checksum.as_bytes())?;
        let staged = stage(&file, &data, name)?;
        assert_eq!(std::fs::read(&file)?, b"previous");
        replace(staged, &file)?;
        assert_eq!(std::fs::read(&file)?, b"new");
        assert!(!dir.path().join("unrelated").exists());
        Ok(())
    }
}
