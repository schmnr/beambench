//! Release-specific news for remembered lasers. This never scans for devices.

use beambench_common::laser_catalog::{GalvoFact, LaserCatalog, fact_matches_file};
use beambench_common::onboarding::{
    LaserNews, OnboardingStepKind, ProgressEntry, RecordingRequest, RememberedLaser,
};
use beambench_discovery::hardware_snapshot::is_generic_bridge_vid_pid;

use super::laser_catalog::current_catalog;
use super::onboarding::list_remembered_lasers;
use crate::context::ServiceContext;
use crate::error::ServiceResult;

pub trait ProgressSource {
    fn load(&self) -> Vec<ProgressEntry>;
}

/// The progress rows of the laser catalog in use.
struct CatalogProgress;

impl ProgressSource for CatalogProgress {
    fn load(&self) -> Vec<ProgressEntry> {
        current_catalog().progress
    }
}

pub fn load_progress_table() -> Vec<ProgressEntry> {
    CatalogProgress.load()
}

/// What Later remembers: news hidden for this app version and catalog
/// shows again once either changes.
pub fn notice_key(app_version: &str, catalog_serial: u64) -> String {
    format!("{app_version}+{catalog_serial}")
}

pub fn news_for(
    laser: &RememberedLaser,
    table: &[ProgressEntry],
    notice: &str,
) -> Option<LaserNews> {
    laser_news(laser, table, &[], notice)
}

/// What is new for a remembered laser: progress rows for its board, and
/// catalog facts that change its galvo setup and that its last setup did not
/// run with. Later hides it until the app or the catalog changes.
pub(crate) fn laser_news(
    laser: &RememberedLaser,
    table: &[ProgressEntry],
    facts: &[GalvoFact],
    notice: &str,
) -> Option<LaserNews> {
    if laser.dismissed_notice_version.as_deref() == Some(notice) {
        return None;
    }
    let (new_steps, new_recording_requests) = progress_news(laser, table);
    let galvo_facts: Vec<String> = laser
        .galvo_shape
        .as_ref()
        .map(|shape| {
            facts
                .iter()
                .filter(|fact| !laser.galvo_facts_seen.contains(&fact.id))
                .filter(|fact| shape.files.iter().any(|file| fact_matches_file(fact, file)))
                .map(|fact| fact.id.clone())
                .collect()
        })
        .unwrap_or_default();
    if new_steps.is_empty() && new_recording_requests.is_empty() && galvo_facts.is_empty() {
        return None;
    }
    Some(LaserNews {
        laser_id: laser.id.clone(),
        new_steps,
        new_recording_requests,
        galvo_facts,
    })
}

/// The steps and recordings a progress row asks of this laser that it has
/// not done yet. Nothing when no row is for it.
fn progress_news(
    laser: &RememberedLaser,
    table: &[ProgressEntry],
) -> (Vec<OnboardingStepKind>, Vec<RecordingRequest>) {
    let fp = &laser.fingerprint;
    // Also check the current list of shared chips for older saved fingerprints.
    // A galvo board's USB identity always means its own protocol, so a row
    // without a signature is news for every laser with that board, and a row
    // with one only for that laser.
    let bridge = fp.generic_bridge
        || fp
            .vendor_id
            .zip(fp.product_id)
            .is_some_and(|(vid, pid)| is_generic_bridge_vid_pid(vid, pid));
    let Some(entry) = table
        .iter()
        .filter(|row| row.fingerprint_key == fp.key)
        .filter(|row| match &row.reply_signature {
            Some(signature) => {
                !signature.trim().is_empty() && fp.reply_signature.as_ref() == Some(signature)
            }
            None => !bridge,
        })
        .max_by_key(|row| row.reply_signature.is_some())
    else {
        return (Vec::new(), Vec::new());
    };

    // A release can add a request to a wave the user has already completed.
    let mut new_steps: Vec<_> = entry
        .steps
        .iter()
        .copied()
        .filter(|step| {
            !laser
                .steps_passed
                .iter()
                .any(|passed| passed == step.as_str())
        })
        .collect();
    new_steps.sort_unstable();
    new_steps.dedup();
    // The shared USB ID alone cannot distinguish other lasers from a G3.
    let known_g3 = laser.galvo_shape.as_ref().is_some_and(|shape| {
        shape.board_name.as_deref() == Some("SEA-LASER")
            && shape.files.len() == 2
            && [0, 3]
                .iter()
                .all(|mode| shape.files.iter().any(|f| f.laser_type == Some(*mode)))
    });
    let new_recording_requests: Vec<_> = entry
        .recording_requests
        .iter()
        .filter(|request| {
            !(known_g3 && entry.reply_signature.is_none() && request.id == "bsl-passive-status-v1")
        })
        .filter(|request| !laser.recordings_sent.contains(&request.id))
        .cloned()
        .collect();
    (new_steps, new_recording_requests)
}

