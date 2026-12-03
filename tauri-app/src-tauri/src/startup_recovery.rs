//! What happens when the window opens but its interface never loads.
//!
//! The update check normally runs inside the interface. A release whose
//! interface cannot load could therefore never be replaced by the release
//! that fixes it: the affected users would have to find and install that
//! release by hand. So when the interface fails to load, the update check
//! runs here instead and a native dialog offers the newer version.
//!
//! Nothing is installed unless the user chooses it. The download, its
//! signature check and the endpoint are the updater's own, unchanged. The
//! dialogs are English only: the translations live in the interface that did
//! not load.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use beambench_service::ServiceContext;
use tauri::Manager;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::commands;
use crate::state::FrontendReady;

/// Where to get Beam Bench by hand when it cannot update itself.
const DOWNLOAD_PAGE: &str = "https://beambench.com";
const DIALOG_TITLE: &str = "Beam Bench Could Not Start";
/// How long the update server gets to answer before the plain explanation
/// is shown instead.
const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// The parts of the app the recovery needs. The desktop provides the real
/// ones; tests provide stand-ins.
pub(crate) trait FailedStartHost {
    /// A newer version the updater found, ready to install.
    type Update: Send;

    /// Whether the interface finished loading after all.
    fn interface_loaded(&self) -> bool;

    /// Whether the user lets Beam Bench look for updates when it starts.
    fn update_checks_enabled(&self) -> bool;

    /// Why an update must not be installed from this window right now.
    fn install_blocker(&self) -> Option<String>;

    /// The newer version, if there is one, with its version number.
    fn check_for_update(
        &self,
    ) -> impl Future<Output = Result<Option<(String, Self::Update)>, String>> + Send;

    /// Tell the user the interface failed to load and that `version` may fix
    /// it. Resolves to `true` only when the user chooses to install.
    fn offer_update(&self, version: &str) -> impl Future<Output = bool> + Send;

    /// Download, verify and install the update.
    fn install(&self, update: Self::Update) -> impl Future<Output = Result<(), String>> + Send;

    /// Start the installed version in place of this one.
    fn restart(&self);

    /// Tell the user the interface failed to load and where the diagnostics
    /// are. `update_note` adds a paragraph about a newer version.
    fn explain_failed_start(&self, update_note: Option<String>);
}

/// Run once, some time after startup. Does nothing when the interface loaded.
pub(crate) async fn recover_failed_start<H: FailedStartHost + Sync>(host: &H) {
    if host.interface_loaded() {
        return;
    }
    tracing::error!("Frontend never signalled ready; the webview likely failed to boot");

    if !host.update_checks_enabled() {
        // The user asked not to be checked for. Say where a fix would be.
        host.explain_failed_start(Some(format!(
            "A newer version may fix this. Checking for updates at startup is turned off, \
             so Beam Bench did not look for one. The latest version is at {DOWNLOAD_PAGE}."
        )));
        return;
    }
    let found = match host.check_for_update().await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%error, "Update check after a failed start did not complete");
            None
        }
    };
    let Some((version, update)) = found else {
        host.explain_failed_start(None);
        return;
    };
    if let Some(reason) = host.install_blocker() {
        host.explain_failed_start(Some(not_installable_note(&version, &reason)));
        return;
    }
    if !host.offer_update(&version).await {
        host.explain_failed_start(None);
        return;
    }
    // The offer can sit on screen for a long time, so ask again.
    if let Some(reason) = host.install_blocker() {
        host.explain_failed_start(Some(not_installable_note(&version, &reason)));
        return;
    }
    match host.install(update).await {
        Ok(()) => host.restart(),
        Err(error) => host.explain_failed_start(Some(format!(
            "Beam Bench {version} is available and may fix this, but it could not be \
             installed: {error}\nYou can download it from {DOWNLOAD_PAGE}."
        ))),
    }
}

fn not_installable_note(version: &str, reason: &str) -> String {
    format!(
        "Beam Bench {version} is available and may fix this, but it cannot be installed \
         from this window right now. {reason}\nYou can download it from {DOWNLOAD_PAGE}."
    )
}

