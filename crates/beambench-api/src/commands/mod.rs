//! Shared command implementations for the desktop and background host.
pub mod app;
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
    pub library: connected_library::ConnectedLibrary,
    pub remote: remote_host::RemoteHost,
    pub alive: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
}
pub struct Advisories(pub bool);
pub struct Motion(pub bool);
