pub mod app;
pub mod assets;
pub mod bsl_calibration;
pub mod bsl_setup;
pub mod camera;
pub mod controller_choice;
pub mod design;
pub mod device_transfer;
pub mod discovery;
pub mod export;
pub mod feedback;
pub mod galvo_config_import;
pub mod galvo_field_cal;
pub mod galvo_field_cal_ops;
pub mod galvo_first_use;
pub mod galvo_io;
pub mod galvo_lens_slots;
pub mod galvo_red_dot;
pub(crate) mod image_layers;
pub mod imports;
pub mod job_recovery;
pub mod laser_catalog;
pub mod machine;
pub mod material_batch;
pub mod nesting;
pub mod offline_exporters;
pub mod onboarding;
pub mod onboarding_progress;
pub mod output;
pub mod persistence;
pub mod pin_point;
pub mod planning;
pub mod preferences;
pub mod print_and_cut;
pub mod profiles;
pub mod project;
pub mod protocol_capture;
pub mod quality_test;
pub mod ruida_files;
pub mod ruida_rotary;
pub mod ruida_settings;
mod system_diagnostics;
#[cfg(any(test, feature = "test-center"))]
pub mod test_center;
pub mod topwisdom;
pub mod usb_access;
mod usb_identity_diagnostics;
pub mod vector;

#[cfg(test)]
mod event_stream_scenarios;
#[cfg(test)]
mod group_edit_scenarios;
#[cfg(test)]
mod image_scenarios;
#[cfg(test)]
mod machine_acknowledged_gcode_tests;

pub mod workflows;