/// Why the service's current state rules out replacing the app. The
/// interface did not load, but the local API can still have opened a project
/// or connected a laser.
pub(crate) fn service_install_blocker(ctx: &ServiceContext) -> Option<String> {
    // A lock that is busy means something is using the machine or the project.
    let Ok(session) = ctx.session.try_lock() else {
        return Some("The laser is in use.".to_owned());
    };
    if session.is_some() {
        return Some("A laser is connected. Disconnect it first.".to_owned());
    }
    drop(session);
    let Ok(project) = ctx.project.try_lock() else {
        return Some("The open project is in use.".to_owned());
    };
    if project.as_ref().is_some_and(|project| project.dirty) {
        return Some("The open project has unsaved changes. Save it first.".to_owned());
    }
    None
}

/// The desktop app, as the recovery sees it.
pub(crate) struct DesktopHost {
    handle: tauri::AppHandle,
    diagnostics_path: Option<PathBuf>,
}

impl DesktopHost {
    pub(crate) fn new(handle: tauri::AppHandle, diagnostics_path: Option<PathBuf>) -> Self {
        Self {
            handle,
            diagnostics_path,
        }
    }

    fn service(&self) -> Arc<ServiceContext> {
        self.handle.state::<Arc<ServiceContext>>().inner().clone()
    }
}

/// A coded message without its leading `[code]`, for a native dialog.
fn without_code(message: &str) -> String {
    match message.split_once("] ") {
        Some((code, rest)) if code.starts_with('[') => rest.to_owned(),
        _ => message.to_owned(),
    }
}

impl FailedStartHost for DesktopHost {
    type Update = tauri_plugin_updater::Update;

    fn interface_loaded(&self) -> bool {
        self.handle
            .state::<FrontendReady>()
            .0
            .load(Ordering::Acquire)
    }

    fn update_checks_enabled(&self) -> bool {
        // A development build must never replace itself with a release.
        !cfg!(debug_assertions)
            && self
                .service()
                .settings
                .lock()
                .is_ok_and(|settings| settings.check_for_updates_on_startup)
    }

    fn install_blocker(&self) -> Option<String> {
        if let Err(reason) = commands::desktop_instance::check_instance_update(self.handle.state())
        {
            return Some(without_code(&reason));
        }
        match commands::app::get_update_environment_blocker() {
            Ok(Some(blocker)) if blocker == "not_in_applications" => {
                return Some(
                    "Beam Bench is not running from the Applications folder. Move it there first."
                        .to_owned(),
                );
            }
            Ok(Some(_)) => {
                return Some(
                    "Beam Bench is installed on a different disk than the system's temporary \
                     folder, so it cannot replace itself."
                        .to_owned(),
                );
            }
            // Never rule out an update because the probe itself failed.
            Ok(None) | Err(_) => {}
        }
        service_install_blocker(&self.service())
    }

    async fn check_for_update(&self) -> Result<Option<(String, Self::Update)>, String> {
        use tauri_plugin_updater::UpdaterExt;
        let updater = self.handle.updater().map_err(|e| e.to_string())?;
        // The user is looking at a dark window. Do not keep them waiting on
        // a server that does not answer.
        let found = tokio::time::timeout(UPDATE_CHECK_TIMEOUT, updater.check())
            .await
            .map_err(|_| "the update server did not answer in time".to_owned())?
            .map_err(|e| e.to_string())?;
        Ok(found.map(|update| (update.version.clone(), update)))
    }

