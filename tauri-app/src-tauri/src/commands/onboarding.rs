//! Thin Tauri commands for unsupported laser onboarding.

use std::sync::Arc;

use beambench_common::laser_catalog::CatalogPreset;
use beambench_common::onboarding::{
    GalvoSetupRecord, LaserFingerprint, LaserNews, OnboardingDossierInput, OnboardingTriageResult,
    RememberedLaser,
};
use beambench_service::ServiceContext;
use beambench_service::ops::laser_catalog::CatalogRefresh;
use beambench_service::ops::onboarding;
use tauri::State;

#[tauri::command]
pub async fn onboarding_discovery_details(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<serde_json::Value, String> {
    beambench_api::commands::onboarding::onboarding_discovery_details(svc.inner().clone()).await
}

#[tauri::command]
pub async fn onboarding_capture_baseline(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<usize, String> {
    beambench_api::commands::onboarding::onboarding_capture_baseline(svc.inner().clone()).await
}

#[tauri::command]
pub async fn onboarding_capture_attached(
    blind: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<OnboardingTriageResult, String> {
    beambench_api::commands::onboarding::onboarding_capture_attached(blind, svc.inner().clone())
        .await
}

#[tauri::command]
pub async fn onboarding_set_excluded_devices(
    svc: State<'_, Arc<ServiceContext>>,
    excluded_item_keys: Vec<String>,
) -> Result<OnboardingTriageResult, String> {
    beambench_api::commands::onboarding::onboarding_set_excluded_devices(
        svc.inner().clone(),
        excluded_item_keys,
    )
    .await
}

#[tauri::command]
pub async fn onboarding_create_draft_profile(
    svc: State<'_, Arc<ServiceContext>>,
    dossier: OnboardingDossierInput,
    expected_port: String,
    expected_adapter: beambench_common::machine::ControllerModel,
    expected_baud: u32,
) -> Result<beambench_core::MachineProfile, String> {
    beambench_api::commands::onboarding::onboarding_create_draft_profile(
        svc.inner().clone(),
        dossier,
        expected_port,
        expected_adapter,
        expected_baud,
    )
    .await
}

#[tauri::command]
pub async fn onboarding_stage_dossier(
    svc: State<'_, Arc<ServiceContext>>,
    dossier: OnboardingDossierInput,
) -> Result<(), String> {
    beambench_api::commands::onboarding::onboarding_stage_dossier(svc.inner().clone(), dossier)
        .await
}

/// What galvo laser setup last read (or a specific read by `record_id`), so it can offer to send it.
#[tauri::command]
pub fn onboarding_galvo_setup(
    svc: State<'_, Arc<ServiceContext>>,
    record_id: Option<String>,
) -> Result<Option<GalvoSetupRecord>, String> {
    beambench_api::commands::onboarding::onboarding_galvo_setup(svc.inner().clone(), record_id)
}

/// Start a laser details report from galvo laser setup.
#[tauri::command]
pub async fn onboarding_stage_galvo_review(
    svc: State<'_, Arc<ServiceContext>>,
    dossier: OnboardingDossierInput,
    jcz_port: Option<String>,
    record_id: Option<String>,
) -> Result<Option<LaserFingerprint>, String> {
    beambench_api::commands::onboarding::onboarding_stage_galvo_review(
        svc.inner().clone(),
        dossier,
        jcz_port,
        record_id,
    )
    .await
}

#[tauri::command]
pub async fn onboarding_run_safe_probe(
    svc: State<'_, Arc<ServiceContext>>,
    port_name: String,
) -> Result<OnboardingTriageResult, String> {
    beambench_api::commands::onboarding::onboarding_run_safe_probe(svc.inner().clone(), port_name)
        .await
}

#[tauri::command]
pub async fn onboarding_remember_laser(
    svc: State<'_, Arc<ServiceContext>>,
    fingerprint: LaserFingerprint,
    dossier: OnboardingDossierInput,
    mark_report_sent: bool,
    recording_id: Option<String>,
    report_id: Option<String>,
) -> Result<RememberedLaser, String> {
    beambench_api::commands::onboarding::onboarding_remember_laser(
        svc.inner().clone(),
        fingerprint,
        dossier,
        mark_report_sent,
        recording_id,
        report_id,
    )
    .await
}

#[tauri::command]
pub async fn onboarding_news(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<LaserNews>, String> {
    beambench_api::commands::onboarding::onboarding_news(svc.inner().clone()).await
}

/// Look for a newer signed laser catalog and keep it for use.
#[tauri::command]
pub async fn laser_catalog_refresh(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<CatalogRefresh, String> {
    beambench_api::commands::onboarding::laser_catalog_refresh(svc.inner().clone()).await
}

/// Machine presets published in the laser catalog in use.
#[tauri::command]
pub async fn laser_catalog_presets() -> Result<Vec<CatalogPreset>, String> {
    beambench_api::commands::onboarding::laser_catalog_presets().await
}

#[tauri::command]
pub async fn onboarding_dismiss_notice(
    svc: State<'_, Arc<ServiceContext>>,
    id: String,
    app_version: String,
) -> Result<(), String> {
    beambench_api::commands::onboarding::onboarding_dismiss_notice(
        svc.inner().clone(),
        id,
        app_version,
    )
    .await
}

#[tauri::command]
pub async fn onboarding_list_lasers(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<RememberedLaser>, String> {
    beambench_api::commands::onboarding::onboarding_list_lasers(svc.inner().clone()).await
}

#[tauri::command]
pub async fn onboarding_forget_laser(
    svc: State<'_, Arc<ServiceContext>>,
    id: String,
) -> Result<(), String> {
    beambench_api::commands::onboarding::onboarding_forget_laser(svc.inner().clone(), id).await
}

#[tauri::command]
pub async fn onboarding_clear_session(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    beambench_api::commands::onboarding::onboarding_clear_session(svc.inner().clone()).await
}

#[tauri::command]
pub async fn onboarding_enable_discovery(
    svc: State<'_, Arc<ServiceContext>>,
    vid: u16,
    pid: u16,
    enable: bool,
    update: Option<bool>,
) -> Result<&'static str, String> {
    beambench_api::commands::onboarding::onboarding_enable_discovery(
        svc.inner().clone(),
        vid,
        pid,
        enable,
        update,
    )
    .await
}

#[tauri::command]
pub fn onboarding_finish_recording() -> bool {
    beambench_api::commands::onboarding::onboarding_finish_recording()
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Preserve named IPC parameters for older callers.
pub async fn onboarding_passive_usb(
    svc: State<'_, Arc<ServiceContext>>,
    vid: u16,
    pid: u16,
    seconds: u64,
    full: Option<bool>,
    unknown: Option<bool>,
    correlate: Option<bool>,
    visible: Option<bool>,
    window: tauri::Window,
) -> Result<serde_json::Value, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let root = if correlate.unwrap_or(false) && full.unwrap_or(false) {
            let mut picker = window.dialog().file();
            if let Some(dir) = onboarding::software::suggest() {
                picker = picker.set_directory(dir);
            }
            let folder = picker
                .set_title("Choose the manufacturer application or its logs folder")
                .blocking_pick_folder()
                .ok_or("Log selection cancelled.")?;
            let path = folder.into_path().map_err(|_| "Choose a local folder.")?;
            if !path.is_absolute()
                || path.parent().is_none()
                || path.to_string_lossy().starts_with(r"\")
            {
                return Err("Choose a local application folder.".to_owned());
            }
            Some(path)
        } else {
            None
        };
        let observer = if visible.unwrap_or(false) && full.unwrap_or(false) {
            use std::io::{BufReader,BufRead};
            use std::process::{Command,Stdio};
            let file=window.dialog().file().add_filter("Running manufacturer application",&["exe"])
                .blocking_pick_file().ok_or("Application selection cancelled.")?
                .into_path().map_err(|_|"Choose a local application.")?;
            if !file.is_absolute() || file.to_string_lossy().starts_with('\\') || file.extension().is_none_or(|x| !x.eq_ignore_ascii_case("exe")) {
                return Err("Choose a local executable.".into());
            }
            let mut command=Command::new(std::env::current_exe().map_err(|_|"Missing application.")?.with_file_name("BeamBench-Visible.exe"));
            #[cfg(windows)] {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            let mut child=command.arg(file).arg(seconds.saturating_add(45).min(180).to_string())
                .stdout(Stdio::piped()).spawn().map_err(|_|"Visible settings helper unavailable.")?;
            let stdout=child.stdout.take().ok_or("No settings channel.")?;
            let w=window.clone();
            let reader=std::thread::spawn(move || {
                use tauri::Emitter;
                let mut mask=0u8;
                let mut events=Vec::new();
                for line in BufReader::new(stdout).lines().take(1600).map_while(Result::ok){
                    let parts:Vec<_>=line.split_whitespace().collect();
                    let [time,key,unit,value]=parts.as_slice() else{continue};
                    let (Ok(t),Ok(v))=(time.parse::<i64>(),value.parse::<f64>()) else{continue};
                    if !(0.0..=1e9).contains(&v){continue;}
                    let flag=match (*key,*unit){
                        ("power","%") if v<=100.0=>1,
                        ("frequency","Hz"|"kHz") if v>0.0=>2,
                        ("pulse","ns"|"µs")=>4,
                        _=>continue,
                    };
                    if mask&flag==0{mask|=flag;let _=w.emit("onboarding-visible",mask);}
                    events.push((t,serde_json::json!({"parameter":key,"unit":unit,"value":v})));
                }
                events
            });
            Some((child,reader))
        } else {None};
        let result = onboarding::passive::capture(
            &svc,
            vid,
            pid,
            seconds,
            full.unwrap_or(false),
            unknown.unwrap_or(false),
            |sent, received, bytes| {
                use tauri::Emitter;
                let _ = window.emit("onboarding-usb-progress", [sent, received, bytes]);
            },
        );
        let samples=observer.map(|(mut child,reader)|{
            let _=child.kill();let _=child.wait();
            reader.join().unwrap_or_default()
        });
        let mut data=result?;
        if let Some(folder) = root {
            onboarding::actions::annotate(&mut data, &folder);
        }
        if let (Some(samples),Some(origin),Some(end))=(samples,data["localOriginUs"].as_i64(),data["frames"].as_array().and_then(|a|a.last()).and_then(|f|f["us"].as_i64())) {
            let mut markers=data["markers"].as_array().cloned().unwrap_or_default();
            for (time,setting) in samples{
                let us=time.saturating_sub(origin);
                if (-500000..=end).contains(&us){
                    markers.push(serde_json::json!({"label":"visible","us":us,"precisionUs":350000,"setting":setting}));
                }
            }
            data["markers"]=serde_json::Value::Array(markers);
        }
        if let Some(obj) = data.as_object_mut() {
            obj.remove("localOriginUs");
        }
        Ok(data)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn onboarding_observe(
    svc: State<'_, Arc<ServiceContext>>,
    window: tauri::Window,
    mode: String,
    target: String,
    seconds: u64,
) -> Result<serde_json::Value, String> {
    use tauri::Emitter;
    beambench_api::commands::onboarding::onboarding_observe(
        svc.inner().clone(),
        move |seconds| {
            let _ = window.emit("onboarding-recorder-ready", seconds);
        },
        mode,
        target,
        seconds,
    )
    .await
}
