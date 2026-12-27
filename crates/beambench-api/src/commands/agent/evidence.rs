//! Use the same offline calculations as the desktop without a WebView.
//! Only these four tasks need Node. The host owns the executable and all
//! module sources. No script, module name or command argument comes from API input.
use serde_json::Value;
use std::{env, path::PathBuf, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, sync::Semaphore, time::timeout};

const NEED_NODE: &str = "This calculation needs Node.js 22.15 or newer on the lightweight host. Put node on the host PATH, set BEAMBENCH_NODE to its absolute path, or use host serve --workspace.";
static WORKERS: Semaphore = Semaphore::const_new(2);

fn executable() -> Option<PathBuf> {
    if let Some(path) = env::var_os("BEAMBENCH_NODE") {
        let path = PathBuf::from(path);
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    env::split_paths(&env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

// Include only the closed set of calculation modules. Adding a dependency to
// one of these modules requires adding its name here too.
fn sources() -> std::collections::BTreeMap<&'static str, &'static str> {
    macro_rules! modules {
        ($($name:ident),+ $(,)?) => {
            std::collections::BTreeMap::from([
                $((
                    concat!("./", stringify!($name)),
                    include_str!(concat!(
                        env!("CARGO_MANIFEST_DIR"), "/../../tauri-app/src/services/",
                        stringify!($name), ".ts"
                    )),
                )),+
            ])
        };
    }
    modules!(
        laserEvidence,
        laserEvidenceAnalysis,
        laserEvidenceArchive,
        laserEvidenceCorrelation,
        laserEvidenceDashboard,
        laserEvidenceDiscovery,
        laserEvidenceEmission,
        laserEvidenceFormats,
        laserEvidenceFrames,
        laserEvidenceGuide,
        laserEvidenceMetrics,
        laserEvidenceOffline,
        laserEvidenceProtocol,
        laserEvidenceReview,
        laserEvidenceSessions,
        laserEvidenceState,
        laserEvidenceSweep,
        laserEvidenceTools,
        laserEvidenceTrials,
    )
}

pub(super) async fn calculate(task: &str, input: Value) -> Result<Value, String> {
    #[derive(serde::Serialize)]
    struct Request<'a> {
        task: &'a str,
        input: Value,
        sources: std::collections::BTreeMap<&'static str, &'static str>,
    }
    let _permit = WORKERS.acquire().await.map_err(|e| e.to_string())?;
    let request = serde_json::to_vec(&Request {
        task,
        input,
        sources: sources(),
    })
    .map_err(|e| e.to_string())?;
    let mut cmd = Command::new(executable().ok_or(NEED_NODE)?);
    // No NODE_OPTIONS, API token, credentials, user files or inherited
    // environment. All data travels through private pipes.
    cmd.env_clear()
        .args([
            "--permission",
            "--no-warnings",
            "--disable-proto=throw",
            "--disallow-code-generation-from-strings",
            "--max-old-space-size=384",
            "--input-type=module",
            "--eval",
            include_str!("evidence.mjs"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000);
        if let Some(root) = env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
    }
    let mut worker = cmd.spawn().map_err(|_| NEED_NODE)?;
    let mut stdin = worker.stdin.take().ok_or("No evidence worker input.")?;
    let output = timeout(Duration::from_secs(30), async move {
        stdin.write_all(&request).await?;
        drop(stdin);
        worker.wait_with_output().await
    })
    .await
    .map_err(|_| "Evidence calculation timed out.")?
    .map_err(|_| NEED_NODE)?;
    if !output.status.success() {
        return Err(format!("Evidence worker failed. {NEED_NODE}"));
    }
    let mut reply: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| "Invalid response from evidence worker.")?;
    if let Some(error) = reply["error"].as_str() {
        return Err(format!("Invalid diagnostic input ({error})."));
    }
    reply
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| "Missing evidence result.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn offline_calculations_share_the_desktop_implementation() {
        // Rust-only builders can have no Node or an older system Node.
        let Some(node) = executable() else { return };
        if !Command::new(node)
            .env_clear()
            .args([
                "--permission",
                "--eval",
                "process.exit(typeof require('node:module').registerHooks === 'function' ? 0 : 1)",
            ])
            .status()
            .await
            .is_ok_and(|s| s.success())
        {
            return;
        }
        let trace = calculate(
            "recording",
            json!({"filename":"log.csv","base64":"MSBUWCAwMAoyIFJYIGZm"}),
        )
        .await
        .unwrap();
        assert_eq!(trace["frames"][1]["hex"], "ff");
        let matches = calculate("correlate", json!({"trace":trace}))
            .await
            .unwrap();
        assert_eq!(matches["causalMeaningVerified"], false);
        let bundle = calculate(
            "bundle",
            json!({"evidence":{},"dossier":{
                "brand_and_model":"Test","motion_kind":"unknown","peripherals":{},
                "laser_sources":"","notes":"omit-this-private-note","willing_to_test":false
            }}),
        )
        .await
        .unwrap();
        assert_eq!(bundle["schema"], "beam-bench-transfers-v1");
        assert_eq!(bundle["model"], "Test");
        assert!(!bundle.to_string().contains("omit-this-private-note"));
        let file = json!({"filename":"a.svg","base64":"AQID","kind":"project"});
        let packed = calculate("archive", json!({"files":[file,file]}))
            .await
            .unwrap();
        assert_eq!(packed.as_array().unwrap().len(), 1);
        assert_eq!(packed[0]["bytes"], 3);
        let invalid = calculate("archive", json!({"files":[{"kind":"other"}]}))
            .await
            .unwrap_err();
        assert!(invalid.contains("Invalid archive type"));
    }
}