    async fn offer_update(&self, version: &str) -> bool {
        let (answered, answer) = tokio::sync::oneshot::channel();
        self.handle
            .dialog()
            .message(format!(
                "Beam Bench opened, but its interface failed to load.\n\n\
                 Beam Bench {version} is available and may fix this. Install it now?\n\n\
                 The download can take a few minutes. Beam Bench restarts when it is done."
            ))
            .title(DIALOG_TITLE)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Install Update".to_owned(),
                "Not Now".to_owned(),
            ))
            .show(move |install| {
                let _ = answered.send(install);
            });
        // A dialog that goes away without an answer installs nothing.
        answer.await.unwrap_or(false)
    }

    async fn install(&self, update: Self::Update) -> Result<(), String> {
        // Keep other windows from starting while the app is replaced.
        commands::desktop_instance::begin_instance_update(self.handle.state())
            .map_err(|reason| without_code(&reason))?;
        let result = update
            .download_and_install(|_, _| {}, || {})
            .await
            .map_err(|e| e.to_string());
        if result.is_err() {
            let _ = commands::desktop_instance::end_instance_update(self.handle.state());
        }
        result
    }

    fn restart(&self) {
        // The same restart the interface's own update flow ends with.
        self.handle.request_restart();
    }

    fn explain_failed_start(&self, update_note: Option<String>) {
        let update_note = update_note
            .map(|note| format!("{note}\n\n"))
            .unwrap_or_default();
        let diagnostics_note = self
            .diagnostics_path
            .as_ref()
            .map(|path| {
                format!(
                    "Startup diagnostics were saved to:\n{}\n\n\
                     Please attach that file to the bug report or Facebook post.",
                    path.display()
                )
            })
            .unwrap_or_else(|| {
                "Please send the terminal output from launching Beam Bench in the \
                 Beam Bench Facebook group: facebook.com/groups/beambench"
                    .to_owned()
            });
        let dialog = self
            .handle
            .dialog()
            .message(format!(
                "Beam Bench opened, but its interface failed to load.\n\n\
                 This usually means the operating system or graphics stack could \
                 not start the embedded webview. On Linux, this can be caused by \
                 WebKitGTK, Wayland, EGL, or AppImage library compatibility.\n\n\
                 {update_note}{diagnostics_note}",
            ))
            .title(DIALOG_TITLE)
            .kind(MessageDialogKind::Warning);
        if let Some(path) = self.diagnostics_path.clone() {
            use tauri_plugin_opener::OpenerExt;
            let reveal_handle = self.handle.clone();
            dialog
                .buttons(MessageDialogButtons::OkCancelCustom(
                    "Open Diagnostics Folder".to_owned(),
                    "Close".to_owned(),
                ))
                .show(move |open| {
                    if open {
                        let _ = reveal_handle.opener().reveal_item_in_dir(path);
                    }
                });
        } else {
            dialog.show(|_| {});
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A stand-in for the desktop that records what the recovery did.
    struct FakeHost {
        interface_loaded: bool,
        update_checks_enabled: bool,
        /// Blockers reported on successive calls. The last one repeats.
        blockers: Mutex<Vec<Option<String>>>,
        update: Result<Option<String>, String>,
        user_installs: bool,
        install_result: Result<(), String>,
        did: Mutex<Vec<String>>,
    }

    impl FakeHost {
        /// The interface failed to load, 9.9.9 is available, nothing blocks
        /// installing it, and the user chooses to install.
        fn with_update() -> Self {
            Self {
                interface_loaded: false,
                update_checks_enabled: true,
                blockers: Mutex::new(vec![None]),
                update: Ok(Some("9.9.9".to_owned())),
                user_installs: true,
                install_result: Ok(()),
                did: Mutex::new(Vec::new()),
            }
        }

        fn run(self) -> Vec<String> {
            tauri::async_runtime::block_on(recover_failed_start(&self));
            self.did.into_inner().unwrap()
        }

        fn record(&self, what: impl Into<String>) {
            self.did.lock().unwrap().push(what.into());
        }
    }

    impl FailedStartHost for FakeHost {
        type Update = String;

        fn interface_loaded(&self) -> bool {
            self.interface_loaded
        }

        fn update_checks_enabled(&self) -> bool {
            self.update_checks_enabled
        }

        fn install_blocker(&self) -> Option<String> {
            let mut blockers = self.blockers.lock().unwrap();
            if blockers.len() > 1 {
                blockers.remove(0)
            } else {
                blockers[0].clone()
            }
        }

        async fn check_for_update(&self) -> Result<Option<(String, String)>, String> {
            self.record("check");
            self.update
                .clone()
                .map(|found| found.map(|version| (version.clone(), version)))
        }

        async fn offer_update(&self, version: &str) -> bool {
            self.record(format!("offer {version}"));
            self.user_installs
        }

        async fn install(&self, update: String) -> Result<(), String> {
            self.record(format!("install {update}"));
            self.install_result.clone()
        }

        fn restart(&self) {
            self.record("restart");
        }

        fn explain_failed_start(&self, update_note: Option<String>) {
            self.record(match update_note {
                Some(note) => format!("explain: {note}"),
                None => "explain".to_owned(),
            });
        }
    }

    #[test]
    fn an_interface_that_loaded_is_left_alone() {
        let did = FakeHost {
            interface_loaded: true,
            ..FakeHost::with_update()
        }
        .run();

        assert!(did.is_empty(), "{did:?}");
    }

    #[test]
    fn a_failed_start_offers_the_newer_version_and_restarts_into_it() {
        let did = FakeHost::with_update().run();

        assert_eq!(did, ["check", "offer 9.9.9", "install 9.9.9", "restart"]);
    }

    #[test]
    fn nothing_is_installed_unless_the_user_chooses_it() {
        let did = FakeHost {
            user_installs: false,
            ..FakeHost::with_update()
        }
        .run();

        assert_eq!(did, ["check", "offer 9.9.9", "explain"]);
    }

    #[test]
    fn without_a_newer_version_the_failed_start_is_explained_as_before() {
        for update in [
            Ok(None),
            Err("the update server could not be reached".to_owned()),
        ] {
            let did = FakeHost {
                update,
                ..FakeHost::with_update()
            }
            .run();

            assert_eq!(did, ["check", "explain"]);
        }
    }

    #[test]
    fn a_user_who_turned_off_update_checks_is_not_checked_for() {
        let did = FakeHost {
            update_checks_enabled: false,
            ..FakeHost::with_update()
        }
        .run();

        // No check, no offer. The explanation says where a newer version is.
        assert_eq!(did.len(), 1, "{did:?}");
        assert!(did[0].starts_with("explain: "), "{did:?}");
        assert!(did[0].contains("https://beambench.com"), "{did:?}");
    }

    #[test]
    fn an_update_that_cannot_be_installed_here_is_mentioned_and_not_offered() {
        let did = FakeHost {
            blockers: Mutex::new(vec![Some("A laser is connected.".to_owned())]),
            ..FakeHost::with_update()
        }
        .run();

        assert_eq!(did.len(), 2, "{did:?}");
        assert_eq!(did[0], "check");
        let note = &did[1];
        assert!(note.starts_with("explain: "), "{note}");
        // The user learns the version, why it was not offered, and where to get it.
        for expected in ["9.9.9", "A laser is connected.", "https://beambench.com"] {
            assert!(note.contains(expected), "{note}");
        }
    }

    #[test]
    fn the_blocker_is_asked_again_after_the_user_answers() {
        // The offer can sit on screen for a long time. A laser connected
        // through the local API in the meantime must stop the install.
        let did = FakeHost {
            blockers: Mutex::new(vec![None, Some("A laser is connected.".to_owned())]),
            ..FakeHost::with_update()
        }
        .run();

        assert_eq!(did.len(), 3, "{did:?}");
        assert_eq!(did[..2], ["check", "offer 9.9.9"]);
        assert!(did[2].contains("A laser is connected."), "{did:?}");
    }

    #[test]
    fn a_failed_install_is_reported_and_nothing_restarts() {
        let did = FakeHost {
            install_result: Err("the signature did not match".to_owned()),
            ..FakeHost::with_update()
        }
        .run();

        assert_eq!(did.len(), 4, "{did:?}");
        assert_eq!(did[..3], ["check", "offer 9.9.9", "install 9.9.9"]);
        let note = &did[3];
        for expected in [
            "9.9.9",
            "the signature did not match",
            "https://beambench.com",
        ] {
            assert!(note.contains(expected), "{note}");
        }
    }

    #[test]
    fn unsaved_work_opened_through_the_local_api_rules_out_replacing_the_app() {
        let ctx = ServiceContext::new();
        assert_eq!(service_install_blocker(&ctx), None);

        let mut project = beambench_core::Project::new("Open through the API");
        project.dirty = true;
        *ctx.project.lock().unwrap() = Some(project);
        let reason = service_install_blocker(&ctx).expect("unsaved work must block");
        assert!(reason.contains("unsaved changes"), "{reason}");

        ctx.project.lock().unwrap().as_mut().unwrap().dirty = false;
        assert_eq!(service_install_blocker(&ctx), None);
    }

    #[test]
    fn a_machine_or_project_in_use_rules_out_replacing_the_app() {
        let ctx = ServiceContext::new();
        {
            let _session_in_use = ctx.session.lock().unwrap();
            assert!(service_install_blocker(&ctx).is_some());
        }
        {
            let _project_in_use = ctx.project.lock().unwrap();
            assert!(service_install_blocker(&ctx).is_some());
        }
        assert_eq!(service_install_blocker(&ctx), None);
    }

    #[test]
    fn coded_refusals_lose_their_code_in_a_native_dialog() {
        assert_eq!(
            without_code("[update_close_other_windows] Close the other Beam Bench windows."),
            "Close the other Beam Bench windows."
        );
        assert_eq!(without_code("No code here."), "No code here.");
    }
}
