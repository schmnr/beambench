//! The laser catalog: data about lasers published between releases. A
//! catalog is used only when the project's catalog key signed it. That key
//! is not the app update key.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use std::io::Read;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use beambench_buildinfo::APP_VERSION;
use beambench_common::laser_catalog::{
    CatalogPreset, DeclarativeMachineProfile, LaserCatalog, parse_laser_catalog,
};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::context::ServiceContext;
use crate::error::ServiceResult;
use crate::persist::{laser_catalog_cache_path, write_json_atomic};

/// The project's laser catalog public key. It is not the app update key.
/// An empty key refuses every catalog.
pub const CATALOG_PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDVEQzREQkI3NEIyNzFBNDgKUldSSUdpZEx0OXZFWFM3Q2RsUlFwQjllVVFrdGVsRU1SV2NlVGZLTHpneE93UnMwWGdGMzdsc0sK";

/// Where the catalog is published. Its signature is at the same address
/// with `.sig` added.
pub const CATALOG_URL: &str = "https://updates.beambench.com/lasers/catalog.json";
const CATALOG_LIMIT: usize = 1024 * 1024;
const SIGNATURE_LIMIT: usize = 4 * 1024;

/// The catalog that ships inside this release.
const EMBEDDED_CATALOG: &str = include_str!("../../assets/laser-catalog.json");

/// Fetches a file of at most `limit` bytes.
pub trait CatalogFetcher {
    fn get(&self, url: &str, limit: usize) -> Result<Vec<u8>, String>;
}

/// Fetches over HTTPS only, with no redirects and short timeouts.
pub struct HttpsFetcher;

impl CatalogFetcher for HttpsFetcher {
    fn get(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        if !url.starts_with("https://") {
            return Err(format!("{url} is not an https address"));
        }
        let client = reqwest::blocking::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|error| error.to_string())?;
        let response = client.get(url).send().map_err(|error| error.to_string())?;
        if !response.status().is_success() {
            return Err(format!("{url} answered {}", response.status()));
        }
        let mut body = Vec::new();
        response
            .take(limit as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|error| error.to_string())?;
        if body.len() > limit {
            return Err(format!("{url} is larger than {limit} bytes"));
        }
        Ok(body)
    }
}

/// One write or read of the kept copy at a time, so it is never read half
/// written and two refreshes never both write. Downloads run outside it.
static CATALOG_LOCK: Mutex<()> = Mutex::new(());

fn catalog_lock() -> MutexGuard<'static, ()> {
    CATALOG_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `min_version` is a version, and `app_version` is that version or later.
fn meant_for(min_version: &str, app_version: &str) -> bool {
    match (Version::parse(min_version), Version::parse(app_version)) {
        (Ok(min), Ok(app)) => min <= app,
        _ => false,
    }
}

/// What a catalog refresh did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CatalogRefresh {
    /// A newer catalog was checked and kept for use.
    Updated { serial: u64 },
    /// The published catalog is not newer than the one in use.
    Unchanged,
    /// Nothing changed, and why.
    Kept { reason: String },
}

/// The catalog as fetched and its signature, kept together in one file.
#[derive(Debug, Serialize, Deserialize)]
struct KeptCatalog {
    catalog: String,
    signature: String,
}

/// Look for a newer catalog. Whatever happens, the copy in use stays usable,
/// and the reason nothing changed is noted for bug reports.
pub fn refresh_laser_catalog(ctx: &ServiceContext) -> ServiceResult<CatalogRefresh> {
    let result = refresh_with(&HttpsFetcher, CATALOG_PUBLIC_KEY, APP_VERSION);
    if matches!(result, CatalogRefresh::Updated { .. }) {
        // A newly recognized model can restrict an already connected board.
        super::machine::refresh_bsl_session(ctx);
    }
    if let CatalogRefresh::Kept { reason } = &result {
        ctx.record_support_diagnostic(
            "beambench::laser_catalog",
            "kept",
            serde_json::json!({ "reason": reason }),
        );
    }
    Ok(result)
}

pub(crate) fn refresh_with(
    fetcher: &dyn CatalogFetcher,
    key: &str,
    app_version: &str,
) -> CatalogRefresh {
    refresh_at(
        laser_catalog_cache_path().as_deref(),
        fetcher,
        key,
        app_version,
    )
}

fn refresh_at(
    path: Option<&Path>,
    fetcher: &dyn CatalogFetcher,
    key: &str,
    app_version: &str,
) -> CatalogRefresh {
    refresh_at_with_embedded(path, fetcher, key, app_version, embedded_catalog())
}

