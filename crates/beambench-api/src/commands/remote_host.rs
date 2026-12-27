//! Native-only remote credentials and transport. No bearer token is returned to
//! the webview, put in a URL, or sent through redirects / ambient HTTP proxies.
use super::connected_library::{Vault, install_credential_store};
use base64::{Engine, engine::general_purpose::STANDARD};
use beambench_service::{ServiceContext, ops::planning::SessionJobOptions};
use reqwest::{Client, Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use tokio::sync::Mutex;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Deserialize, Serialize)]
struct Saved {
    url: String,
    token: String,
    client_id: String,
}
impl Drop for Saved {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}
#[derive(Default)]
pub struct RemoteHost {
    saved: Mutex<Option<Saved>>,
    vault: OnceLock<Vault>,
}
impl RemoteHost {
    fn vault(&self) -> &Vault {
        self.vault.get_or_init(|| {
            Vault::with_provider(
                install_credential_store,
                "com.beambench.remote-host",
                "host",
            )
        })
    }
    async fn connection(&self) -> Result<Saved, String> {
        let mut saved = self.saved.lock().await;
        if saved.is_none()
            && let Some(value) = self.vault().call(None, true).await.map_err(|_| {
                "Unlock the OS credential store to load this remote host".to_string()
            })?
        {
            let value: Saved = serde_json::from_str(&value)
                .map_err(|_| "Saved remote host is invalid. Configure it again.".to_string())?;
            validate_url(&value.url)?;
            *saved = Some(value);
        }
        saved
            .clone()
            .ok_or_else(|| "Configure a remote host first".into())
    }
}
fn validate_url(raw: &str) -> Result<String, String> {
    let url = Url::parse(raw.trim())
        .map_err(|_| "Enter an http:// or https:// host address".to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("Use a host address with no credentials, path, query or fragment".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}
fn transport() -> Result<Client, String> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| "Cannot create remote connection".into())
}
async fn request(
    saved: &Saved,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let mut request = transport()?
        .request(method, format!("{}{path}", saved.url))
        .bearer_auth(&saved.token)
        .header("x-beambench-client", &saved.client_id);
    if path == "/api/v1/remote/status" {
        request = request.timeout(Duration::from_secs(4));
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let mut response = request.send().await.map_err(|_| "Remote host unreachable. Its job may still be running. Reconnect to read its state; use the physical stop if needed.".to_string())?;
    let status = response.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Remote response interrupted. Reconnect to read the host state.".to_string())?
    {
        if bytes.len() + chunk.len() > 128 * 1024 * 1024 {
            return Err("Remote response exceeds 128 MiB".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(match status.as_u16() {
            428 if value["missing"].as_array().is_some_and(|m| m.iter().any(|v| v == "confirm_destructive")) => "The receiving host has unsaved edits. Save them first or use --confirm-destructive to discard them.".into(),
            403 if value["error_code"]=="PERMISSION_DENIED" || value["error"]["code"]=="PERMISSION_DENIED" => value["message"].as_str().or_else(||value["error"]["message"].as_str()).unwrap_or("The receiving host blocks this operation. Check Agent access there.").to_owned(),
            401 | 403 => "Remote authentication failed. Check the host token and address.".into(),
            _ => value["error"]["message"]
                .as_str()
                .or(value["message"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Remote host returned HTTP {status}")),
        });
    }
    Ok(value)
}
/// Return the saved remote host URL and configured flag without exposing the stored bearer token.
pub async fn remote_host_settings(remote: &RemoteHost) -> Result<Value, String> {
    match remote.connection().await {
        Ok(saved) => Ok(json!({"url":saved.url,"configured":true})),
        Err(e) if e == "Configure a remote host first" => Ok(json!({"url":"","configured":false})),
        Err(e) => Err(e),
    }
}
/// Verify a remote host URL and token. Set remember=false to use memory only without an OS keyring.
pub async fn remote_host_configure(
    remote: &RemoteHost,
    url: String,
    token: String,
    remember: Option<bool>,
) -> Result<Value, String> {
    let token = Zeroizing::new(token);
    let url = validate_url(&url)?;
    if token.len() < 32
        || !token.is_ascii()
        || token
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return Err("Use a host token with at least 32 ASCII characters and no whitespace".into());
    }
    let remember = remember.unwrap_or(true);
    let previous = if remember {
        remote.connection().await.ok()
    } else {
        remote.saved.lock().await.clone()
    };
    let client_id = previous
        .as_ref()
        .filter(|p| p.url == url)
        .map(|p| p.client_id.clone())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let saved = Saved {
        url,
        token: token.to_string(),
        client_id,
    };
    let status = request(&saved, Method::GET, "/api/v1/remote/status", None).await?;
    if status["protocol_version"] != 1 {
        return Err(
            "Update Beam Bench on the remote host to use remote desktop connections".into(),
        );
    }
    // Verify the destination before persisting a credential. Never return its token.
    if remember {
        remote
            .vault()
            .call(
                Some(Zeroizing::new(
                    serde_json::to_string(&saved).map_err(|e| e.to_string())?,
                )),
                false,
            )
            .await
            .map_err(|_| "Unlock the OS credential store to save this remote host".to_string())?;
    }
    let result = json!({"url":saved.url,"configured":true,"remember":remember});
    *remote.saved.lock().await = Some(saved);
    Ok(result)
}
pub async fn remote_host_request(
    remote: &RemoteHost,
    path: String,
    body: Option<Value>,
) -> Result<Value, String> {
    let method = match path.as_str() {
        "/api/v1/remote/status" | "/api/v1/remote/review" | "/api/v1/machine/ports" => Method::GET,
        "/api/v1/remote/claim"
        | "/api/v1/remote/release"
        | "/api/v1/remote/start"
        | "/api/v1/remote/frame"
        | "/api/v1/remote/connect"
        | "/api/v1/remote/origin"
        | "/api/v1/machine/home"
        | "/api/v1/machine/unlock"
        | "/api/v1/machine/emergency-stop"
        | "/api/v1/jobs/pause"
        | "/api/v1/jobs/resume"
        | "/api/v1/jobs/cancel" => Method::POST,
        _ => return Err("Unsupported remote operation".into()),
    };
    let saved = remote.connection().await?;
    request(&saved, method, &path, body).await
}
/// Transfer the current project. Use --confirm-destructive to discard unsaved edits on the receiving host.
pub async fn remote_host_prepare(
    discard: super::Destructive,
    remote: &RemoteHost,
    ctx: Arc<ServiceContext>,
    profile_id: String,
    options: SessionJobOptions,
) -> Result<Value, String> {
    let saved = remote.connection().await?;

    let archive = tokio::task::spawn_blocking(move || {
        let document = ctx
            .project
            .lock()
            .map_err(|_| "Cannot read local project")?
            .clone()
            .ok_or("Open a local project first")?;
        let bytes =
            beambench_project::save_project_to_bytes(&document).map_err(|e| e.to_string())?;
        if bytes.len() > crate::routes::remote::MAX_ARCHIVE_BYTES {
            return Err("Remote project exceeds 64 MiB".into());
        }
        Ok::<_, String>(STANDARD.encode(bytes))
    })
    .await
    .map_err(|_| "Cannot prepare local project".to_string())??;
    request(
        &saved,
        Method::POST,
        "/api/v1/remote/prepare",
        Some(json!({"confirm_destructive":discard.0,"archive_base64":archive,"profile_id":profile_id,"options":options})),
    )
    .await
}
/// Return remote host ownership, machine state, job progress, transfer status and redacted profiles.
pub async fn remote_status(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/remote/status".into(), None).await
}
/// Return the prepared remote job preview, workspace and refreshed preflight check from the remote host.
pub async fn remote_review(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/remote/review".into(), None).await
}
/// Claim exclusive control of the configured remote host, failing if another client or local job is active.
pub async fn remote_claim(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/remote/claim".into(), None).await
}
/// Release remote control ownership on the configured host when idle and clear any prepared transfer.
pub async fn remote_release(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/remote/release".into(), None).await
}
/// Connect the saved host. Pass --confirm-motion to allow Home on connect.
pub async fn remote_connect(
    remote: &RemoteHost,
    port: String,
    baud_rate: u32,
    profile_id: uuid::Uuid,
    motion: super::Motion,
    skip_home: super::SkipHome,
) -> Result<Value, String> {
    let mut result = remote_host_request(
        remote,
        "/api/v1/remote/connect".into(),
        Some(json!({
            "port":port, "baud_rate":baud_rate, "profile_id":profile_id, "confirm_motion":motion.0, "skip_home":skip_home.0
        })),
    )
    .await?;
    if result["home_on_connect_skipped"] == true {
        result["message"]="Connected. Automatic homing was skipped. To home separately when ready, run beambench-cli actions run remote_home --confirm-external --confirm-motion".into();
    }
    Ok(result)
}
/// Read the live work position from the remote host controller when no host job is running.
pub async fn remote_origin(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/remote/origin".into(), None).await
}
/// Consume a prepared transfer_id and start the laser job on the remote host once.
pub async fn remote_start(
    remote: &RemoteHost,
    transfer_id: uuid::Uuid,
    advisories: super::Advisories,
    motion: super::Motion,
    laser: super::Laser,
) -> Result<Value, String> {
    remote_host_request(remote,"/api/v1/remote/start".into(),Some(json!({"transfer_id":transfer_id,"confirm_motion":motion.0,"confirm_laser_on":laser.0,"confirm_advisories":advisories.0}))).await
}
/// Run one laser-off frame on the remote host for a prepared transfer_id without consuming it.
pub async fn remote_frame(
    remote: &RemoteHost,
    motion: super::Motion,
    transfer_id: uuid::Uuid,
) -> Result<Value, String> {
    remote_host_request(
        remote,
        "/api/v1/remote/frame".into(),
        Some(json!({"transfer_id":transfer_id,"confirm_motion":motion.0})),
    )
    .await
}
/// List available serial ports detected on the configured remote host.
pub async fn remote_ports(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/machine/ports".into(), None).await
}
/// Home the connected machine on the configured remote host.
pub async fn remote_home(remote: &RemoteHost, motion: super::Motion) -> Result<Value, String> {
    remote_host_request(
        remote,
        "/api/v1/machine/home".into(),
        Some(json!({"confirm_motion":motion.0})),
    )
    .await
}
/// Clear an alarm lock on the connected machine on the configured remote host.
pub async fn remote_unlock(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/machine/unlock".into(), None).await
}
/// Send an immediate emergency stop to the configured remote host, bypassing ownership locks.
pub async fn remote_emergency_stop(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/machine/emergency-stop".into(), None).await
}
/// Pause the active job on the configured remote host.
pub async fn remote_pause(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/jobs/pause".into(), None).await
}
/// Resume a paused job on the configured remote host.
pub async fn remote_resume(
    remote: &RemoteHost,
    motion: super::Motion,
    laser: super::Laser,
) -> Result<Value, String> {
    remote_host_request(
        remote,
        "/api/v1/jobs/resume".into(),
        Some(json!({"confirm_motion":motion.0,"confirm_laser_on":laser.0})),
    )
    .await
}
/// Cancel the active job on the configured remote host.
pub async fn remote_cancel(remote: &RemoteHost) -> Result<Value, String> {
    remote_host_request(remote, "/api/v1/jobs/cancel".into(), None).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_cannot_hide_credentials_or_change_request_paths() {
        assert_eq!(
            validate_url(" http://laser.local:5900/ ").unwrap(),
            "http://laser.local:5900"
        );
        for url in [
            "file:///etc/passwd",
            "http://user:secret@laser/",
            "http://laser/api",
            "http://laser/?token=abc",
            "http://laser/#token",
            "https://laser@evil/",
        ] {
            assert!(validate_url(url).is_err(), "{url}");
        }
    }
}
