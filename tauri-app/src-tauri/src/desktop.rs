use beambench_api::routes::desktop::{Desktop, Field, Operation, argument, command_error, encode};
use beambench_service::{ServiceError, ServiceResult};

use serde_json::{Map, Value};
use std::sync::Arc;
use tauri::Manager;

include!(concat!(env!("OUT_DIR"), "/desktop.rs"));

pub fn dispatcher(app: tauri::AppHandle, background: bool) -> Desktop {
    let camera = app.clone();
    Desktop {
        background,
        focus_camera: Arc::new(move || crate::commands::agent::focus_camera(camera.clone())),
        services: app
            .state::<Arc<beambench_api::commands::Integrations>>()
            .inner()
            .clone(),
        operations: OPERATIONS,
        dispatch: Arc::new(move |name, input, validate| execute(&app, name, input, validate)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starters_and_motion_have_explicit_confirmations() {
        for name in [
            "start_job_continue",
            "ruida_run_file",
            "galvo_burn_field_cal_pattern",
            "set_galvo_foot_pedal_armed",
            "galvo_burn_red_dot_test_square",
            "frame_job",
        ] {
            let op = OPERATIONS
                .iter()
                .chain(beambench_api::routes::desktop::shared_operations())
                .find(|op| op.name == name)
                .unwrap();
            for key in ["confirm_motion", "confirm_laser_on"] {
                assert!(op.confirmation.contains(&key), "{name} lacks {key}");
            }
        }
        for name in [
            "frame_job_continue_remainder",
            "quality_test_bsl_frame",
            "frame_galvo_rotary_centerline",
            "galvo_frame_center_crosshair",
            "galvo_frame_field_cal_pattern",
            "galvo_frame_red_dot_test_square",
            "preview_bsl_frame",
            "update_bsl_frame",
            "update_frame",
        ] {
            let op = beambench_api::routes::desktop::shared_operations()
                .iter()
                .find(|op| op.name == name)
                .unwrap();
            assert_eq!(
                op.confirmation,
                ["confirm_motion"],
                "beam-off positioning {name}"
            );
        }
        for op in OPERATIONS
            .iter()
            .chain(beambench_api::routes::desktop::shared_operations())
        {
            if op.name.starts_with("move_laser_to")
                || op.name.contains("rotary_test_turn")
                || op.name == "machine_jog"
            {
                assert!(op.confirmation.contains(&"confirm_motion"), "{}", op.name);
            }
        }
    }
}