fn refresh_at_with_embedded(
    path: Option<&Path>,
    fetcher: &dyn CatalogFetcher,
    key: &str,
    app_version: &str,
    embedded: LaserCatalog,
) -> CatalogRefresh {
    let kept = |reason: String| CatalogRefresh::Kept { reason };
    // Until the catalog key exists there is nothing to trust: do not ask.
    if key.trim().is_empty() {
        return kept("no catalog key in this release".into());
    }
    let Some(path) = path else {
        return kept("no settings folder to keep a catalog in".into());
    };
    let bytes = match fetcher.get(CATALOG_URL, CATALOG_LIMIT) {
        Ok(bytes) => bytes,
        Err(error) => return kept(format!("download failed: {error}")),
    };
    let signature = match fetcher
        .get(&format!("{CATALOG_URL}.sig"), SIGNATURE_LIMIT)
        .and_then(|raw| String::from_utf8(raw).map_err(|error| error.to_string()))
    {
        Ok(signature) => signature,
        Err(error) => return kept(format!("signature download failed: {error}")),
    };
    if let Err(error) = verify_signed(key, &bytes, &signature) {
        return kept(error);
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return kept("the catalog is not UTF-8 text".into());
    };
    let catalog = match parse_laser_catalog(text.as_bytes()) {
        Ok(catalog) => catalog,
        Err(error) => return kept(error),
    };
    // Only the compare and the write hold the lock, so a slow server never
    // holds up a read of the catalog in use.
    let _lock = catalog_lock();
    let in_use = current_at_with_embedded(Some(path), key, app_version, embedded).serial;
    if catalog.serial <= in_use {
        return CatalogRefresh::Unchanged;
    }
    if !meant_for(&catalog.min_app_version, app_version) {
        return kept(format!(
            "catalog {} is for Beam Bench {} or later",
            catalog.serial, catalog.min_app_version
        ));
    }
    let json = match serde_json::to_string(&KeptCatalog {
        catalog: text,
        signature,
    }) {
        Ok(json) => json,
        Err(error) => return kept(error.to_string()),
    };
    match write_json_atomic(path, &json) {
        Ok(()) => CatalogRefresh::Updated {
            serial: catalog.serial,
        },
        Err(error) => kept(format!("could not keep the catalog: {error}")),
    }
}

/// The catalog to use now: the kept copy when it is still good, newer than
/// the one in this release and meant for this app, else the one in this release.
pub fn current_catalog() -> LaserCatalog {
    current_catalog_with(CATALOG_PUBLIC_KEY, APP_VERSION)
}

pub(crate) fn current_catalog_with(key: &str, app_version: &str) -> LaserCatalog {
    current_locked(laser_catalog_cache_path().as_deref(), key, app_version)
}

fn current_locked(path: Option<&Path>, key: &str, app_version: &str) -> LaserCatalog {
    current_locked_with_embedded(path, key, app_version, embedded_catalog())
}

fn current_locked_with_embedded(
    path: Option<&Path>,
    key: &str,
    app_version: &str,
    embedded: LaserCatalog,
) -> LaserCatalog {
    let _lock = catalog_lock();
    current_at_with_embedded(path, key, app_version, embedded)
}

/// The caller holds the catalog lock. The kept copy is checked again on
/// every read, so a copy changed on disk is never used.
fn current_at_with_embedded(
    path: Option<&Path>,
    key: &str,
    app_version: &str,
    embedded: LaserCatalog,
) -> LaserCatalog {
    let kept = path
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<KeptCatalog>(&text).ok())
        .filter(|kept| verify_signed(key, kept.catalog.as_bytes(), &kept.signature).is_ok())
        .and_then(|kept| parse_laser_catalog(kept.catalog.as_bytes()).ok());
    match kept {
        Some(catalog)
            if catalog.serial > embedded.serial
                && meant_for(&catalog.min_app_version, app_version) =>
        {
            catalog
        }
        _ => embedded,
    }
}

/// Machine presets published in the catalog in use.
pub fn catalog_presets() -> Vec<CatalogPreset> {
    current_catalog().presets
}

/// Full declarative machine profiles published in the catalog in use.
pub fn catalog_declarative_profiles() -> Vec<DeclarativeMachineProfile> {
    current_catalog().declarative_profiles
}

pub(super) fn embedded_catalog() -> LaserCatalog {
    parse_laser_catalog(EMBEDDED_CATALOG.as_bytes()).expect("the catalog in this release reads")
}

