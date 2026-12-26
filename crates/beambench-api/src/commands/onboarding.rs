//! Thin Tauri commands for unsupported laser onboarding.

use std::sync::Arc;

use beambench_common::laser_catalog::CatalogPreset;
use beambench_common::onboarding::{
    GalvoSetupRecord, LaserFingerprint, LaserNews, OnboardingDossierInput, OnboardingTriageResult,
    RememberedLaser,
};
use beambench_service::ServiceContext;
use beambench_service::ops::laser_catalog::{self, CatalogRefresh};
use beambench_service::ops::{onboarding, onboarding_progress};

/// Machine presets published in the laser catalog in use.
pub async fn laser_catalog_presets() -> Result<Vec<CatalogPreset>, String> {
    tokio::task::spawn_blocking(laser_catalog::catalog_presets)
        .await
        .map_err(|error| error.to_string())
}

/// Look for a newer signed laser catalog and keep it for use.
pub async fn laser_catalog_refresh(svc: Arc<ServiceContext>) -> Result<CatalogRefresh, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        laser_catalog::refresh_laser_catalog(&svc).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_capture_attached(
    blind: Option<bool>,
    svc: Arc<ServiceContext>,
) -> Result<OnboardingTriageResult, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::capture_attached_for_discovery(
            &svc,
            &onboarding::SystemEnumerator,
            blind.unwrap_or(false),
        )
        .map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_capture_baseline(svc: Arc<ServiceContext>) -> Result<usize, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || onboarding::capture_baseline(&svc).map_err(Into::into))
        .await
        .map_err(|error| error.to_string())?
}

pub async fn onboarding_clear_session(svc: Arc<ServiceContext>) -> Result<(), String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::clear_onboarding_session(&svc);
    })
    .await
    .map_err(|error| error.to_string())
}

pub async fn onboarding_create_draft_profile(
    svc: Arc<ServiceContext>,
    dossier: OnboardingDossierInput,
    expected_port: String,
    expected_adapter: beambench_common::machine::ControllerModel,
    expected_baud: u32,
) -> Result<beambench_core::MachineProfile, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::create_draft_profile_from_session(
            &svc,
            &dossier,
            &expected_port,
            expected_adapter,
            expected_baud,
        )
        .map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_discovery_details(
    svc: Arc<ServiceContext>,
) -> Result<serde_json::Value, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || onboarding::discovery_details(&svc).map_err(Into::into))
        .await
        .map_err(|error| error.to_string())?
}

pub async fn onboarding_dismiss_notice(
    svc: Arc<ServiceContext>,
    id: String,
    app_version: String,
) -> Result<(), String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::dismiss_laser_notice(&svc, &id, &app_version).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_enable_discovery(
    svc: Arc<ServiceContext>,
    vid: u16,
    pid: u16,
    enable: bool,
    update: Option<bool>,
) -> Result<&'static str, String> {
    #[cfg(windows)]
    {
        let svc = Arc::clone(&svc);
        tokio::task::spawn_blocking(move || {
            onboarding::passive::laser_discovery(&svc, vid, pid, enable, update.unwrap_or(false))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(windows))]
    {
        let _ = (svc, vid, pid, enable, update);
        Ok("unsupported")
    }
}

pub fn onboarding_finish_recording() -> bool {
    onboarding::passive::finish_recording()
}

pub async fn onboarding_forget_laser(svc: Arc<ServiceContext>, id: String) -> Result<(), String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || onboarding::forget_laser(&svc, &id).map_err(Into::into))
        .await
        .map_err(|error| error.to_string())?
}

/// What galvo laser setup last read (or a specific read by `record_id`), so it can offer to send it.
pub fn onboarding_galvo_setup(
    svc: Arc<ServiceContext>,
    record_id: Option<String>,
) -> Result<Option<GalvoSetupRecord>, String> {
    onboarding::galvo_setup_record_by_id(&svc, record_id.as_deref()).map_err(Into::into)
}

