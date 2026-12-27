use super::super::Integrations;
use super::*;
use beambench_service::ops::app::{UpdateAppSettingsInput, update_app_settings};

// Match the stable feed configured in tauri.conf.json. Only read release
// metadata. Installation still belongs to the signed desktop updater.
async fn check() -> Result<Value, String> {
    let client = reqwest::Client::builder()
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
pub fn run(svc: &ServiceContext, services: &Integrations, r: Value) -> Result<Value, String> {
    let mut offer = services.session.update.lock().map_err(|e| e.to_string())?;
    match r["command"].as_str() {
        None => (),
        Some("check") => *offer = tokio::runtime::Handle::current().block_on(check())?,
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
        _ => return Err(
            "Use check, snooze or skip. The installer and update dialog require the desktop app."
                .into(),
        ),
    }
    let settings = svc.settings.lock().map_err(|e| e.to_string())?;
    Ok(
        json!({"status":if offer.is_null(){"idle"}else{"available"},"currentVersion":env!("CARGO_PKG_VERSION"),"availableUpdate":*offer,"dialogOpen":false,"snoozed_until":settings.update_snoozed_until,"skipped_version":settings.skipped_update_version,"blocker":"Install updates from the desktop app or replace the standalone CLI."}),
    )
}