#[cfg(test)]
fn news_for_lasers(
    lasers: &[RememberedLaser],
    table: &[ProgressEntry],
    notice: &str,
) -> Vec<LaserNews> {
    lasers
        .iter()
        .filter_map(|laser| news_for(laser, table, notice))
        .collect()
}

/// The news for these lasers from this catalog, for this app version.
pub(crate) fn news_from(
    lasers: &[RememberedLaser],
    catalog: &LaserCatalog,
    app_version: &str,
) -> Vec<LaserNews> {
    let notice = notice_key(app_version, catalog.serial);
    lasers
        .iter()
        .filter_map(|laser| laser_news(laser, &catalog.progress, &catalog.galvo_facts, &notice))
        .collect()
}

pub fn onboarding_news(ctx: &ServiceContext) -> ServiceResult<Vec<LaserNews>> {
    Ok(news_from(
        &list_remembered_lasers(ctx)?,
        &current_catalog(),
        beambench_buildinfo::APP_VERSION,
    ))
}

/// Only a submitted recording for a current release request closes that request.
/// This never updates steps_passed or the support level.
pub fn record_sent_sample(laser_id: &str, request_id: &str) -> ServiceResult<RememberedLaser> {
    let mut lasers = crate::persist::load_onboarding_lasers();
    let laser = lasers
        .iter_mut()
        .find(|item| item.id == laser_id)
        .ok_or_else(|| crate::error::ServiceError::not_found("Unknown laser"))?;
    // Later only hides the notice: a recording sent anyway still counts.
    let table = current_catalog().progress;
    let requested = progress_news(laser, &table)
        .1
        .iter()
        .any(|request| request.id == request_id);
    if requested {
        laser.recordings_sent.push(request_id.to_owned());
    }
    let saved = laser.clone();
    if requested {
        crate::persist::save_onboarding_lasers(&lasers)
            .map_err(crate::error::ServiceError::persistence)?;
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::onboarding::{
        FingerprintTransport, LaserFingerprint, OnboardingStepKind::*, RecordingRequest,
    };
    use std::collections::HashSet;

    fn laser() -> RememberedLaser {
        RememberedLaser {
            id: "laser-1".into(),
            fingerprint: LaserFingerprint {
                key: "usb:1234:5678".into(),
                transport: FingerprintTransport::RawUsb,
                vendor_id: Some(0x1234),
                product_id: Some(0x5678),
                generic_bridge: false,
                reply_signature: None,
            },
            brand_and_model: "Sample 20W".into(),
            first_seen: String::new(),
            last_report_sent: None,
            last_report_id: None,
            dismissed_notice_version: None,
            wave_done: 1,
            recordings_sent: vec![],
            steps_passed: vec![],
            galvo_shape: None,
            galvo_facts_seen: Vec::new(),
        }
    }

    fn entry() -> ProgressEntry {
        ProgressEntry {
            fingerprint_key: laser().fingerprint.key,
            reply_signature: None,
            controller_label: "Sample".into(),
            wave: 2,
            steps: vec![ReadStatus],
            recording_requests: vec![],
        }
    }

    #[test]
    fn release_invite_matches_only_expected_fingerprint_and_deduplicates() {
        let table = load_progress_table();
        let mut sample = RememberedLaser {
            id: "case".into(),
            brand_and_model: "test".into(),
            first_seen: String::new(),
            fingerprint: LaserFingerprint {
                key: "usb:04b4:1004".into(),
                transport: FingerprintTransport::RawUsb,
                vendor_id: Some(0x04b4),
                product_id: Some(0x1004),
                generic_bridge: false,
                reply_signature: None,
            },
            last_report_sent: None,
            last_report_id: None,
            dismissed_notice_version: None,
            wave_done: 0,
            recordings_sent: vec![],
            steps_passed: vec![],
            galvo_shape: None,
            galvo_facts_seen: Vec::new(),
        };
        let news = news_for(&sample, &table, "dev").unwrap();
        assert!(news.new_steps.is_empty());
        assert_eq!(news.new_recording_requests[0].id, "bsl-passive-status-v1");
        sample.galvo_shape = Some(BslSetupShape {
            board_name: Some("SEA-LASER".into()),
            files: [0, 3]
                .into_iter()
                .map(|mode| BslShapeFile {
                    laser_type: Some(mode),
                    ..Default::default()
                })
                .collect(),
        });
        assert!(news_for(&sample, &table, "dev").is_none());
        sample.galvo_shape.as_mut().unwrap().board_name = Some("Other".into());
        assert!(news_for(&sample, &table, "dev").is_some());
        sample.galvo_shape = None;
        sample.fingerprint.generic_bridge = true;
        assert!(news_for(&sample, &table, "dev").is_none());
        sample.fingerprint.generic_bridge = false;
        sample
            .recordings_sent
            .push(news.new_recording_requests[0].id.clone());
        assert!(news_for(&sample, &table, "dev").is_none());
    }

    use beambench_common::laser_catalog::{
        GalvoFact, GalvoFactEffect, GalvoShapeMatch, LaserCatalog,
    };
    use beambench_common::onboarding::{BslSetupShape, BslShapeFile};

    /// A remembered galvo laser whose settings file is a type 3 fiber.
    fn galvo_laser() -> RememberedLaser {
        RememberedLaser {
            id: "galvo-1".into(),
            brand_and_model: String::new(),
            galvo_shape: Some(BslSetupShape {
                board_name: None,
                files: vec![BslShapeFile {
                    name: "lcsparam.cfg".into(),
                    laser_type: Some(3),
                    groups: vec!["co2Par".into(), "mopaPar".into()],
                    serializer_info: None,
                }],
            }),
            ..laser()
        }
    }

    fn galvo_fact(laser_type: u32) -> GalvoFact {
        GalvoFact {
            id: "fiber-range".into(),
            matches: GalvoShapeMatch {
                laser_type,
                groups_include: vec!["mopaPar".into()],
                serializer_info: None,
            },
            effect: GalvoFactEffect::FrequencyRange {
                min_khz: 20.0,
                max_khz: 80.0,
            },
        }
    }

    pub(crate) fn catalog(serial: u64, facts: Vec<GalvoFact>) -> LaserCatalog {
        LaserCatalog {
            schema: 1,
            serial,
            published: "2026-12-15".into(),
            min_app_version: "0.0.0".into(),
            progress: vec![],
            galvo_facts: facts,
            presets: vec![],
            declarative_profiles: vec![],
            skipped: vec![],
        }
    }

    #[test]
    fn a_fact_for_a_remembered_galvo_lasers_shape_brings_news() {
        let news = laser_news(&galvo_laser(), &[], &[galvo_fact(3)], "1").unwrap();
        assert_eq!(news.laser_id, "galvo-1");
        assert_eq!(news.galvo_facts, ["fiber-range"]);
        assert!(news.new_steps.is_empty() && news.new_recording_requests.is_empty());
    }

    #[test]
    fn a_fact_for_another_shape_brings_none() {
        assert_eq!(laser_news(&galvo_laser(), &[], &[galvo_fact(5)], "1"), None);
        // A laser that never went through galvo setup has no shape to match.
        assert_eq!(laser_news(&laser(), &[], &[galvo_fact(3)], "1"), None);
    }

    #[test]
    fn news_without_progress_entries_still_reports_galvo_facts() {
        let news = news_from(&[galvo_laser()], &catalog(2, vec![galvo_fact(3)]), "0.2.53");
        assert_eq!(news.len(), 1);
        assert_eq!(news[0].galvo_facts, ["fiber-range"]);
    }

    #[test]
    fn later_hides_galvo_news_until_the_catalog_changes() {
        let mut laser = galvo_laser();
        laser.dismissed_notice_version = Some(notice_key("0.2.53", 4));
        let lasers = [laser];
        assert!(news_from(&lasers, &catalog(4, vec![galvo_fact(3)]), "0.2.53").is_empty());
        assert_eq!(
            news_from(&lasers, &catalog(5, vec![galvo_fact(3)]), "0.2.53").len(),
            1
        );
    }

    #[test]
    fn a_fact_setup_ran_with_is_not_news_again() {
        let mut laser = galvo_laser();
        laser.galvo_facts_seen = vec!["fiber-range".into()];
        assert!(news_from(&[laser], &catalog(9, vec![galvo_fact(3)]), "0.2.53").is_empty());
    }

    #[test]
    fn a_recording_sent_after_later_still_closes_the_request() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let request = "bsl-passive-status-v1";
        let mut laser = laser();
        laser.fingerprint.key = "usb:04b4:1004".into();
        laser.fingerprint.vendor_id = Some(0x04b4);
        laser.fingerprint.product_id = Some(0x1004);
        laser.dismissed_notice_version = Some(notice_key(
            beambench_buildinfo::APP_VERSION,
            current_catalog().serial,
        ));
        crate::persist::save_onboarding_lasers(std::slice::from_ref(&laser)).unwrap();

        let saved = record_sent_sample(&laser.id, request).unwrap();

        assert_eq!(saved.recordings_sent, [request]);
    }

    #[test]
    fn a_new_wave_for_a_remembered_laser_is_news() {
        let news = news_for(&laser(), &[entry()], "1").unwrap();
        assert_eq!(news.laser_id, "laser-1");
        assert_eq!(news.new_steps, [ReadStatus]);
        assert!(news.new_recording_requests.is_empty());
    }

    #[test]
    fn steps_already_passed_are_not_news() {
        let mut laser = laser();
        laser.steps_passed.push("read_status".into());
        assert_eq!(news_for(&laser, &[entry()], "1"), None);
    }

    #[test]
    fn new_steps_are_unique_and_in_safety_order() {
        let mut row = entry();
        row.steps = vec![
            LowPowerMark,
            BeamOffJob,
            Stop,
            WaitJob,
            ColdStartStatus,
            ReadStatus,
            Stop,
        ];
        let news = news_for(&laser(), &[row], "1").unwrap();
        assert_eq!(
            news.new_steps,
            [
                ReadStatus,
                ColdStartStatus,
                Stop,
                WaitJob,
                BeamOffJob,
                LowPowerMark
            ]
        );
        for step in news.new_steps {
            assert_eq!(serde_json::to_value(step).unwrap(), step.as_str());
        }
    }

    #[test]
    fn only_outstanding_recordings_are_news_even_in_the_same_wave() {
        let mut row = entry();
        row.steps.clear();
        row.recording_requests.push(RecordingRequest {
            id: "sample".into(),
            title_key: "title".into(),
            instruction_key: "instructions".into(),
            max_seconds: 10,
        });
        let mut laser = laser();
        laser.wave_done = row.wave;
        let news = news_for(&laser, std::slice::from_ref(&row), "1").unwrap();
        assert_eq!(news.new_recording_requests, row.recording_requests);
        laser.recordings_sent.push("sample".into());
        assert_eq!(news_for(&laser, &[row], "1"), None);
    }

    #[test]
    fn later_hides_news_until_the_catalog_changes() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        crate::persist::save_onboarding_lasers(&[laser()]).unwrap();
        super::super::onboarding::dismiss_laser_notice(&ctx, "laser-1", "1.0").unwrap();
        let saved = crate::persist::load_onboarding_lasers().remove(0);
        let serial = crate::ops::laser_catalog::current_catalog().serial;
        assert_eq!(
            saved.dismissed_notice_version.as_deref(),
            Some(notice_key("1.0", serial).as_str())
        );
        assert_eq!(
            news_for(&saved, &[entry()], &notice_key("1.0", serial)),
            None
        );
        assert!(news_for(&saved, &[entry()], &notice_key("1.0", serial + 1)).is_some());
        assert!(news_for(&saved, &[entry()], &notice_key("1.1", serial)).is_some());
    }

    #[test]
    fn progress_entries_come_from_the_catalog() {
        let table = load_progress_table();
        assert_eq!(table, crate::ops::laser_catalog::current_catalog().progress);
        assert!(table.iter().any(|row| {
            row.recording_requests
                .iter()
                .any(|request| request.id == "bsl-passive-status-v1")
        }));
    }

    #[test]
    fn dismissal_is_per_laser_and_version() {
        let mut dismissed = laser();
        dismissed.dismissed_notice_version = Some("1".into());
        let mut other = laser();
        other.id = "other".into();
        let lasers = [dismissed, other];
        let news = news_for_lasers(&lasers, &[entry()], "1");
        assert_eq!(news.len(), 1);
        assert_eq!(news[0].laser_id, "other");
        assert_eq!(news_for_lasers(&lasers, &[entry()], "2").len(), 2);
    }

    fn bridge() -> (RememberedLaser, ProgressEntry) {
        let mut laser = laser();
        laser.fingerprint = LaserFingerprint {
            key: "serial:1a86:7523".into(),
            transport: FingerprintTransport::Serial,
            vendor_id: Some(0x1a86),
            product_id: Some(0x7523),
            generic_bridge: true,
            reply_signature: None,
        };
        let mut row = entry();
        row.fingerprint_key.clone_from(&laser.fingerprint.key);
        (laser, row)
    }

    #[test]
    fn a_bridge_chip_alone_never_matches() {
        let (mut laser, mut row) = bridge();
        // The flag also covers bridges identified by their interfaces alone.
        laser.fingerprint.vendor_id = None;
        laser.fingerprint.product_id = None;
        for (device, expected) in [
            (None, None),
            (Some(""), Some("")),
            (Some(" "), Some(" ")),
            (None, Some("A")),
            (Some("A"), None),
            (Some("A"), Some("B")),
        ] {
            laser.fingerprint.reply_signature = device.map(String::from);
            row.reply_signature = expected.map(String::from);
            assert_eq!(news_for(&laser, std::slice::from_ref(&row), "1"), None);
        }
    }

    #[test]
    fn a_known_bridge_with_an_outdated_flag_still_needs_a_reply() {
        let (mut laser, row) = bridge();
        laser.fingerprint.generic_bridge = false;
        assert_eq!(news_for(&laser, &[row], "1"), None);
    }

    #[test]
    fn a_bridge_chip_with_the_same_reply_signature_matches() {
        let (mut laser, mut row) = bridge();
        laser.fingerprint.reply_signature = Some("A".into());
        let mut different = row.clone();
        different.reply_signature = Some("B".into());
        different.steps = vec![Stop];
        row.reply_signature = Some("A".into());
        let news = news_for(&laser, &[different, row], "1").unwrap();
        assert_eq!(news.new_steps, [ReadStatus]);
    }

    #[test]
    fn a_signature_does_not_override_a_mismatched_fingerprint() {
        let mut row = entry();
        row.fingerprint_key = "other".into();
        row.reply_signature = Some("A".into());
        let mut laser = laser();
        laser.fingerprint.reply_signature = Some("A".into());
        assert_eq!(news_for(&laser, &[row], "1"), None);
    }

    #[test]
    fn no_remembered_lasers_means_no_news() {
        assert!(news_for_lasers(&[], &[entry()], "1").is_empty());
    }

    #[test]
    fn the_shipped_table_parses_and_has_unique_keys() {
        let table = beambench_common::laser_catalog::parse_laser_catalog(include_bytes!(
            "../../assets/laser-catalog.json"
        ))
        .unwrap()
        .progress;
        assert_eq!(load_progress_table(), table);
        let mut keys = HashSet::new();
        for row in table {
            assert!(!row.fingerprint_key.trim().is_empty());
            assert!(keys.insert((row.fingerprint_key, row.reply_signature)));
        }
    }

    #[test]
    fn news_for_one_bsl_laser_never_shows_on_another() {
        let galvo = |signature: &str| {
            let mut galvo = laser();
            galvo.fingerprint.key = "usb:04b4:1004".into();
            galvo.fingerprint.vendor_id = Some(0x04b4);
            galvo.fingerprint.product_id = Some(0x1004);
            galvo.fingerprint.reply_signature = Some(signature.into());
            galvo
        };
        let (acmer, g3) = (galvo("bsl1;board=ACMER;"), galvo("bsl1;board=SEA-LASER;"));
        let mut row = entry();
        row.fingerprint_key = "usb:04b4:1004".into();
        row.reply_signature = Some("bsl1;board=ACMER;".into());
        assert!(news_for(&acmer, &[row.clone()], "0.3.0").is_some());
        assert!(news_for(&g3, &[row.clone()], "0.3.0").is_none());
        // A row for the board is news for every laser with it.
        row.reply_signature = None;
        assert!(news_for(&acmer, &[row.clone()], "0.3.0").is_some());
        assert!(news_for(&g3, &[row], "0.3.0").is_some());
    }
}
