#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod background;
mod commands;
mod desktop;
mod events;
mod host_opener;
#[cfg(target_os = "linux")]
mod linux_camera;
use beambench_api::{logging, panic_reports};
mod native_menu;

mod startup_recovery;
mod state;
mod theme;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use beambench_service::ServiceContext;
use state::{ApiRuntime, CloseConfirmed, CloseShutdown, FrontendReady};
use tauri::{Emitter, Manager};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const DESIGN_RENDER_TEMP_PREFIX: &str = "beambench-design-render-";
const DESIGN_RENDER_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

fn design_render_cache_dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|dir| dir.join("beam-bench").join("design-renders"))
}

fn is_design_render_artifact(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    file_name.starts_with(DESIGN_RENDER_TEMP_PREFIX)
        && matches!(extension.to_ascii_lowercase().as_str(), "svg" | "png")
}

fn cleanup_old_design_render_artifacts() {
    let Some(cache_dir) = design_render_cache_dir() else {
        return;
    };
    if !cache_dir.exists() {
        return;
    }
    let now = SystemTime::now();
    let mut deleted = 0usize;
    let entries = match std::fs::read_dir(&cache_dir) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(error = %error, "Failed to read design render cache");
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_design_render_artifact(&path) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if now.duration_since(modified).unwrap_or_default() < DESIGN_RENDER_MAX_AGE {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => deleted += 1,
            Err(error) => {
                tracing::warn!(path = %path.display(), error = %error, "Failed to delete design render artifact");
            }
        }
    }
    if deleted > 0 {
        tracing::info!(deleted, "Cleaned old design render artifacts");
    }
}

#[cfg(target_os = "linux")]
fn set_env_if_unset(key: &str, value: &str) {
    if std::env::var_os(key).is_none() {
        unsafe { std::env::set_var(key, value) };
    }
}

#[cfg(target_os = "linux")]
fn linux_session_is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE")
            .is_ok_and(|session| session.eq_ignore_ascii_case("wayland"))
}