pub async fn onboarding_list_lasers(
    svc: Arc<ServiceContext>,
) -> Result<Vec<RememberedLaser>, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::list_remembered_lasers(&svc).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_news(svc: Arc<ServiceContext>) -> Result<Vec<LaserNews>, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding_progress::onboarding_news(&svc).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_remember_laser(
    svc: Arc<ServiceContext>,
    fingerprint: LaserFingerprint,
    dossier: OnboardingDossierInput,
    mark_report_sent: bool,
    recording_id: Option<String>,
    report_id: Option<String>,
) -> Result<RememberedLaser, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        let laser = onboarding::remember_laser_with_report(
            &svc,
            fingerprint,
            &dossier,
            mark_report_sent,
            report_id.as_deref(),
        )
        .map_err(String::from)?;
        if mark_report_sent && let Some(id) = recording_id {
            return onboarding_progress::record_sent_sample(&laser.id, &id).map_err(Into::into);
        }
        Ok(laser)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_run_safe_probe(
    svc: Arc<ServiceContext>,
    port_name: String,
) -> Result<OnboardingTriageResult, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::run_safe_probe(&svc, &port_name).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_set_excluded_devices(
    svc: Arc<ServiceContext>,
    excluded_item_keys: Vec<String>,
) -> Result<OnboardingTriageResult, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::set_excluded_devices(&svc, excluded_item_keys).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn onboarding_stage_dossier(
    svc: Arc<ServiceContext>,
    dossier: OnboardingDossierInput,
) -> Result<(), String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::stage_dossier(&svc, dossier).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Start a laser details report from galvo laser setup.
pub async fn onboarding_stage_galvo_review(
    svc: Arc<ServiceContext>,
    dossier: OnboardingDossierInput,
    jcz_port: Option<String>,
    record_id: Option<String>,
) -> Result<Option<LaserFingerprint>, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        if let Some(port) = jcz_port {
            onboarding::stage_jcz_review(&svc, dossier, &port).map_err(Into::into)
        } else {
            onboarding::stage_galvo_review_by_id(&svc, dossier, record_id.as_deref())
                .map(|_| None)
                .map_err(Into::into)
        }
    })
    .await
    .map_err(|error| error.to_string())?
}
pub async fn onboarding_observe(
    svc: Arc<ServiceContext>,
    ready: impl Fn(u64) + Send + 'static,
    mode: String,
    target: String,
    seconds: u64,
) -> Result<serde_json::Value, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if !cfg!(windows)
        || !matches!(mode.as_str(), "network" | "serial" | "bluetooth" | "file")
        || !(1..=12).contains(&seconds)
        || target.is_empty()
        || target.len() > 4096
        || target.chars().any(char::is_control)
    {
        return Err("Choose a valid local Windows recording target.".into());
    }
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        let _guard=LOCK.try_lock().map_err(|_|"A recording is already running.")?;
        onboarding::ensure_no_active_job(&svc).map_err(|e|e.to_string())?;
        let failed="Check that BeamBench-Observe.exe is beside the wizard.";
        let path=std::env::current_exe().map_err(|_|failed)?.with_file_name("BeamBench-Observe.exe");
        let mut cmd=Command::new(path);
        #[cfg(windows)] {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child=cmd.args([mode,seconds.to_string()]).stdin(Stdio::piped())
            .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_|failed)?;
        if writeln!(child.stdin.take().ok_or(failed)?,"{target}").is_err(){
            let _=child.wait();
            return Err(failed.to_owned());
        }
        let mut lines=BufReader::new(child.stdout.take().ok_or(failed)?).lines();
        let active=matches!(lines.next(),Some(Ok(line)) if line=="READY");
        if active { ready(seconds); }
        let report=lines.next();
        let status=child.wait().map_err(|_|failed)?;
        if !status.success(){
            return Err(match status.code(){
                Some(2)=>"Enter a private IPv4 address and port, or check the recording target.",
                Some(3)=>"Windows administrator approval was cancelled or unavailable.",
                Some(4)=>"Select a small, dedicated local or removable folder.",
                Some(5)=>"Use the exact name of one paired Bluetooth device with connection status available.",
                Some(6)=>"Check the COM port number in Device Manager.",
                Some(7)=>"Windows tracing failed or lost events. Close busy apps and try again.",
                Some(8)=>"No matching events. Check the target and repeat the action after recording starts. Some drivers hide activity.",
                _=>"Windows could not observe this device.",
            }.to_owned());
        }
        let line=report.and_then(Result::ok).filter(|_|active).ok_or(failed)?;
        serde_json::from_str(&line).map_err(|_|"Invalid observation.".to_owned())
    }).await.map_err(|e|e.to_string())?
}

/// Record the selected USB device. Optionally annotate full recordings from a local log directory.
pub fn record_usb(
    svc: Arc<ServiceContext>,
    vid: u16,
    pid: u16,
    seconds: u64,
    full: Option<bool>,
    unknown: Option<bool>,
    path: Option<String>,
) -> Result<serde_json::Value, String> {
    let mut data = onboarding::passive::capture(
        &svc,
        vid,
        pid,
        seconds,
        full.unwrap_or(false),
        unknown.unwrap_or(false),
        |sent, received, bytes| {
            svc.emit_event(
                "onboarding-usb-progress",
                serde_json::json!([sent, received, bytes]),
            );
        },
    )?;
    if full.unwrap_or(false)
        && let Some(folder) = path
    {
        onboarding::actions::annotate(&mut data, std::path::Path::new(&folder));
    }
    if let Some(obj) = data.as_object_mut() {
        obj.remove("localOriginUs");
    }
    Ok(data)
}
