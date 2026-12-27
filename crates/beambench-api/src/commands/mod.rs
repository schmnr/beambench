//! Shared command implementations for the desktop and background host.
pub mod agent;
pub mod app;
pub mod backups;
pub mod measure;
pub mod production;
#[cfg(all(debug_assertions, feature = "test-center"))]
pub mod test_center;
pub type Workspace =
    std::sync::Arc<dyn Fn(serde_json::Value) -> Result<serde_json::Value, String> + Send + Sync>;
pub mod camera;
pub mod export;
pub mod feedback;
pub mod galvo_config;
pub mod galvo_field_cal;
pub mod import;
pub mod machine;
pub mod onboarding;
pub mod payload;
pub mod persistence;
pub mod pin_point;
pub mod planner;
pub mod print_and_cut;
pub mod ruida_files;

pub mod connected_library;
pub mod remote_host;

/// Signed-in services belong to the host and are shared with its UI.
#[derive(Default)]
pub struct Integrations {
    pub installer: Option<Installer>,
    pub session: std::sync::Arc<agent::Session>,
    pub open: Option<Open>,
    pub focus: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
    pub workspace: Option<Workspace>,
    pub production: std::sync::Arc<production::Production>,
    pub library: connected_library::ConnectedLibrary,
    pub remote: remote_host::RemoteHost,
    pub alive: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
}
pub type Replace = Box<dyn FnOnce(u16, bool) -> Result<(), String> + Send>;
pub type Prepare = std::sync::Arc<dyn Fn(&str) -> Result<Replace, String> + Send + Sync>;
pub type Installer = std::sync::Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;
pub struct Destructive(pub bool);
pub struct RestorePolicy(pub beambench_service::ops::project::DiscardChanges);
pub struct Advisories(pub bool);
pub struct Motion(pub bool);
pub struct Laser(pub bool);
pub struct SkipHome(pub bool);

pub type Open = std::sync::Arc<dyn Fn(&str, bool) -> Result<(), String> + Send + Sync>;
impl Integrations {
    pub fn open(&self, target: &str, url: bool) -> Result<(), String> {
        if let Some(handler) = &self.open {
            return handler(target, url);
        }
        open::that(target).map_err(|e| e.to_string())
    }
}
