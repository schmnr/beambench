use beambench_core::{ArtLibraryItem, ProjectObject};
use beambench_service::ServiceContext;
pub use beambench_service::ops::workflows::art_library::*;
use beambench_service::persist::LoadedArtLibrary;
use std::sync::Arc;
use tauri::State;

/// The window draws an item from its thumbnail and inserts it by id, so the
/// stored file is left out of what is sent to it. A library of large images
/// otherwise crosses to the window whole on every open and holds it up for
/// seconds. An item with no thumbnail yet keeps its file: the window makes the
/// thumbnail from it.
fn for_window(mut library: LoadedArtLibrary) -> LoadedArtLibrary {
    for item in &mut library.document.items {
        if item.thumbnail.is_some() {
            item.data = String::new();
        }
    }
    library
}
#[tauri::command]
pub fn get_art_libraries(
    ctx: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_service::persist::ArtLibraryLoadState, String> {
    let mut state = beambench_service::ops::workflows::art_library::get_art_libraries(&ctx)?;
    state.libraries = state.libraries.into_iter().map(for_window).collect();
    Ok(state)
}
#[tauri::command]
pub fn create_art_library(
    ctx: State<'_, Arc<ServiceContext>>,
    path: String,
    name: String,
) -> Result<beambench_service::persist::LoadedArtLibrary, String> {
    beambench_service::ops::workflows::art_library::create_art_library(&ctx, path, name)
        .map(for_window)
}
#[tauri::command]
pub async fn import_art_library_folder(
    window: tauri::Window,
    source_title: String,
    destination_title: String,
) -> Result<Option<FolderImport>, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let pick = |title: String| {
            window
                .dialog()
                .file()
                .set_parent(&window)
                .set_title(title)
                .blocking_pick_folder()
        };
        let Some(source) = pick(source_title) else {
            return Ok(None);
        };
        let source = source
            .into_path()
            .map_err(|_| "Choose a local source folder")?;
        let Some(destination) = pick(destination_title) else {
            return Ok(None);
        };
        beambench_service::ops::workflows::art_library::import_art_library_folder(
            &source,
            &destination
                .into_path()
                .map_err(|_| "Choose a local destination folder")?,
        )
        .map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn load_art_library(
    ctx: State<'_, Arc<ServiceContext>>,
    path: String,
    source: Option<String>,
) -> Result<beambench_service::persist::LoadedArtLibrary, String> {
    let ctx = ctx.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        beambench_service::ops::workflows::art_library::load_art_library(&ctx, path, source)
            .map(for_window)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub fn unload_art_library(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
) -> Result<(), String> {
    beambench_service::ops::workflows::art_library::unload_art_library(&ctx, library_id)
}
#[tauri::command]
pub fn save_art_library_as(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
    path: String,
) -> Result<beambench_service::persist::LoadedArtLibrary, String> {
    beambench_service::ops::workflows::art_library::save_art_library_as(&ctx, library_id, path)
        .map(for_window)
}
#[tauri::command]
pub fn rename_art_library(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
    name: String,
) -> Result<beambench_service::persist::LoadedArtLibrary, String> {
    beambench_service::ops::workflows::art_library::rename_art_library(&ctx, library_id, name)
        .map(for_window)
}
#[tauri::command]
pub fn delete_art_library(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
) -> Result<(), String> {
    beambench_service::ops::workflows::art_library::delete_art_library(&ctx, library_id)
}
#[tauri::command]
pub fn add_art_library_item(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
    name: String,
    category: String,
    tags: Vec<String>,
    file_path: String,
) -> Result<AddArtLibraryItemResult, String> {
    beambench_service::ops::workflows::art_library::add_art_library_item(
        &ctx, library_id, name, category, tags, file_path,
    )
}
#[tauri::command]
pub fn add_selection_to_art_library(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
    object_ids: Vec<String>,
    name: String,
    category: String,
    tags: Vec<String>,
) -> Result<ArtLibraryItem, String> {
    beambench_service::ops::workflows::art_library::add_selection_to_art_library(
        &ctx, library_id, object_ids, name, category, tags,
    )
}
#[tauri::command]
pub fn rename_art_library_item(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
    item_id: String,
    name: String,
) -> Result<beambench_service::persist::LoadedArtLibrary, String> {
    beambench_service::ops::workflows::art_library::rename_art_library_item(
        &ctx, library_id, item_id, name,
    )
    .map(for_window)
}
#[tauri::command]
pub fn remove_art_library_item(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
    item_id: String,
) -> Result<beambench_service::persist::LoadedArtLibrary, String> {
    beambench_service::ops::workflows::art_library::remove_art_library_item(
        &ctx, library_id, item_id,
    )
    .map(for_window)
}
#[tauri::command]
pub fn commit_art_library_thumbnail(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
    item_id: String,
    thumbnail: Option<String>,
) -> Result<beambench_service::persist::LoadedArtLibrary, String> {
    beambench_service::ops::workflows::art_library::commit_art_library_thumbnail(
        &ctx, library_id, item_id, thumbnail,
    )
    .map(for_window)
}
#[tauri::command]
pub fn move_art_library_item(
    ctx: State<'_, Arc<ServiceContext>>,
    source_library_id: String,
    item_id: String,
    target_library_id: String,
    remove_source: bool,
) -> Result<(), String> {
    beambench_service::ops::workflows::art_library::move_art_library_item(
        &ctx,
        source_library_id,
        item_id,
        target_library_id,
        remove_source,
    )
}
#[tauri::command]
pub fn insert_art_library_item_to_project(
    ctx: State<'_, Arc<ServiceContext>>,
    library_id: String,
    item_id: String,
    layer_id: Option<String>,
    drop_x: Option<f64>,
    drop_y: Option<f64>,
) -> Result<Vec<ProjectObject>, String> {
    beambench_service::ops::workflows::art_library::insert_art_library_item_to_project(
        &ctx, library_id, item_id, layer_id, drop_x, drop_y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::ArtLibraryDocument;

    fn item(thumbnail: Option<&str>) -> ArtLibraryItem {
        serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4(),
            "name": "Relief",
            "category": "General",
            "source_filename": "relief.png",
            "media_type": "image/png",
            "data": "QUJD",
            "thumbnail": thumbnail,
            "created_at": "2026-12-14T00:00:00Z",
        }))
        .unwrap()
    }

    #[test]
    fn window_copy_drops_the_file_only_where_a_thumbnail_stands_in() {
        let document: ArtLibraryDocument = serde_json::from_value(serde_json::json!({
            "library_id": uuid::Uuid::new_v4(),
            "name": "Maps",
            "items": [item(Some("dGh1bWI=")), item(None)],
        }))
        .unwrap();
        let sent = for_window(LoadedArtLibrary {
            document,
            path: "maps.bbart".into(),
            save_error: None,
        });
        assert_eq!(sent.document.items[0].data, "");
        assert_eq!(
            sent.document.items[0].thumbnail.as_deref(),
            Some("dGh1bWI=")
        );
        assert_eq!(sent.document.items[1].data, "QUJD");
    }
}
