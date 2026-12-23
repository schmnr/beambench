//! Service operations for importing EZCad2 (`markcfg7` / `markcfg0`) and
//! SeaCAD (`BslCAD.cfg`) configuration files into a galvo machine profile.

use std::fs;
use std::io::Read;
use std::path::Path;

use beambench_core::import_galvo_cfg::{
    GalvoConfigImportReport, ImportedGalvoConfig, MAX_GALVO_CFG_BYTES,
    apply_imported_galvo_config_to_profile, parse_galvo_config_bytes,
};
use beambench_core::{MachineProfile, MachineProfileId};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::events;

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

/// Read and parse a user-selected `markcfg7`, `markcfg0`, or `BslCAD.cfg` file
/// into a pre-apply review report without modifying any application state.
pub fn import_galvo_config_file(path: &Path) -> ServiceResult<GalvoConfigImportReport> {
    let file = fs::File::open(path)
        .map_err(|e| ServiceError::persistence(format!("Failed to read galvo config file: {e}")))?;
    let mut bytes = Vec::new();
    file.take(MAX_GALVO_CFG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ServiceError::persistence(format!("Failed to read galvo config file: {e}")))?;
    let file_name = path.file_name().and_then(|name| name.to_str());
    parse_galvo_config_bytes(&bytes, file_name).map_err(ServiceError::invalid_input)
}

/// Apply confirmed galvo configuration settings onto the specified profile, or
/// the currently active machine profile when `profile_id` is omitted.
pub fn apply_galvo_config_import(
    ctx: &ServiceContext,
    config: ImportedGalvoConfig,
    profile_id: Option<MachineProfileId>,
) -> ServiceResult<MachineProfile> {
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::invalid_state(
            "Disconnect before changing machine parameters.",
        ));
    }

    let result = {
        let _edit = ctx.lock_settings_edits();
        let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        let mut candidate = settings.clone();

        let target_id = profile_id
            .or(candidate.active_profile_id)
            .ok_or_else(|| ServiceError::invalid_state("No active machine profile selected."))?;
        let profile = candidate
            .machine_profiles
            .iter_mut()
            .find(|p| p.id == target_id)
            .ok_or_else(|| ServiceError::not_found("Profile not found"))?;

        apply_imported_galvo_config_to_profile(profile, &config)
            .map_err(ServiceError::invalid_input)?;
        let updated = profile.clone();

        crate::persist::save_settings(&candidate).map_err(|e| {
            ServiceError::persistence(format!("Failed to persist imported galvo settings: {e}"))
        })?;
        *settings = candidate;
        updated
    };

    super::planning::invalidate_plan_cache(ctx)?;
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": events::profile_summary(&result),
            "source": "galvo_config_import",
        }),
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::PersistTestGuard;
    use beambench_core::galvo::GalvoSourceKind;
    use beambench_core::import_galvo_cfg::{DEFAULT_MOPA_PULSE_WIDTHS_NS, GalvoConfigFormat};

    #[test]
    fn previews_and_applies_ezcad_markcfg7_to_active_profile() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::new();
        let profile = MachineProfile::default();
        let active_id = profile.id;
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.machine_profiles.push(profile);
            settings.active_profile_id = Some(active_id);
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("markcfg7");
        std::fs::write(
            &path,
            "[LMC_CFG]\r\n\
FIELDSIZE=150\r\n\
GALVOX=1\r\n\
GALVONEGATE0=0\r\n\
GALVONEGATE1=1\r\n\
JUMPSPEED=4000\r\n\
MINJUMPDELAY=100\r\n\
MAXJUMPDELAY=400\r\n\
JUMPLENGTHLIMIT=10\r\n\
LASERONDELAY=-20\r\n\
LASEROFFDELAY=150\r\n\
ENDTC=250\r\n\
POLYTC=100\r\n\
LASERTYPE=3\r\n\
ENABLEMOPA=1\r\n\
MINPWMFREQ=1000\r\n\
MAXPWMFREQ=4000000\r\n\
REDLIGHTOFFSETX=-0.8\r\n\
REDLIGHTOFFSETY=0.4\r\n\
ENABLECORFILE=1\r\n\
CORFILE=C:\\Vendor\\lens150.cor\r\n",
        )
        .unwrap();

        let report = import_galvo_config_file(&path).unwrap();
        assert_eq!(report.format, GalvoConfigFormat::EzcadMarkcfg);
        assert_eq!(
            report.config.referenced_cor_file.as_deref(),
            Some("lens150.cor")
        );

        let updated = apply_galvo_config_import(&ctx, report.config, None).unwrap();
        assert_eq!(updated.id, active_id);
        assert_eq!(updated.bed_width_mm, 150.0);
        assert_eq!(updated.bed_height_mm, 150.0);
        let galvo = updated.galvo.as_ref().unwrap();
        assert!(galvo.swap_xy);
        assert!(!galvo.flip_x);
        assert!(galvo.flip_y);
        assert_eq!(galvo.timing.jump_speed_mm_min, 240_000.0);
        assert_eq!(galvo.timing.laser_on_delay_us, -20);
        assert_eq!(galvo.pointer_offset_x_mm, -0.8);
        assert_eq!(galvo.pointer_offset_y_mm, 0.4);
        assert_eq!(galvo.correction_file, None);
        assert_eq!(galvo.sources[0].kind, GalvoSourceKind::Fiber);
        assert_eq!(
            galvo.sources[0].pulse_widths_ns,
            DEFAULT_MOPA_PULSE_WIDTHS_NS.to_vec()
        );

        // Persisted across restart.
        let reloaded = ServiceContext::new();
        let persisted_id = reloaded.settings.lock().unwrap().active_profile_id.unwrap();
        assert_eq!(persisted_id, active_id);
        let saved = reloaded
            .settings
            .lock()
            .unwrap()
            .machine_profiles
            .iter()
            .find(|p| p.id == persisted_id)
            .cloned()
            .unwrap();
        assert_eq!(saved.galvo.as_ref().unwrap().field_width_mm, 150.0);
    }

    #[test]
    fn previews_seacad_bslcad_cfg_and_refuses_apply_without_active_profile() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BslCAD.cfg");
        std::fs::write(
            &path,
            "[BSLCAD]\n\
FIELD_SIZE=175\n\
SWAP_XY=0\n\
FLIP_X=1\n\
FLIP_Y=0\n\
LASER_TYPE=CO2\n\
MINFREQKHZ=1\n\
MAXFREQKHZ=100\n\
COR_FILE=D:\\Cal\\co2_175.cor\n",
        )
        .unwrap();

        let report = import_galvo_config_file(&path).unwrap();
        assert_eq!(report.format, GalvoConfigFormat::SeacadBslcfg);
        assert_eq!(report.config.source_kind, Some(GalvoSourceKind::Co2));
        assert_eq!(
            report.config.referenced_cor_file.as_deref(),
            Some("co2_175.cor")
        );

        // Fail closed when no profile is active.
        assert!(apply_galvo_config_import(&ctx, report.config, None).is_err());
    }

    #[test]
    fn refuses_oversized_and_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let huge = dir.path().join("BslCAD.cfg");
        std::fs::write(&huge, vec![b'X'; MAX_GALVO_CFG_BYTES + 128]).unwrap();
        let err = import_galvo_config_file(&huge).unwrap_err();
        assert!(
            err.message.contains("maximum allowed size"),
            "{}",
            err.message
        );

        let missing = dir.path().join("missing.cfg");
        assert!(import_galvo_config_file(&missing).is_err());
    }
}
