use beambench_api::commands::Integrations;
use beambench_api::commands::connected_library::ConnectionStatus;
use beambench_common::connected_library::{
    LibraryCollectionsResponse, LibraryFile, LibraryListingResponse, LibraryProvider,
    LibrarySearchResponse,
};
use beambench_core::ProjectObject;
use beambench_service::ServiceContext;
use std::sync::Arc;
use tauri::State;
type Result<T> = std::result::Result<T, String>;

#[tauri::command]
pub async fn connected_library_status(
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
    restore: bool,
) -> Result<ConnectionStatus> {
    beambench_api::commands::connected_library::connected_library_status(
        provider,
        &manager.library,
        restore,
    )
    .await
}

/// Start browser OAuth sign-in for a library provider with a 120 second timeout and return connection status.
#[tauri::command]
pub async fn connected_library_connect(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
    remember: bool,
    browser_message: String,
) -> Result<ConnectionStatus> {
    let focus = window.clone();
    beambench_api::commands::connected_library::connected_library_connect(
        move || focus.unminimize().and_then(|()| focus.set_focus()).is_ok(),
        move |url| crate::host_opener::open_url(&app, url).map_err(|e| e.to_string()),
        move || window.is_visible().is_ok(),
        provider,
        &manager.library,
        remember,
        browser_message,
    )
    .await
}

#[tauri::command]
pub async fn connected_library_cancel(
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
) -> Result<()> {
    beambench_api::commands::connected_library::connected_library_cancel(provider, &manager.library)
        .await
}

#[tauri::command]
pub async fn connected_library_disconnect(
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
) -> Result<()> {
    beambench_api::commands::connected_library::connected_library_disconnect(
        provider,
        &manager.library,
    )
    .await
}

#[tauri::command]
pub async fn connected_library_collections(
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
    q: String,
    cursor: Option<String>,
) -> Result<LibraryCollectionsResponse> {
    beambench_api::commands::connected_library::connected_library_collections(
        provider,
        &manager.library,
        q,
        cursor,
    )
    .await
}

#[tauri::command]
pub async fn connected_library_files(
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
    q: String,
    cursor: Option<String>,
    collection: Option<String>,
) -> Result<LibraryListingResponse> {
    beambench_api::commands::connected_library::connected_library_files(
        provider,
        &manager.library,
        q,
        cursor,
        collection,
    )
    .await
}

#[tauri::command]
pub async fn connected_library_search(
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
    q: String,
    cursor: Option<String>,
    collection: Option<String>,
) -> Result<LibrarySearchResponse> {
    beambench_api::commands::connected_library::connected_library_search(
        provider,
        &manager.library,
        q,
        cursor,
        collection,
    )
    .await
}

/// Open a connected-library provider files page or optional Printcutcarve item slug in the default browser.
#[tauri::command]
pub fn connected_library_open_website(
    app: tauri::AppHandle,
    provider: LibraryProvider,
    slug: Option<String>,
) -> Result<()> {
    beambench_api::commands::connected_library::connected_library_open_website(
        move |url| crate::host_opener::open_url(&app, url).map_err(|e| e.to_string()),
        provider,
        slug,
    )
}

#[tauri::command]
pub async fn connected_library_thumbnail(
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
    file: LibraryFile,
) -> Result<String> {
    beambench_api::commands::connected_library::connected_library_thumbnail(
        provider,
        &manager.library,
        file,
    )
    .await
}

#[tauri::command]
pub fn connected_library_prepare_insert(
    svc: State<'_, Arc<ServiceContext>>,
    project_id: String,
) -> Result<u64> {
    beambench_api::commands::connected_library::connected_library_prepare_insert(
        svc.inner().clone(),
        project_id,
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn connected_library_insert(
    window: tauri::WebviewWindow,
    provider: LibraryProvider,
    manager: State<'_, Arc<Integrations>>,
    svc: State<'_, Arc<ServiceContext>>,
    file: LibraryFile,
    project_id: String,
    expected_epoch: u64,
    request_id: String,
    layer_id: String,
    create_layer: Option<beambench_service::ops::project::AddObjectLayerInput>,
) -> Result<Vec<ProjectObject>> {
    beambench_api::commands::connected_library::connected_library_insert(
        move || window.is_visible().is_ok(),
        provider,
        &manager.library,
        svc.inner().clone(),
        file,
        project_id,
        expected_epoch,
        request_id,
        layer_id,
        create_layer,
    )
    .await
}