fn main() {
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--discovery-session")) {
        std::process::exit(
            if beambench_service::ops::onboarding::passive::discovery_session() {
                0
            } else {
                1
            },
        );
    }
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--check-capture-service"))
    {
        let parse = |i| {
            std::env::args()
                .nth(i)
                .and_then(|s| u16::from_str_radix(&s, 16).ok())
        };
        let (Some(v), Some(p)) = (parse(2), parse(3)) else {
            std::process::exit(2);
        };
        match beambench_service::ops::onboarding::passive::verify_capture_service(v, p) {
            Ok((out, incoming)) => {
                println!("Passive check: {out} outgoing, {incoming} incoming");
                std::process::exit(if out > 0 && incoming > 0 { 0 } else { 3 });
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
    #[cfg(any(all(windows, target_arch = "x86_64"), target_os = "macos"))]
    beambench_service::ops::bsl_setup::handle_reader_invocation();
    // WebKitGTK can fail before the frontend boots on several Linux graphics
    // stacks: NVIDIA proprietary drivers, Wayland/EGL regressions, hybrid GPUs,
    // and AppImages mixing bundled WebKit with newer host Mesa. Set these before
    // Tauri/WebKit starts, while still respecting explicit user overrides.
    #[cfg(target_os = "linux")]
    {
        set_env_if_unset("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        if linux_session_is_wayland() {
            set_env_if_unset("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        }
    }

    // First, so a crash anywhere in startup leaves a report behind.
    panic_reports::install_panic_hook();
    let launch = background::launch_args().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(2);
    });
    let hidden = launch.is_some();
    // Resolve the requesting host's permissions before a second window
    // selects its own storage directory. Normal desktops keep per-window rules.
    let background_owner = launch.as_ref().map(|opts| {
        beambench_api::permissions::Owner::new(background::policy(opts).unwrap_or_else(|error| {
            eprintln!("Cannot load workspace permissions: {error}");
            std::process::exit(2);
        }))
    });
    let instance = commands::desktop_instance::DesktopInstance::start();
    let instance_number = instance.number;
    let startup_diagnostics_path = logging::install_startup_diagnostics();
    let ctx = Arc::new(ServiceContext::new());
    panic_reports::load_startup_panics_into_context(&ctx);
    let mut api_runtime = ApiRuntime::default();
    api_runtime.owner = background_owner.unwrap_or_else(|| {
        beambench_api::permissions::Owner::new(beambench_api::permissions::Policy::load())
    });

    let env_filter =
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());

    let fmt_layer = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
    let buffer_layer = logging::BufferLayer::new(Arc::clone(&ctx));

    tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt_layer)
        .with(buffer_layer)
        .init();

    tracing::info!("Beam Bench starting");
    beambench_service::watch_for_system_sleep(&ctx);
    if let Some(problem) = instance.storage_problem() {
        tracing::error!(%problem, "Settings folder could not be reserved; running as a single window");
        if let Ok(mut notices) = ctx.pending_notices.lock() {
            notices.push(commands::desktop_instance::settings_folder_unusable_notice(
                problem,
            ));
        }
    }
    let startup_ui_theme = match ctx.settings.lock() {
        Ok(settings) => settings.ui_theme,
        Err(error) => {
            tracing::warn!(error = %error, "Failed to read startup UI theme");
            beambench_core::UiTheme::Dark
        }
    };
    let mut tauri_context = tauri::generate_context!();
    for window_config in &mut tauri_context.config_mut().app.windows {
        theme::configure_window(window_config, startup_ui_theme);
        if hidden {
            window_config.visible = false;
            window_config.focus = false;
            window_config.background_throttling =
                Some(tauri::utils::config::BackgroundThrottlingPolicy::Disabled);
        }
        if instance_number > 1 {
            window_config.data_directory = Some(format!("instance-{instance_number}").into());
            #[cfg(target_os = "macos")]
            {
                if objc2::available!(macos = 14.0) {
                    window_config.data_store_identifier =
                        Some(u128::from(instance_number).to_be_bytes());
                } else {
                    window_config.incognito = true;
                }
            }
        }
    }

    let run = tauri::Builder::default()
        .append_invoke_initialization_script(if hidden {
            ";window.__BEAMBENCH_BACKGROUND__ = true;"
        } else { "" })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_filename(if instance_number == 1 {
                    tauri_plugin_window_state::DEFAULT_FILENAME.to_string()
                } else {
                    format!(".window-state-{instance_number}.json")
                })
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::POSITION
                        | tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::MAXIMIZED,
                )
                // Secondary windows use generated labels and should not leave
                // an ever-growing set of one-time entries in the state file.
                .with_filter(move |label| !hidden && label == "main")
                .build(),
        )
        .manage(instance)
        .manage(ctx.clone())
        .manage(api_runtime)
        .manage(native_menu::NativeMenuRegistry::default())
        .manage(CloseConfirmed::default())
        .manage(CloseShutdown::default())
        .manage(FrontendReady::default())

        .on_window_event({
            let ctx = ctx.clone();
            move |window, event| {
                if let tauri::WindowEvent::ThemeChanged(system_theme) = event {
                    let follows_system = ctx
                        .settings
                        .lock()
                        .map(|settings| settings.ui_theme == beambench_core::UiTheme::System)
                        .unwrap_or(false);
                    if follows_system {
                        theme::apply_system_background(window.app_handle(), *system_theme);
                    }
                }
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    if window.state::<CloseShutdown>().pending.load(std::sync::atomic::Ordering::Acquire) {
                        api.prevent_close();
                        return;
                    }
                    // swap(false) consumes the confirmation: each close
                    // attempt needs its own Save / Don't Save decision, so a
                    // confirmed close of one window can't bypass the prompt
                    // for a later dirty close of another.
                    let close_confirmed = window
                        .state::<CloseConfirmed>()
                        .inner()
                        .0
                        .swap(false, std::sync::atomic::Ordering::AcqRel);
                    let closing_project = ctx
                        .project
                        .lock()
                        .ok()
                        .and_then(|guard| guard.clone());
                    let project_dirty = closing_project.as_ref().is_some_and(|project| project.dirty);
                    if project_dirty && !close_confirmed {
                        window.state::<CloseShutdown>().ready.store(false, std::sync::atomic::Ordering::Release);
                        ctx.shutting_down.store(false, std::sync::atomic::Ordering::Release);
                        // Hold the window open and let the frontend show the
                        // Save / Don't Save / Cancel prompt. It re-closes via
                        // confirm_window_close once the user decides.
                        api.prevent_close();
                        let _ = events::emit_app_event(
                            window.app_handle(),
                            "app.close_requested",
                            serde_json::json!({}),
                        );
                        return;
                    }
                    let shutdown = window.state::<CloseShutdown>();
                    if !shutdown.ready.swap(false, std::sync::atomic::Ordering::AcqRel) {
                        api.prevent_close();
                        if shutdown.pending.swap(true, std::sync::atomic::Ordering::AcqRel) {
                            return;
                        }
                        let window = window.clone();
                        let ctx = ctx.clone();
                        tauri::async_runtime::spawn(async move {
                            let stop_ctx = ctx.clone();
                            let result = tauri::async_runtime::spawn_blocking(move || {
                                beambench_service::ops::machine::prepare_shutdown(&stop_ctx)
                            }).await;
                            let error = match result {
                                Ok(Ok(())) => None,
                                Ok(Err(error)) => Some(error.to_string()),
                                Err(error) => Some(format!("Machine shutdown failed: {error}")),
                            };
                            if let Some(error) = error {
                                use tauri_plugin_dialog::DialogExt;
                                ctx.shutting_down.store(false, std::sync::atomic::Ordering::Release);
                                window.state::<CloseShutdown>().pending.store(false, std::sync::atomic::Ordering::Release);
                                window.dialog().message(error)
                                    .title("Machine stop not confirmed")
                                    .kind(tauri_plugin_dialog::MessageDialogKind::Error)
                                    .show(|_| {});
                                return;
                            }
                            let unchanged = ctx.project.lock().map(|guard| *guard == closing_project).unwrap_or(false);
                            window.state::<CloseConfirmed>().0.store(close_confirmed && unchanged, std::sync::atomic::Ordering::Release);
                            window.state::<CloseShutdown>().ready.store(true, std::sync::atomic::Ordering::Release);
                            window.state::<CloseShutdown>().pending.store(false, std::sync::atomic::Ordering::Release);
                            if let Err(error) = window.close() {
                                ctx.shutting_down.store(false, std::sync::atomic::Ordering::Release);
                                window.state::<CloseShutdown>().ready.store(false, std::sync::atomic::Ordering::Release);
                                tracing::warn!(%error, "Failed to close window after machine shutdown");
                            }
                        });
                        return;
                    }
                    // Reaching this point means the close is intentional:
                    // either the project is clean, or the user explicitly
                    // saved/discarded their changes. Remove its autosave so
                    // the next launch does not mistake a clean shutdown for a
                    // crash. An abnormal termination never reaches this path,
                    // so genuine crash recovery remains available.
                    match beambench_service::ops::persistence::discard_current_project_recovery(
                        &ctx,
                    ) {
                        Ok(true) => tracing::info!("Discarded recovery after clean shutdown"),
                        Ok(false) => {}
                        Err(error) => {
                            tracing::warn!(%error, "Failed to discard recovery after clean shutdown")
                        }
                    }
                    let deleted = ctx.cleanup_tracked_camera_frame_files();
                    if deleted > 0 {
                        tracing::info!(deleted, "Cleaned tracked camera frames");
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::remote_host::remote_host_settings,
            commands::remote_host::remote_host_configure,
            commands::remote_host::remote_host_request,
            commands::remote_host::remote_host_prepare,
            commands::connected_library::connected_library_status,
            commands::connected_library::connected_library_connect,
            commands::connected_library::connected_library_cancel,
            commands::connected_library::connected_library_disconnect,
            commands::connected_library::connected_library_files,
            commands::connected_library::connected_library_collections,
            commands::connected_library::connected_library_search,
            commands::connected_library::connected_library_open_website,
            commands::connected_library::connected_library_thumbnail,
            commands::connected_library::connected_library_prepare_insert,
            commands::connected_library::connected_library_insert,
            // App
            commands::app::get_app_status,
            commands::app::get_build_info,
            commands::app::get_update_environment_blocker,
            commands::app::mark_frontend_ready,
            commands::app::confirm_window_close,
            commands::app::request_window_close,
            commands::app::set_window_title,
            commands::app::request_window_attention,
            commands::desktop_instance::open_laser_window,
            commands::desktop_instance::check_instance_update,
            commands::desktop_instance::get_laser_window_number,
            commands::desktop_instance::begin_instance_update,
            commands::desktop_instance::end_instance_update,
            commands::app::open_external_url,
            commands::app::get_agent_permissions,
            commands::app::save_agent_permissions,
            commands::app::get_app_settings,
            commands::app::take_pending_notices,
            commands::app::get_kept_settings_copy,
            commands::app::restore_kept_settings,
            commands::app::update_app_settings,
            commands::feedback::get_connection_diagnostics,
            commands::feedback::preview_feedback_report,
            commands::feedback::preview_onboarding_report,
            commands::feedback::first_use_console,
            commands::feedback::save_feedback_report,
            commands::feedback::submit_feedback_report,
            commands::feedback::submit_discovery_report,
            commands::feedback::reveal_feedback_report,
            commands::feedback::start_protocol_capture,
            commands::feedback::stop_protocol_capture,
            commands::feedback::get_protocol_capture_status,
            commands::onboarding::onboarding_finish_recording,
            commands::onboarding::onboarding_enable_discovery,
            commands::onboarding::onboarding_passive_usb,
            commands::onboarding::onboarding_observe,
            commands::payload::onboarding_network_lasers,
            commands::payload::onboarding_adapters,
            commands::payload::onboarding_payload,
            commands::payload::onboarding_settings,
            commands::payload::onboarding_save_payload,
            commands::onboarding::onboarding_discovery_details,
            commands::onboarding::onboarding_capture_baseline,
            commands::onboarding::onboarding_capture_attached,
            commands::onboarding::onboarding_set_excluded_devices,
            commands::onboarding::onboarding_create_draft_profile,
            commands::onboarding::onboarding_news,
            commands::onboarding::laser_catalog_refresh,
            commands::onboarding::laser_catalog_presets,
            commands::onboarding::onboarding_stage_dossier,
            commands::onboarding::onboarding_galvo_setup,
            commands::onboarding::onboarding_stage_galvo_review,
            commands::onboarding::onboarding_artisan_status,
            commands::onboarding::onboarding_run_safe_probe,
            commands::onboarding::onboarding_remember_laser,
            commands::onboarding::onboarding_dismiss_notice,
            commands::onboarding::onboarding_list_lasers,
            commands::onboarding::onboarding_forget_laser,
            commands::onboarding::onboarding_clear_session,
            commands::app::export_preferences,
            commands::app::import_preferences,
            commands::app::reset_preferences,
            commands::app::open_preferences_folder,
            commands::app::get_system_fonts,
            commands::app::update_display_settings,
            commands::app::get_image_presets,
            commands::app::save_image_preset,
            commands::app::delete_image_preset,
            commands::agent::sync_editor_choices,
            commands::agent::agent_sync_selection,
            native_menu::update_native_menu_state,
            native_menu::rebuild_native_menu,
            // Camera
            commands::camera::list_camera_devices,
            commands::camera::select_camera_device,
            commands::camera::set_network_camera_url,
            commands::camera::test_network_camera_url,
            commands::camera::get_camera_calibration,
            commands::camera::solve_camera_calibration,
            commands::camera::save_camera_calibration,
            commands::camera::reset_camera_calibration,
            commands::camera::capture_camera_frame,
            commands::camera::register_camera_agent_bridge,
            commands::camera::unregister_camera_agent_bridge,
            commands::camera::save_camera_frame_bytes,
            commands::camera::get_camera_alignment,
            commands::camera::solve_camera_alignment,
            commands::camera::place_camera_pattern,
            commands::camera::solve_pattern_alignment,
            commands::camera::set_camera_material_thickness,
            commands::camera::update_camera_alignment,
            commands::camera::reset_camera_alignment,
            commands::camera::get_camera_overlay_state,
            commands::camera::get_camera_agent_state,
            commands::camera::update_camera_overlay_display,
            commands::camera::fit_camera_overlay_to_bed,
            commands::camera::discard_camera_overlay_draft,
            commands::camera::save_camera_overlay_alignment,
            commands::camera::commit_camera_overlay_transform,
            commands::camera::complete_camera_capture_request,
            commands::camera::complete_bsl_focus_frame,
            commands::camera::fail_bsl_focus_frame,
            commands::camera::complete_camera_overlay_render_request,
            // Project (existing)
            commands::project::create_project,
            commands::project::get_project,
            commands::project::close_project,
            commands::project::get_undo_state,
            commands::project::undo_project,
            commands::project::redo_project,
            commands::project::get_project_layers,
            commands::project::add_layer,
            commands::project::update_layer,
            commands::project::add_cut_entry,
            commands::project::paste_layer_entries,
            commands::project::reset_cut_entry_to_defaults,
            commands::project::set_all_layers_enabled,
            commands::project::set_all_layers_visible,
            commands::project::sort_layers_cut_last,
            commands::project::remove_cut_entry,
            commands::project::reorder_cut_entry,
            commands::project::update_cut_entry,
            commands::project::remove_layer,
            commands::project::reorder_layer,
            commands::project::get_project_objects,
            commands::project::add_object,
            commands::project::add_drawn_path,
            commands::project::add_object_atomic,
            commands::project::update_object,
            commands::project::update_object_transform_state,
            commands::project::update_object_data,
            commands::project::resize_text_area,
            commands::project::advance_auto_variable_text,
            commands::project::apply_adjust_image_dialog,
            commands::project::resize_shape_object,
            commands::project::remove_object,
            commands::project::remove_objects,
            commands::project::set_text_guide_path,
            commands::project::nudge_objects,
            commands::project::duplicate_object,
            commands::project::duplicate_objects,
            commands::project::duplicate_object_in_place,
            commands::project::duplicate_objects_in_place,
            commands::project::paste_objects,
            commands::project::align_objects,
            commands::project::distribute_objects,
            commands::project::move_objects_together,
            commands::project::mirror_across_line,
            commands::project::make_same_size,
            commands::project::dock_objects,
            commands::project::resize_slots,
            commands::project::bind_machine_profile,
            commands::project::replace_project,
            // Project
            commands::project::set_layer_visible,
            commands::project::set_layer_air_assist,
            commands::project::select_all_in_layer,
            commands::project::push_draw_order,
            commands::project::lock_objects,
            commands::project::unlock_objects,
            commands::project::flip_objects,
            commands::project::rotate_objects,
            commands::project::scale_and_rotate_objects,
            commands::project::rotate_objects_and_bake_active_path,
            commands::project::shear_objects,
            commands::project::update_object_bounds_batch,
            commands::project::move_objects_to,
            commands::project::set_start_from,
            commands::project::set_origin_guide,
            commands::project::set_job_origin,
            commands::project::set_user_origin,
            commands::project::set_optimization,
            commands::project::update_project_notes,
            commands::project::set_transform_locks,
            commands::project::set_objects_visible,
            commands::project::reassign_layer,
            commands::project::reassign_layer_to_color,
            commands::project::move_objects_in_outliner,
            commands::project::select_open_shapes,
            commands::project::select_open_shapes_set_to_fill,
            commands::project::select_contained_shapes,
            commands::project::select_shapes_smaller_than_selected,
            commands::project::count_duplicates,
            commands::project::delete_duplicates,
            commands::project::auto_join_shapes,
            commands::project::optimize_shapes,
            // Import (existing)
            commands::import::import_svg_file,
            commands::import::import_image_file,
            commands::import::read_clipboard_artwork,
            commands::import::read_clipboard_text,
            commands::import::write_clipboard_text,
            commands::import::import_clipboard_artwork,
            commands::import::import_files,
            commands::import::import_file_data,
            commands::import::pick_and_import_files,
            // Import
            commands::import::import_dxf_file,
            commands::import::import_pdf_file,
            commands::import::import_ai_file,
            commands::import::import_eps_file,
            commands::import::import_gcode_file,
            commands::import::trace_image_preview,
            commands::import::cancel_trace_image_preview,
            commands::import::trace_image_colors,
            commands::import::trace_image,
            commands::import::refresh_image,
            commands::import::replace_image,
            commands::import::replace_image_to_fit,
            commands::import::adjust_image_preview,
            commands::import::cancel_adjust_image_preview,
            commands::import::auto_adjust_image,
            commands::import::render_dither_sample,
            // Persistence
            commands::persistence::save_project_cmd,
            commands::persistence::save_project_as_cmd,
            commands::persistence::open_project_cmd,
            commands::persistence::open_project_from_path,
            commands::persistence::get_asset_data,
            commands::persistence::autosave_project,
            commands::persistence::check_recovery_files,
            commands::persistence::restore_recovery,
            commands::persistence::discard_recovery_file,
            commands::export::save_processed_bitmap,
            commands::export::nest_selected,
            // Vector (existing)
            commands::vector::convert_to_path,
            commands::vector::boolean_union,
            commands::vector::boolean_subtract,
            commands::vector::boolean_exclude,
            commands::vector::boolean_assistant_preview,
            commands::vector::group_objects,
            commands::vector::auto_group_objects,
            commands::vector::ungroup_objects,
            commands::vector::get_editable_path,
            commands::vector::copy_nodes,
            commands::vector::paste_nodes,
            commands::vector::extract_nodes_to_path,
            commands::vector::update_node,
            commands::vector::update_nodes_batch,
            commands::vector::set_node_type,
            commands::vector::delete_node,
            commands::vector::delete_nodes,
            commands::vector::insert_node,
            commands::vector::convert_segment_to_line,
            commands::vector::convert_segment_to_curve,
            commands::vector::align_segment_to_angle,
            commands::vector::trim_segment_to_intersection,
            commands::vector::extend_endpoint_to_intersection,
            commands::vector::join_subpaths,
            commands::vector::delete_segment_cmd,
            commands::vector::break_path_at_node,
            commands::vector::toggle_path_closed,
            commands::vector::scale_path_to_bounds,
            commands::vector::mesh_deform_selection,
            commands::vector::normalize_for_planner,
            // Vector
            commands::vector::boolean_intersection,
            commands::vector::boolean_weld,
            commands::vector::boolean_union_many,
            commands::vector::boolean_intersection_many,
            commands::vector::boolean_exclude_many,
            commands::vector::boolean_subtract_many,
            commands::vector::offset_shapes,
            commands::vector::preview_offset_shapes,
            commands::vector::close_path,
            commands::vector::close_paths_with_tolerance,
            commands::vector::close_selected_paths_with_tolerance,
            commands::vector::count_open_paths_with_tolerance,
            commands::vector::break_apart,
            commands::vector::set_start_point,
            commands::vector::get_path_vertices,
            commands::vector::apply_radius,
            commands::vector::get_fillet_candidates,
            commands::vector::apply_corner_radius,
            commands::vector::grid_array,
            commands::vector::circular_array,
            commands::vector::copy_along_path,
            commands::vector::copy_along_path_batch,
            commands::vector::unlink_virtual_clone,
            commands::vector::rubber_band_outline,
            commands::vector::apply_path_to_text,
            commands::vector::crop_image,
            commands::vector::apply_mask_to_image,
            commands::vector::assign_image_mask,
            commands::vector::set_image_mask_polarity,
            commands::vector::remove_image_mask,
            commands::vector::convert_to_bitmap,
            commands::vector::add_tabs,
            commands::vector::place_tab,
            commands::vector::move_tab,
            commands::vector::remove_tab,
            commands::vector::clear_tabs,
            commands::vector::auto_place_tabs,
            commands::vector::clear_object_tabs,
            commands::vector::resolve_tab_markers,
            commands::vector::trim_shape,
            commands::vector::preview_trim_segment,
            commands::vector::close_and_join,
            commands::vector::cut_shapes_apply,
            commands::vector::cut_shapes,
            commands::vector::generate_barcode,
            // Planner
            commands::planner::generate_plan,
            #[cfg(all(debug_assertions, feature = "test-center"))]
            commands::test_center::virtual_machine_catalog,
            #[cfg(all(debug_assertions, feature = "test-center"))]
            commands::test_center::virtual_machine_trace,
            #[cfg(all(debug_assertions, feature = "test-center"))]
            commands::test_center::virtual_machine_matrix,
            #[cfg(all(debug_assertions, feature = "test-center"))]
            commands::test_center::save_virtual_machine_report,
            commands::planner::get_plan_stats,
            commands::planner::cancel_planning,
            // Machine (existing)
            commands::machine::list_serial_ports,
            commands::machine::connect_machine,
            commands::machine::connect_machine_candidate,
            commands::machine::begin_controller_connection,
            commands::machine::connect_serial_manually,
            commands::machine::begin_network_controller_connection,
            commands::machine::list_lihuiyu_usb_devices,
            commands::machine::list_jcz_usb_devices,
            commands::machine::send_device_file,
            commands::machine::lumos_monitor,
            commands::machine::read_topwisdom_usb,
            commands::machine::request_output_off,
            commands::machine::topwisdom_panel_control,
            commands::machine::inspect_bsl_usb,
            commands::machine::bsl_status_available,
            commands::machine::bsl_work_light_configured,
            commands::machine::set_bsl_work_light,
            commands::machine::allow_usb_access,
            commands::machine::check_bsl_stop,
            commands::machine::read_e3_status,
            commands::machine::preview_e3_timing,
            commands::machine::inspect_e3_lens,
            commands::machine::read_bsl_board_status,
            commands::machine::read_bsl_inputs,
            commands::machine::observe_bsl_cover,
            commands::machine::read_bsl_axes,
            commands::machine::step_bsl_lift,
            commands::machine::galvo_rotary_turn,
            commands::machine::galvo_burn_red_dot_test_square,
            commands::machine::galvo_frame_red_dot_test_square,
            commands::machine::galvo_burn_field_cal_pattern,
            commands::machine::galvo_frame_field_cal_pattern,
            commands::machine::galvo_frame_center_crosshair,
            commands::machine::frame_galvo_rotary_centerline,
            commands::machine::move_galvo_z_axis,
            commands::machine::gcode_rotary_test_turn,
            commands::machine::ruida_apply_rotary_settings,
            commands::machine::ruida_rotary_test_turn,
            commands::machine::bsl_height_action,
            commands::machine::autofocus_bsl,
            commands::machine::save_bsl_focus,
            commands::machine::bsl_focus_reference,
            commands::machine::confirm_bsl_focus_controller,
            commands::machine::align_bsl_camera,
            commands::machine::rehearse_bsl_frame,
            commands::machine::preview_bsl_frame,
            commands::machine::update_bsl_frame,
            commands::machine::rehearse_bsl_artwork,
            commands::machine::set_galvo_source_limits,
            commands::machine::set_galvo_timing,
            commands::machine::set_galvo_pointer,
            commands::machine::set_jcz_hardware_params,
            commands::machine::save_galvo_lens_slot,
            commands::machine::select_galvo_lens_slot,
            commands::machine::delete_galvo_lens_slot,
            commands::machine::set_bsl_timing,
            commands::machine::set_bsl_pointer,
            commands::machine::bsl_height_points,
            commands::machine::set_bsl_door_check,
            commands::machine::set_galvo_io_config,
            commands::machine::detect_galvo_input_pin,
            commands::machine::set_galvo_foot_pedal_armed,
            commands::machine::discover_bsl_setup,
            commands::machine::inspect_bsl_import,
            commands::machine::read_bsl_from_board,
            commands::machine::backup_bsl_board,
            commands::machine::apply_bsl_import,
            commands::machine::add_basic_bsl,
            commands::galvo_config::import_galvo_config_file,
            commands::galvo_config::apply_galvo_config_import,
            commands::ruida_files::ruida_list_files,
            commands::ruida_files::ruida_send_job,
            commands::ruida_files::ruida_run_file,
            commands::ruida_files::ruida_delete_files,
            commands::ruida_files::ruida_upload_rd_file,
            commands::galvo_field_cal::galvo_field_cal_plan_sheet,
            commands::galvo_field_cal::galvo_field_cal_save_sheet_pdf,
            commands::galvo_field_cal::galvo_field_cal_save_sheet_png,
            commands::galvo_field_cal::galvo_field_cal_save_burn_svg,
            commands::galvo_field_cal::galvo_field_cal_analyze_photo,
            commands::galvo_field_cal::galvo_field_cal_solve_photo,
            commands::galvo_field_cal::galvo_field_cal_solve_ruler,
            commands::galvo_field_cal::galvo_field_cal_export_jcz_cor,
            commands::galvo_field_cal::galvo_field_cal_export_bsl_lens_map,
            commands::machine::begin_usb_controller_connection,
            commands::machine::pair_xtool_v2,
            commands::machine::xtool_v2_measure,
            commands::machine::capture_xtool_v2_camera,
            commands::machine::capture_aliencell_camera,
            commands::machine::continue_controller_connection,
            commands::machine::disconnect_machine,
            commands::machine::get_machine_status,
            commands::machine::get_machine_runtime_state,
            commands::machine::get_machine_coordinates_valid,
            commands::machine::get_session_state,
            commands::machine::machine_home,
            commands::machine::machine_probe_autofocus,
            commands::machine::machine_unlock,
            commands::machine::machine_jog,
            commands::machine::machine_jog_cancel,
            commands::machine::run_preflight_check,
            commands::machine::start_job,
            commands::machine::get_job_progress,
            commands::machine::pause_job,
            commands::machine::resume_job,
            commands::machine::cancel_job,
            commands::machine::get_job_recovery,
            commands::machine::discard_job_recovery,
            commands::machine::check_job_continue,
            commands::machine::start_job_continue,
            commands::machine::frame_job_continue_remainder,
            commands::machine::finish_framing,
            commands::machine::get_machine_profiles,
            commands::machine::save_machine_profile,
            commands::machine::preview_custom_gcode_dialect,
            commands::machine::export_machine_profile,
            commands::machine::import_machine_profile,
            commands::machine::preview_device_file_import,
            commands::machine::apply_device_file_import,
            commands::machine::delete_machine_profile,
            commands::machine::get_machine_profile_presets,
            commands::machine::suggest_machine_profile_preset,
            commands::machine::get_machine_profile_preset_diff,
            commands::machine::apply_machine_profile_preset,
            commands::machine::set_active_profile,
            commands::machine::start_machine_discovery,
            commands::machine::get_machine_discovery_state,
            commands::machine::cancel_machine_discovery,
            commands::machine::bootstrap_machine_profile,
            commands::machine::frame_job,
            commands::machine::update_frame,
            commands::machine::set_feed_override,
            commands::machine::set_spindle_override,
            commands::machine::emergency_stop,
            commands::machine::set_work_origin,
            commands::machine::reset_work_origin,
            // Machine
            commands::machine::send_gcode_line,
            commands::machine::get_console_log,
            commands::machine::clear_console_log,
            commands::machine::get_material_presets,
            commands::machine::save_material_preset,
            commands::machine::delete_material_preset,
            commands::machine::apply_material_preset,
            commands::machine::apply_matching_material,
            commands::machine::apply_material_preset_to_seed,
            commands::machine::export_material_presets,
            commands::machine::import_material_presets,
            commands::machine::preview_clb_material_library,
            commands::machine::import_reviewed_material_presets,
            commands::machine::get_macros,
            commands::machine::save_macro,
            commands::machine::delete_macro,
            commands::machine::run_macro,
            commands::machine::export_macros,
            commands::machine::import_macros,
            commands::machine::get_controller_info,
            commands::machine::move_laser_to,
            commands::machine::move_laser_to_project_point,
            commands::machine::move_laser_to_machine,
            commands::machine::return_to_homed_xy,
            commands::machine::laser_fire_start,
            commands::machine::laser_fire_keepalive,
            commands::machine::laser_fire_stop,
            commands::machine::get_grbl_settings,
            commands::machine::set_grbl_setting,
            commands::machine::read_ruida_settings,
            commands::machine::write_ruida_settings,
            commands::machine::get_saved_positions,
            commands::machine::save_position,
            commands::machine::delete_saved_position,
            // Preview
            commands::preview::generate_preview,
            commands::preview::read_preview_chunk,
            // Print & Cut
            commands::print_and_cut::get_print_and_cut_state,
            commands::print_and_cut::set_print_and_cut_target,
            commands::print_and_cut::capture_print_and_cut_machine_position,
            commands::print_and_cut::activate_print_and_cut,
            commands::print_and_cut::clear_print_and_cut,
            // Pin-Point Positioning
            commands::pin_point::capture_pin_point_position,
            commands::pin_point::apply_pin_point_boundary,
            // Quality Tests (M3)
            commands::quality_test::quality_test_preview,
            commands::quality_test::quality_test_export_gcode,
            commands::quality_test::quality_test_frame,
            commands::quality_test::quality_test_start,
            commands::machine::quality_test_bsl_frame,
            commands::quality_test::quality_test_create_material_on_canvas,
            commands::quality_test::export_material_test_recipes,
            commands::quality_test::import_material_test_recipes,
            commands::project::set_material_height,
            commands::project::set_production_run,
            commands::project::reset_parts_done,
            commands::project::set_cylinder_correction,
            commands::planner::cylinder_status,
            // Export (existing)
            commands::export::export_gcode,
            commands::export::export_ruida_rd,
            commands::export::export_offline_machine_file,
            // Export
            commands::export::export_svg,
            commands::export::export_dxf,
            commands::export::export_pdf,
            commands::export::export_eps,
            commands::export::export_ai,
            commands::export::export_bitmap_document,
            commands::export::render_print_document,
            commands::export::print_current_webview,
            commands::export::pick_artwork_export_path,
            commands::export::write_export_bytes,
            commands::export::get_recent_files,
            commands::export::clear_recent_files,
            // Variable Text
            commands::variable_text::parse_merge_fields,
            commands::variable_text::load_csv_file,
            commands::variable_text::resolve_variable_text,
            commands::variable_text::generate_batch_preview,
            commands::variable_text::generate_variable_text_batch,
            // Art Library
            commands::art_library::get_art_libraries,
            commands::art_library::create_art_library,
            commands::art_library::import_art_library_folder,
            commands::art_library::load_art_library,
            commands::art_library::unload_art_library,
            commands::art_library::save_art_library_as,
            commands::art_library::rename_art_library,
            commands::art_library::delete_art_library,
            commands::art_library::add_art_library_item,
            commands::art_library::add_selection_to_art_library,
            commands::art_library::rename_art_library_item,
            commands::art_library::remove_art_library_item,
            commands::art_library::commit_art_library_thumbnail,
            commands::art_library::move_art_library_item,
            commands::art_library::insert_art_library_item_to_project,
        ])
        .setup(move |app| {
            let handle=app.handle().clone();
            let workspace_handle=handle.clone();
            let opener = handle.clone();
            let focus = handle.clone();
            let services=beambench_api::commands::Integrations{
                open: Some(Arc::new(move |target, url| if url {
                    host_opener::open_url(&opener, target)
                } else {
                    host_opener::open_path(&opener, Path::new(target))
                })),
                focus: Some(Arc::new(move || focus.get_webview_window("main").is_some_and(|w| {
                    !w.is_visible().unwrap_or(true) || w.unminimize().and_then(|()| w.set_focus()).is_ok()
                }))),
                workspace:Some(Arc::new(move |action|commands::agent::workspace(workspace_handle.clone(),action))),alive:Some(Arc::new(move ||handle.get_webview_window("main").is_some())),..Default::default()};
            let handle=app.handle().clone();
            services.library.bind_events(Arc::new(move |change|{let _=tauri::Emitter::emit(&handle,"connected-library-changed",change);}));
            app.manage(Arc::new(services));
            native_menu::install(app)?;
            #[cfg(target_os = "linux")]
            if let Some(window) = app.get_webview_window("main") {
                window.with_webview(|webview| linux_camera::allow_camera(&webview.inner()))?;
            }
            let ctx = app.state::<Arc<ServiceContext>>();
            let mut api_runtime = app.state::<ApiRuntime>().inner().clone();
            api_runtime.desktop = Some(desktop::dispatcher(app.handle().clone(),hidden));
            if let Some(opts) = launch {
                background::start(app.handle().clone(), ctx.inner().clone(), &api_runtime, opts)?;
            }
            ctx.set_settings_applier({
                let ctx = ctx.inner().clone();
                let app_handle = app.handle().clone();
                move |previous, settings| {
                    let api_result = if hidden {
                        // A host invocation is independent of saved desktop API preferences.
                        Ok(())
                    } else {
                        api_runtime.sync_from_settings(ctx.clone(), previous, settings)
                    };
                    // At startup, appearance still applies if the saved API
                    // cannot start. Rejected edits leave appearance unchanged.
                    if previous.is_none() || api_result.is_ok() {
                        theme::apply_to_app(&app_handle, settings.ui_theme);
                    }
                    api_result
                }
            })?;
            let settings = ctx
                .settings
                .lock()
                .map_err(|e| format!("Failed to lock settings: {e}"))?
                .clone();
            if let Err(error) = ctx.apply_settings_side_effects(None, &settings) {
                tracing::warn!(error = %error, "Failed to apply startup settings side effects");
                ctx.push_error(format!("API startup warning: {error}"));
            }
            cleanup_old_design_render_artifacts();
            let deleted_camera_frames = beambench_service::ops::camera::cleanup_stale_frame_files();
            if deleted_camera_frames > 0 {
                tracing::info!(
                    deleted = deleted_camera_frames,
                    "Cleaned stale camera frames"
                );
            }

            let mut service_events = ctx.events.subscribe();
            let service_event_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match service_events.recv().await {
                        Ok(message) => match serde_json::from_str::<serde_json::Value>(&message) {
                            Ok(event) => {
                                if service_event_handle.emit("app-event", &event).is_err() {
                                    tracing::debug!("No frontend listeners for service event");
                                }
                            }
                            Err(error) => {
                                tracing::warn!(error = %error, "Failed to parse service event");
                            }
                        },
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(dropped)) => {
                            tracing::warn!(dropped, "Desktop service event bridge lagged");
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            // Emit a startup event to verify the event bridge works end-to-end.
            // The frontend listens for this and logs it to the console.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                // Small delay so the frontend has time to mount and subscribe
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                let _ = events::emit_app_event(
                    &handle,
                    "app.started",
                    serde_json::json!({ "message": "Beam Bench backend ready" }),
                );
            });

            if hidden { return Ok(()); }

            // Webview-boot watchdog. If the system WebKit is too old to run
            // the bundled JS, the window stays dark and every menu item is
            // dead (menu events emit into the webview). Reported on macOS
            // 10.14. The dialogs are native, so they work without the
            // webview, and offer a newer version when there is one.
            let host = startup_recovery::DesktopHost::new(
                app.handle().clone(),
                startup_diagnostics_path.clone(),
            );
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
                startup_recovery::recover_failed_start(&host).await;
            });
            Ok(())
        })
        .run(tauri_context);
    if let Err(error) = run {
        if hidden {
            eprintln!("Background workspace failed: {error}");
            std::process::exit(1);
        }
        panic!("error while running Beam Bench: {error}");
    }
}