/// Check that `bytes` carry a valid signature by `public_key`. Both texts
/// are the base64 files the signer writes.
pub fn verify_signed(public_key: &str, bytes: &[u8], sig_file: &str) -> Result<(), String> {
    let key_text = decode_text(public_key, "key")?;
    let sig_text = decode_text(sig_file, "signature")?;
    let key = PublicKey::decode(&key_text).map_err(|error| format!("bad catalog key: {error}"))?;
    let signature =
        Signature::decode(&sig_text).map_err(|error| format!("bad catalog signature: {error}"))?;
    key.verify(bytes, &signature, false)
        .map_err(|error| format!("the catalog signature does not match: {error}"))
}

/// The signer writes each file as base64 of a minisign text file.
fn decode_text(base64_text: &str, what: &str) -> Result<String, String> {
    let trimmed = base64_text.trim();
    if trimmed.is_empty() {
        return Err(format!("no catalog {what}"));
    }
    let raw = BASE64
        .decode(trimmed)
        .map_err(|error| format!("bad catalog {what}: {error}"))?;
    String::from_utf8(raw).map_err(|error| format!("bad catalog {what}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_KEY: &str = include_str!("../../assets/test/laser-catalog/test.pub");
    const SIGNED: &[u8] = include_bytes!("../../assets/test/laser-catalog/catalog.json");
    const SIGNATURE: &str = include_str!("../../assets/test/laser-catalog/catalog.json.sig");
    // A public key whose private key was thrown away.
    const OTHER_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDlCQjZEOTg4MTY2NEJEOEQKUldTTnZXUVdpTm0ybXhzTFUvS04yaVQzaFNqdTAxUWRhbS9aRVY1MlJ1QW9wMVRJVmtpdUxSVDkK";

    #[test]
    fn a_signed_catalog_is_accepted() {
        verify_signed(TEST_KEY, SIGNED, SIGNATURE).unwrap();
    }

    #[test]
    fn a_changed_byte_is_refused() {
        let mut changed = SIGNED.to_vec();
        let at = changed.iter().position(|&byte| byte == b'2').unwrap();
        changed[at] = b'3';
        assert!(verify_signed(TEST_KEY, &changed, SIGNATURE).is_err());
    }

    #[test]
    fn another_keys_signature_is_refused() {
        assert!(verify_signed(OTHER_KEY, SIGNED, SIGNATURE).is_err());
    }

    #[test]
    fn an_empty_key_refuses_everything() {
        assert!(verify_signed("", SIGNED, SIGNATURE).is_err());
        assert!(verify_signed(CATALOG_PUBLIC_KEY, SIGNED, SIGNATURE).is_err());
    }

    const APP: &str = "0.2.53";

    /// Serves the given catalog and signature, or fails as told.
    struct Fake {
        catalog: Result<Vec<u8>, String>,
        signature: Result<String, String>,
    }

    impl Fake {
        fn signed() -> Self {
            Self {
                catalog: Ok(SIGNED.to_vec()),
                signature: Ok(SIGNATURE.to_string()),
            }
        }
    }

    impl CatalogFetcher for Fake {
        fn get(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
            if url == format!("{CATALOG_URL}.sig") {
                assert_eq!(limit, SIGNATURE_LIMIT);
                self.signature.clone().map(String::into_bytes)
            } else {
                assert_eq!(url, CATALOG_URL);
                assert_eq!(limit, CATALOG_LIMIT);
                self.catalog.clone()
            }
        }
    }

    fn synthetic_embedded_serial_1() -> LaserCatalog {
        parse_laser_catalog(
            br#"{"schema":1,"serial":1,"published":"2026-12-15","min_app_version":"0.0.0"}"#,
        )
        .unwrap()
    }

    fn refresh_from_serial_1(
        fetcher: &dyn CatalogFetcher,
        key: &str,
        app_version: &str,
    ) -> CatalogRefresh {
        refresh_at_with_embedded(
            laser_catalog_cache_path().as_deref(),
            fetcher,
            key,
            app_version,
            synthetic_embedded_serial_1(),
        )
    }

    fn current_from_serial_1(key: &str, app_version: &str) -> LaserCatalog {
        current_locked_with_embedded(
            laser_catalog_cache_path().as_deref(),
            key,
            app_version,
            synthetic_embedded_serial_1(),
        )
    }

    fn serial_in_use() -> u64 {
        current_from_serial_1(TEST_KEY, APP).serial
    }

    #[test]
    fn a_newer_signed_catalog_is_kept_for_next_time() {
        let _guard = crate::test_support::PersistTestGuard::new();
        assert_eq!(serial_in_use(), 1);
        assert_eq!(
            refresh_from_serial_1(&Fake::signed(), TEST_KEY, APP),
            CatalogRefresh::Updated { serial: 2 }
        );
        assert_eq!(serial_in_use(), 2);
        let kept: KeptCatalog = serde_json::from_str(
            &std::fs::read_to_string(laser_catalog_cache_path().unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(kept.catalog.as_bytes(), SIGNED);
        assert_eq!(kept.signature, SIGNATURE);
    }

    #[test]
    fn an_older_or_equal_serial_changes_nothing() {
        let _guard = crate::test_support::PersistTestGuard::new();
        refresh_from_serial_1(&Fake::signed(), TEST_KEY, APP);
        let before = std::fs::read(laser_catalog_cache_path().unwrap()).unwrap();
        assert_eq!(
            refresh_from_serial_1(&Fake::signed(), TEST_KEY, APP),
            CatalogRefresh::Unchanged
        );
        assert_eq!(
            std::fs::read(laser_catalog_cache_path().unwrap()).unwrap(),
            before
        );
    }

    #[test]
    fn a_bad_signature_keeps_the_last_good_copy() {
        let _guard = crate::test_support::PersistTestGuard::new();
        refresh_from_serial_1(&Fake::signed(), TEST_KEY, APP);
        let changed = String::from_utf8(SIGNED.to_vec())
            .unwrap()
            .replace("\"serial\": 2", "\"serial\": 9");
        let tampered = Fake {
            catalog: Ok(changed.into_bytes()),
            signature: Ok(SIGNATURE.to_string()),
        };
        assert!(matches!(
            refresh_from_serial_1(&tampered, TEST_KEY, APP),
            CatalogRefresh::Kept { .. }
        ));
        assert_eq!(serial_in_use(), 2);
    }

    #[test]
    fn a_catalog_for_a_newer_app_is_kept_aside() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let result = refresh_from_serial_1(&Fake::signed(), TEST_KEY, "0.2.52");
        assert!(matches!(result, CatalogRefresh::Kept { .. }), "{result:?}");
        assert_eq!(current_from_serial_1(TEST_KEY, "0.2.52").serial, 1);
        assert!(!laser_catalog_cache_path().unwrap().exists());
    }

    #[test]
    fn a_network_failure_keeps_the_last_good_copy() {
        let _guard = crate::test_support::PersistTestGuard::new();
        refresh_from_serial_1(&Fake::signed(), TEST_KEY, APP);
        let offline = Fake {
            catalog: Err("no network".into()),
            signature: Err("no network".into()),
        };
        let result = refresh_from_serial_1(&offline, TEST_KEY, APP);
        assert!(
            matches!(&result, CatalogRefresh::Kept { reason } if reason.contains("no network")),
            "{result:?}"
        );
        assert_eq!(serial_in_use(), 2);
    }

    #[test]
    fn a_kept_copy_changed_on_disk_is_ignored() {
        let _guard = crate::test_support::PersistTestGuard::new();
        refresh_from_serial_1(&Fake::signed(), TEST_KEY, APP);
        let path = laser_catalog_cache_path().unwrap();
        let mut kept: KeptCatalog =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        kept.catalog = kept.catalog.replace("\"serial\": 2", "\"serial\": 3");
        std::fs::write(&path, serde_json::to_string(&kept).unwrap()).unwrap();
        assert_eq!(serial_in_use(), 1);
    }

    #[test]
    fn two_refreshes_at_once_leave_one_good_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("laser-catalog-cache.json");
        let results: Vec<CatalogRefresh> = std::thread::scope(|scope| {
            let runs: Vec<_> = (0..2)
                .map(|_| {
                    scope.spawn(|| {
                        refresh_at_with_embedded(
                            Some(&path),
                            &Fake::signed(),
                            TEST_KEY,
                            APP,
                            synthetic_embedded_serial_1(),
                        )
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        assert!(
            results.contains(&CatalogRefresh::Updated { serial: 2 }),
            "{results:?}"
        );
        assert!(results.contains(&CatalogRefresh::Unchanged), "{results:?}");
        assert_eq!(
            current_at_with_embedded(Some(&path), TEST_KEY, APP, synthetic_embedded_serial_1())
                .serial,
            2
        );
    }

    /// Holds each download until told to go on.
    struct Slow {
        entered: std::sync::mpsc::Sender<()>,
        go: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl CatalogFetcher for Slow {
        fn get(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
            let _ = self.entered.send(());
            let _ = self
                .go
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
            Fake::signed().get(url, limit)
        }
    }

    #[test]
    fn reading_the_catalog_does_not_wait_for_a_slow_download() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("laser-catalog-cache.json");
        let path = &path;
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        let slow = Slow {
            entered: entered_tx,
            go: Mutex::new(go_rx),
        };
        let slow = &slow;
        std::thread::scope(|scope| {
            let refresh = scope.spawn(move || {
                refresh_at_with_embedded(
                    Some(path),
                    slow,
                    TEST_KEY,
                    APP,
                    synthetic_embedded_serial_1(),
                )
            });
            entered.recv_timeout(Duration::from_secs(10)).unwrap();
            let (read_tx, read_rx) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let _ = read_tx.send(
                    current_locked_with_embedded(
                        Some(path),
                        TEST_KEY,
                        APP,
                        synthetic_embedded_serial_1(),
                    )
                    .serial,
                );
            });
            let read = read_rx.recv_timeout(Duration::from_secs(2));
            go.send(()).unwrap();
            go.send(()).unwrap();
            assert_eq!(read, Ok(1), "a read waited for the download");
            assert_eq!(
                refresh.join().unwrap(),
                CatalogRefresh::Updated { serial: 2 }
            );
        });
    }

    #[test]
    fn an_older_app_ignores_a_kept_copy_made_for_a_newer_one() {
        let _guard = crate::test_support::PersistTestGuard::new();
        refresh_from_serial_1(&Fake::signed(), TEST_KEY, APP);
        assert_eq!(current_from_serial_1(TEST_KEY, "0.2.52").serial, 1);
        assert_eq!(current_from_serial_1(TEST_KEY, APP).serial, 2);
    }

    #[test]
    fn the_embedded_catalog_parses_with_nothing_skipped() {
        let catalog = parse_laser_catalog(EMBEDDED_CATALOG.as_bytes()).unwrap();
        assert!(catalog.skipped.is_empty(), "{:?}", catalog.skipped);
        assert_eq!(catalog.serial, 18);
        let aliencell: Vec<_> = catalog
            .declarative_profiles
            .iter()
            .filter(|p| p.controller_family == "aliencell_wifi")
            .collect();
        assert_eq!(aliencell.len(), 6);
        assert!(aliencell.iter().all(|p| p.requires_module_check));
        assert_eq!(catalog.published, "2027-01-01");
        assert!(
            !catalog.declarative_profiles.is_empty(),
            "embedded catalog should include declarative machine profiles"
        );
        for profile in &catalog.declarative_profiles {
            assert_eq!(
                profile.evidence.level,
                beambench_common::laser_catalog::ProfileEvidenceLevel::DocumentationBased,
                "embedded profile {} must be documentation_based",
                profile.id
            );
        }
        for (id, version, warning) in [
            ("atomstack_m4", 2, "diagnostics only"),
            ("sculpfun_v5", 3, "corner distortion"),
        ] {
            let profile = catalog
                .declarative_profiles
                .iter()
                .find(|p| p.id == id)
                .unwrap();
            assert_eq!(profile.version, version);
            assert!(profile.advisory["en"].contains(warning));
        }
        for id in [
            "commarker_omni_x",
            "commarker_omni_xe",
            "commarker_omni_xe_150mm",
        ] {
            let omni = catalog
                .declarative_profiles
                .iter()
                .find(|p| p.id == id)
                .unwrap_or_else(|| panic!("missing catalog entry {id}"));
            let caps = omni
                .source_capabilities
                .as_ref()
                .expect("UV source capabilities");
            assert_eq!(caps.frequency_min_khz, Some(20.0));
            assert_eq!(caps.frequency_max_khz, Some(200.0));
        }
    }

    #[test]
    fn catalog_declarative_profiles_returns_entries_from_current_catalog() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let profiles = catalog_declarative_profiles();
        assert!(!profiles.is_empty());
        assert!(profiles.iter().any(|p| p.controller_family == "grbl"));
        assert!(profiles.iter().any(|p| p.controller_family == "ruida"));
        assert!(profiles.iter().any(|p| p.controller_family == "jcz"));
        assert!(profiles.iter().any(|p| p.controller_family == "bsl"));
    }

    #[test]
    fn a_trailing_newline_in_the_key_or_signature_is_accepted() {
        let key = format!("{}\n", TEST_KEY.trim());
        let signature = format!("{}\r\n", SIGNATURE.trim());
        verify_signed(&key, SIGNED, &signature).unwrap();
    }
}
