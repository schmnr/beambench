use super::super::Integrations;
use super::*;
use beambench_service::ops::app::{UpdateAppSettingsInput, update_app_settings};

// The stable feed supplies a version. The installer chooses its own fixed release URL.
async fn check() -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let info = client
        .get("https://updates.beambench.com/stable/latest.json")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json::<Value>()
        .await
        .map_err(|e| e.to_string())?;
    let parse =
        |s: &str| semver::Version::parse(s.trim_start_matches('v')).map_err(|e| e.to_string());
    let version = info["version"]
        .as_str()
        .ok_or("No version in update feed")?;
    if parse(version)? > parse(env!("CARGO_PKG_VERSION"))? {
        return Ok(json!({"version":version,"body":info["notes"],"date":info["pub_date"]}));
    }
    Ok(Value::Null)
}
fn install_blocker() -> Option<&'static str> {
    // The installed Windows discovery helper pins the bundled CLI digest.
    // Only the desktop installer can replace the two matching files together.
    if cfg!(windows)
        && std::env::current_exe().ok().is_some_and(|exe| {
            exe.with_file_name("BeamBench-Discovery-Setup.exe")
                .is_file()
        })
    {
        Some(
            "Update Beam Bench through the desktop app or Windows installer to update its bundled CLI and discovery helper together.",
        )
    } else {
        None
    }
}

pub fn run(svc: &ServiceContext, services: &Integrations, r: Value) -> Result<Value, String> {
    let mut offer = match services.session.update.try_lock() {
        Ok(offer) => offer,
        Err(std::sync::TryLockError::WouldBlock) if r["command"].is_null() => {
            return Ok(json!({"status":"downloading","currentVersion":env!("CARGO_PKG_VERSION")}));
        }
        Err(_) => return Err("An update operation is already in progress".into()),
    };
    let blocker = install_blocker();
    match r["command"].as_str() {
        None => (),
        Some("check") => *offer = tokio::runtime::Handle::current().block_on(check())?,
        Some("install") => {
            if let Some(reason) = blocker {
                return Err(reason.into());
            }
            let version = offer["version"]
                .as_str()
                .ok_or("Check for an available update first")?;
            services
                .installer
                .as_ref()
                .ok_or("This host has no standalone installer")?(version)?;
            return Ok(json!({"status":"restarting","version":version}));
        }
        Some(cmd @ ("snooze" | "skip")) => {
            let version = offer["version"]
                .as_str()
                .ok_or("Check for an available update first")?;
            update_app_settings(
                svc,
                UpdateAppSettingsInput {
                    update_snoozed_until: Some(if cmd == "snooze" {
                        (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339()
                    } else {
                        String::new()
                    }),
                    skipped_update_version: Some(if cmd == "skip" {
                        version.into()
                    } else {
                        String::new()
                    }),
                    ..Default::default()
                },
            )?;
        }
        _ => return Err("Use check, snooze, skip or install.".into()),
    }
    let settings = svc.settings.lock().map_err(|e| e.to_string())?;
    Ok(
        json!({"status":if offer.is_null(){"idle"}else{"available"},"currentVersion":env!("CARGO_PKG_VERSION"),"availableUpdate":*offer,"dialogOpen":false,"snoozed_until":settings.update_snoozed_until,"skipped_version":settings.skipped_update_version,"canInstall":services.installer.is_some() && blocker.is_none(),"blocker":blocker}),
    )
}
