//! Thin Tauri commands for unsupported laser onboarding.

use std::sync::Arc;

use beambench_common::onboarding::{
    LaserFingerprint, LaserNews, OnboardingDossierInput, OnboardingTriageResult, RememberedLaser,
};
use beambench_service::ServiceContext;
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
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<OnboardingTriageResult, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::capture_attached_and_triage(&svc).map_err(Into::into)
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
) -> Result<RememberedLaser, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        onboarding::remember_laser(&svc, fingerprint, &dossier, mark_report_sent)
            .map_err(Into::into)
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
