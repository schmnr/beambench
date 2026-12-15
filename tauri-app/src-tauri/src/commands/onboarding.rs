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
use tauri::State;

#[tauri::command]
pub async fn onboarding_capture_baseline(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<usize, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || onboarding::capture_baseline(&svc).map_err(Into::into))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn onboarding_capture_attached(
    blind: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub async fn onboarding_set_excluded_devices(
    svc: State<'_, Arc<ServiceContext>>,
    excluded_item_keys: Vec<String>,
) -> Result<OnboardingTriageResult, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::set_excluded_devices(&svc, excluded_item_keys).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn onboarding_create_draft_profile(
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub async fn onboarding_stage_dossier(
    svc: State<'_, Arc<ServiceContext>>,
    dossier: OnboardingDossierInput,
) -> Result<(), String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::stage_dossier(&svc, dossier).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// What galvo laser setup last read, so it can offer to send it.
#[tauri::command]
pub fn onboarding_galvo_setup(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Option<GalvoSetupRecord>, String> {
    onboarding::galvo_setup_record(&svc).map_err(Into::into)
}

/// Start a laser details report from galvo laser setup.
#[tauri::command]
pub async fn onboarding_stage_galvo_review(
    svc: State<'_, Arc<ServiceContext>>,
    dossier: OnboardingDossierInput,
) -> Result<(), String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::stage_galvo_review(&svc, dossier).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn onboarding_run_safe_probe(
    svc: State<'_, Arc<ServiceContext>>,
    port_name: String,
) -> Result<OnboardingTriageResult, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::run_safe_probe(&svc, &port_name).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn onboarding_remember_laser(
    svc: State<'_, Arc<ServiceContext>>,
    fingerprint: LaserFingerprint,
    dossier: OnboardingDossierInput,
    mark_report_sent: bool,
    recording_id: Option<String>,
) -> Result<RememberedLaser, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        let laser = onboarding::remember_laser(&svc, fingerprint, &dossier, mark_report_sent)
            .map_err(String::from)?;
        if mark_report_sent && let Some(id) = recording_id {
            return onboarding_progress::record_sent_sample(&laser.id, &id).map_err(Into::into);
        }
        Ok(laser)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn onboarding_news(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<LaserNews>, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding_progress::onboarding_news(&svc).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Look for a newer signed laser catalog and keep it for use.
#[tauri::command]
pub async fn laser_catalog_refresh(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<CatalogRefresh, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        laser_catalog::refresh_laser_catalog(&svc).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Machine presets published in the laser catalog in use.
#[tauri::command]
pub async fn laser_catalog_presets() -> Result<Vec<CatalogPreset>, String> {
    tokio::task::spawn_blocking(laser_catalog::catalog_presets)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn onboarding_dismiss_notice(
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub async fn onboarding_list_lasers(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<RememberedLaser>, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::list_remembered_lasers(&svc).map_err(Into::into)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn onboarding_forget_laser(
    svc: State<'_, Arc<ServiceContext>>,
    id: String,
) -> Result<(), String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || onboarding::forget_laser(&svc, &id).map_err(Into::into))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn onboarding_clear_session(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::clear_onboarding_session(&svc);
    })
    .await
    .map_err(|error| error.to_string())
}

/// Private Windows pilot. Only aggregate counts and mismatch offsets reach the UI.
#[tauri::command]
pub fn onboarding_has_pilot() -> bool {
    cfg!(windows)
        && std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("G3/idle/wizard.py").is_file()))
            .unwrap_or(false)
}

#[tauri::command]
pub async fn g3_capture(mode: String, confirmed: bool) -> Result<serde_json::Value, String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    if !matches!(
        mode.as_str(),
        "idle" | "wait" | "connect" | "review-wait" | "review-connect"
    ) || (mode == "wait" && !confirmed)
    {
        return Err("Select a check and confirm any slot replacement.".into());
    }
    tokio::task::spawn_blocking(move || {
        if ACTIVE.swap(true, Ordering::AcqRel) {
            return Err("A G3 check is already running.".into());
        }
        let result = run_g3_check(&mode);
        ACTIVE.store(false, Ordering::Release);
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

fn run_g3_check(mode: &str) -> Result<serde_json::Value, String> {
    let missing =
        || "Keep this Windows build beside the G3 folder and check Python and USBPcap.".to_owned();
    let exe = std::env::current_exe().map_err(|_| missing())?;
    let root = exe.parent().ok_or_else(missing)?;
    let python = std::path::PathBuf::from(std::env::var_os("USERPROFILE").ok_or_else(missing)?)
        .join(".cache/codex-runtimes/codex-primary-runtime/dependencies/python/python.exe");
    let script = root.join("G3/idle/wizard.py");
    if !script.is_file() {
        return Err(missing());
    }
    let mut command = std::process::Command::new(python);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let out = command
        .current_dir(root)
        .args(["-I", "-B"])
        .arg(script)
        .arg("--wizard")
        .arg(mode)
        .output()
        .map_err(|_| missing())?;
    if !out.status.success() {
        return Err("Check unavailable. Verify the local G3 folder, Python and USBPcap.".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "Invalid recorder summary.".to_owned())
}

#[tauri::command]
pub async fn onboarding_enable_discovery(
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub fn onboarding_finish_recording() -> bool {
    onboarding::passive::finish_recording()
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
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use tauri::Emitter;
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
        if active { let _=window.emit("onboarding-recorder-ready",seconds); }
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
