pub use crate::bsl_runtime::autofocus::height::{
    HeightAction, HeightProgress, HeightResult, bsl_height_action,
};
pub use crate::bsl_runtime::autofocus::{
    FocusReferenceStatus, FocusRequest, FocusResult, autofocus_bsl, bsl_focus_reference,
    complete_focus_frame as complete_bsl_focus_frame, confirm_bsl_focus_controller, save_bsl_focus,
};
pub use crate::bsl_runtime::camera_align::align_bsl_camera;
pub use crate::bsl_runtime::cover::{
    CoverInputStatus, CoverObservation, CoverPosition, inspect_cover, observe_cover, session_cover,
};
pub use crate::bsl_runtime::{
    InputReading, read_axes as read_session_bsl_axes, read_inputs as read_bsl_inputs,
    set_work_light as set_session_bsl_work_light, step_lift as step_bsl_lift,
};
pub use crate::bsl_runtime::{
    check_stop as check_bsl_stop, read_board_status as read_session_bsl_board_status,
};
use beambench_common::machine::{
    ControllerModel, DiscoveryCandidate, DiscoveryPhase, DiscoveryScanState, DiscoveryTcpTarget,
    DiscoveryUsbTarget, TransportKind,
};
use beambench_common::{ControllerDriverId, ControllerSelection};
use beambench_core::{MachineConnectionPreference, MachineProfile};
use beambench_discovery::{DiscoveryRequest, completed_scan_state};
pub use beambench_galvo::bsl::inspect_usb as inspect_bsl_usb;
pub use beambench_galvo::bsl::sdk::{
    AxisReadback, BoardStatus, WaitOutcome, check_pause as check_bsl_pause,
    read_axis_counters as read_bsl_axes, read_port_levels as read_bsl_ports,
    read_status as read_bsl_board_status, run_wait_job as run_bsl_wait_job,
    status_available as bsl_status_available,
};
pub use beambench_galvo::bsl::work_light::{
    BslWorkLight, configured as bsl_work_light_configured, set_bsl_work_light,
};
use beambench_galvo::usb_identity::{GalvoUsbBoardHint, GalvoUsbIdentity};
use beambench_serial::list_available_ports;
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::ops::profiles;

#[derive(Debug, Clone, Default)]
pub struct StartDiscoveryInput {
    pub tcp_targets: Vec<DiscoveryTcpTarget>,
    pub usb_targets: Vec<DiscoveryUsbTarget>,
}

#[derive(Debug, Clone)]
pub struct BootstrapProfileInput {
    pub candidate_id: String,
    pub profile_name: Option<String>,
    pub activate: bool,
}

fn bsl_usb_candidate(board: GalvoUsbIdentity) -> Option<DiscoveryCandidate> {
    bsl_candidate_with_sdk(board, bsl_status_available())
}

/// `can_read` is true where this computer can read the controller's status
/// directly over USB.
fn bsl_candidate_with_sdk(board: GalvoUsbIdentity, can_read: bool) -> Option<DiscoveryCandidate> {
    let identification_only = board.hint == GalvoUsbBoardHint::BslIdentificationOnly;
    if !identification_only && board.hint != GalvoUsbBoardHint::Bsl {
        return None;
    }
    let can_monitor = can_read && board.is_bsl_board() && !board.port_numbers.is_empty();
    let status = board.summary_line();
    let mut candidate = beambench_discovery::candidate_from_usb(&DiscoveryUsbTarget {
        device_path: board.port_path(),
        manufacturer: board.manufacturer,
        product: board.product,
    });
    candidate.identity.display_name = format!(
        "BSL-family USB device ({:04x}:{:04x})",
        board.vendor_id, board.product_id
    );
    candidate.identity.vendor_id = Some(board.vendor_id);
    candidate.identity.product_id = Some(board.product_id);
    // The USB identifier is shared. It cannot identify a galvo laser model or
    // supply machine settings for a physical profile.
    candidate.status_text = status;
    if identification_only {
        candidate.unsupported_reason = Some(
            "Diagnostics only. This board needs a verified UV pulse, lens and lift configuration. Live control is unavailable.".into()
        );
    } else if can_monitor {
        candidate.controller_family = beambench_common::machine::ControllerFamily::Galvo;
        candidate.controller_model = ControllerModel::Bsl;
        candidate.product_tier =
            Some(beambench_common::machine::ControllerProductTier::Experimental);
        candidate.evidence_state =
            Some(beambench_common::machine::ControllerEvidenceState::HardwareObserved);
        candidate.identity.display_name = "BSL galvo laser (USB)".into();
        candidate.unsupported_reason = None;
        candidate.confidence = 1.0;
    } else {
        candidate.unsupported_reason =
            Some("USB identification only. Live BSL control is unavailable.".into());
    }
    Some(candidate)
}

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

pub fn get_discovery_state(ctx: &ServiceContext) -> ServiceResult<DiscoveryScanState> {
    let guard = ctx
        .discovery_state
        .lock()
        .map_err(|e| lock_err("discovery_state", e))?;
    Ok(guard.clone())
}

pub fn cancel_discovery(ctx: &ServiceContext) -> ServiceResult<DiscoveryScanState> {
    let state = {
        let mut guard = ctx
            .discovery_state
            .lock()
            .map_err(|e| lock_err("discovery_state", e))?;
        guard.phase = DiscoveryPhase::Cancelled;
        guard.status_text = "Waiting for connection...".to_string();
        guard.completed_at = Some(crate::events::timestamp());
        guard.clone()
    };
    ctx.emit_event(
        "machine.discovery.cancelled",
        json!({
            "phase": state.phase,
            "status_text": state.status_text,
        }),
    );
    Ok(state)
}

pub fn start_discovery(
    ctx: &ServiceContext,
    input: StartDiscoveryInput,
) -> ServiceResult<DiscoveryScanState> {
    let started_at = crate::events::timestamp();
    {
        let mut guard = ctx
            .discovery_state
            .lock()
            .map_err(|e| lock_err("discovery_state", e))?;
        *guard = DiscoveryScanState {
            phase: DiscoveryPhase::Scanning,
            status_text: "Waiting for connection...".to_string(),
            candidates: Vec::new(),
            scanned_serial_count: 0,
            scanned_tcp_count: input.tcp_targets.len(),
            scanned_usb_count: input.usb_targets.len(),
            started_at: Some(started_at.clone()),
            completed_at: None,
        };
    }
    ctx.emit_event(
        "machine.discovery.started",
        json!({
            "status_text": "Waiting for connection...",
        }),
    );

    let ports = match list_available_ports() {
        Ok(ports) => {
            ctx.push_connection_event(
                "port_scan",
                None,
                None,
                Some(format!("Discovery detected {} serial ports", ports.len())),
                None,
            );
            ports
        }
        Err(error) => {
            let message = error.to_string();
            ctx.push_connection_event("port_scan_failed", None, None, None, Some(message.clone()));
            return Err(ServiceError::machine(message));
        }
    };
    ctx.emit_event(
        "machine.discovery.progress",
        json!({
            "serial_ports": ports.len(),
            "tcp_targets": input.tcp_targets.len(),
            "usb_targets": input.usb_targets.len(),
        }),
    );

    let listing = super::usb_identity_diagnostics::current_listing();
    let (observed_usb, usb_error) = match listing {
        Ok(boards) => (
            boards.into_iter().filter_map(bsl_usb_candidate).collect(),
            None,
        ),
        Err(error) => (Vec::new(), Some(error)),
    };
    let request = DiscoveryRequest {
        tcp_targets: input.tcp_targets,
        usb_targets: input.usb_targets,
        observed_usb,
    };
    let mut state = completed_scan_state(&ports, &request, Some(started_at));
    if let Some(error) = usb_error {
        ctx.push_connection_event("usb_scan_failed", None, None, None, Some(error.clone()));
        state
            .status_text
            .push_str(&format!(" (USB scan failed: {error})"));
    }

    let mut targets = std::collections::HashMap::new();
    for candidate in &state.candidates {
        if let Ok(port) = e3_port(candidate)
            && let Ok(target) = beambench_galvo::bsl::native::identify_e3(port)
        {
            targets.insert(candidate.id.clone(), target);
        }
        ctx.emit_event(
            "machine.discovery.candidate_found",
            json!({
                "candidate": candidate,
            }),
        );
    }

    {
        let mut guard = ctx
            .discovery_state
            .lock()
            .map_err(|e| lock_err("discovery_state", e))?;
        *ctx.e3_targets
            .lock()
            .map_err(|e| lock_err("e3_targets", e))? = targets;
        *guard = state.clone();
    }
    ctx.emit_event(
        "machine.discovery.completed",
        json!({
            "candidate_count": state.candidates.len(),
            "status_text": state.status_text,
        }),
    );
    Ok(state)
}

pub use beambench_galvo::bsl::{
    lens_model::{LensInspection, inspect_e3_lens},
    native::e3,
};

fn e3_port(candidate: &DiscoveryCandidate) -> Result<&str, String> {
    let id = &candidate.identity;
    if candidate.transport_kind == TransportKind::UsbPacket
        && candidate.controller_model == ControllerModel::Unknown
        && (id.vendor_id, id.product_id) == (Some(0x7580), Some(0x0101))
        && id.product.as_deref() == Some("BSL-LASER")
        && let Some(port) = id.usb_path.as_deref().filter(|p| !p.trim().is_empty())
    {
        return Ok(port);
    }
    Err("Select the E3 board in a new USB scan.".into())
}

/// The UI supplies a scan ID, never an arbitrary port or command.
pub fn read_e3_status(ctx: &ServiceContext, candidate_id: &str) -> Result<e3::Status, String> {
    // A missing or unrelated candidate supplies no evidence about an E3.
    let candidate = find_candidate(ctx, candidate_id).map_err(String::from)?;
    let port = e3_port(&candidate)?;
    let result = poll_e3(ctx, candidate_id, port);
    record_e3_status(ctx, &result);
    result.map_err(|(_, detail)| detail)
}

fn poll_e3(ctx: &ServiceContext, candidate_id: &str, port: &str) -> e3::StatusResult {
    use e3::Failure;
    let busy = || {
        (
            Failure::Busy,
            "Disconnect the active machine and wait for connection changes to finish.".into(),
        )
    };
    let rescan = || {
        (
            Failure::Rescan,
            "The E3 scan is out of date. Scan again.".into(),
        )
    };
    let _gate = ctx
        .controller_connection_gate
        .try_lock()
        .map_err(|_| busy())?;
    let target = ctx
        .e3_targets
        .lock()
        .map_err(|_| rescan())?
        .get(candidate_id)
        .cloned()
        .ok_or_else(rescan)?;
    if ctx.session.try_lock().map_err(|_| busy())?.is_some()
        || ctx
            .pending_controller_connection
            .try_lock()
            .map_err(|_| busy())?
            .is_some()
        || ctx.job.try_lock().map_err(|_| busy())?.is_some()
    {
        return Err(busy());
    }
    beambench_galvo::bsl::native::read_e3_status(port, &target)
}

fn record_e3_status(ctx: &ServiceContext, result: &e3::StatusResult) {
    use e3::Failure;
    let (stage, message, failure) = match result {
        Ok(status) => (
            "e3_status",
            Some(format!(
                "E3 activity={} flag={} buffer=0x{:04x}",
                status.activity, status.flag, status.buffer_word
            )),
            None,
        ),
        Err((Failure::Rescan, _)) => (
            "e3_rescan",
            Some("Scan again before reading E3 status.".into()),
            None,
        ),
        Err((Failure::Busy, _)) => (
            "e3_busy",
            Some("E3 status read blocked by controller activity.".into()),
            None,
        ),
        Err((kind, _)) => {
            let category = match kind {
                Failure::Open => ("e3_open_failed", "E3 USB open failed."),
                Failure::Drain => ("e3_drain_failed", "E3 USB input did not settle."),
                Failure::Write => ("e3_write_failed", "E3 status request failed."),
                Failure::Read => ("e3_read_failed", "E3 status read failed."),
                Failure::Reply => ("e3_invalid_reply", "Unexpected E3 status reply."),
                Failure::Busy | Failure::Rescan => unreachable!(),
            };
            ("e3_status_failed", None, Some(category))
        }
    };
    ctx.push_connection_event_entry(beambench_common::feedback::DiagnosticConnectionEvent {
        ts: chrono::Utc::now().to_rfc3339(),
        stage: stage.into(),
        port_name: None,
        baud_rate: None,
        transport_kind: Some("usb".into()),
        vendor_id: Some("0x7580".into()),
        product_id: Some("0x0101".into()),
        usb_driver: None,
        message,
        error_code: failure.map(|(code, _)| code.into()),
        error: failure.map(|(_, text)| text.into()),
    });
}

pub fn find_candidate(
    ctx: &ServiceContext,
    candidate_id: &str,
) -> ServiceResult<DiscoveryCandidate> {
    let guard = ctx
        .discovery_state
        .lock()
        .map_err(|e| lock_err("discovery_state", e))?;
    guard
        .candidates
        .iter()
        .find(|c| c.id == candidate_id)
        .cloned()
        .ok_or_else(|| ServiceError::not_found("Discovery candidate not found"))
}

fn firmware_type_for_model(model: ControllerModel) -> String {
    match model {
        ControllerModel::Unknown => "unknown",
        ControllerModel::Grbl => "grbl",
        ControllerModel::FluidNc => "fluid_nc",
        ControllerModel::GrblHal => "grbl_hal",
        ControllerModel::LaserPecker => "laser_pecker",
        ControllerModel::XToolM1 => "xtool_m1",
        ControllerModel::XToolD1 | ControllerModel::XToolD1Pro => "xtool_d1",
        ControllerModel::XToolV2 => "xtool_v2",
        ControllerModel::Marlin => "marlin",
        ControllerModel::Snapmaker => "snapmaker",
        ControllerModel::Smoothieware => "smoothieware",
        ControllerModel::Ruida => "ruida",
        ControllerModel::LihuiyuM2Nano => "lihuiyu_m2_nano",
        ControllerModel::Trocen => "trocen",
        ControllerModel::Topwisdom => "topwisdom",
        ControllerModel::Ezcad2 => "ezcad2",
        ControllerModel::Ezcad2Lite => "ezcad2_lite",
        ControllerModel::Bsl => "bsl",
        ControllerModel::JczLmc => "jcz_lmc",
        ControllerModel::AliencellWifi => "aliencell_wifi",
    }
    .to_string()
}

fn stable_profile_name(display_name: &str) -> String {
    let trimmed = display_name.trim();
    if let Some((name, suffix)) = trimmed.rsplit_once(" (COM")
        && let Some(port_number) = suffix.strip_suffix(')')
        && !port_number.is_empty()
        && port_number
            .chars()
            .all(|character| character.is_ascii_digit())
    {
        return name.trim().to_owned();
    }
    trimmed.to_owned()
}

fn controller_selection_for_model(model: ControllerModel) -> ControllerSelection {
    let driver = match model {
        ControllerModel::Grbl => ControllerDriverId::Grbl,
        ControllerModel::FluidNc => ControllerDriverId::FluidNc,
        ControllerModel::GrblHal => ControllerDriverId::GrblHal,
        ControllerModel::LaserPecker => ControllerDriverId::LaserPecker,
        ControllerModel::XToolM1 => ControllerDriverId::XToolM1,
        ControllerModel::XToolD1 | ControllerModel::XToolD1Pro => ControllerDriverId::XToolD1,
        ControllerModel::XToolV2 => ControllerDriverId::XToolV2,
        ControllerModel::Marlin => ControllerDriverId::Marlin,
        ControllerModel::Snapmaker => ControllerDriverId::Snapmaker,
        ControllerModel::Smoothieware => ControllerDriverId::Smoothieware,
        ControllerModel::Ruida => ControllerDriverId::Ruida,
        ControllerModel::LihuiyuM2Nano => ControllerDriverId::Lihuiyu,
        ControllerModel::AliencellWifi => ControllerDriverId::AliencellWifi,
        ControllerModel::Unknown
        | ControllerModel::Trocen
        | ControllerModel::Topwisdom
        | ControllerModel::Ezcad2
        | ControllerModel::Ezcad2Lite
        | ControllerModel::Bsl
        // A galvo board is only ever connected by explicit choice.
        | ControllerModel::JczLmc => return ControllerSelection::AutoDetect,
    };
    ControllerSelection::KnownDriver { driver }
}

fn connection_preference_for_candidate(
    candidate: &DiscoveryCandidate,
) -> Option<MachineConnectionPreference> {
    let controller_selection = controller_selection_for_model(candidate.controller_model);
    match candidate.transport_kind {
        TransportKind::Serial => candidate.identity.port_name.as_ref().map(|port_name| {
            MachineConnectionPreference::Serial {
                port_name: port_name.clone(),
                baud_rate: 115_200,
                controller_selection,
            }
        }),
        TransportKind::Tcp | TransportKind::Udp => {
            let port = match candidate.transport_kind {
                TransportKind::Tcp => candidate.identity.tcp_port,
                TransportKind::Udp => candidate.identity.udp_port,
                _ => None,
            };
            candidate
                .identity
                .host
                .as_ref()
                .zip(port)
                .map(|(host, port)| MachineConnectionPreference::Network {
                    host: host.clone(),
                    port,
                    controller_selection,
                })
        }
        TransportKind::UsbPacket => None,
    }
}

pub fn bootstrap_profile(
    ctx: &ServiceContext,
    input: BootstrapProfileInput,
) -> ServiceResult<MachineProfile> {
    let candidate = find_candidate(ctx, &input.candidate_id)?;
    if candidate.transport_kind == TransportKind::UsbPacket
        && let (Some(vid), Some(pid)) =
            (candidate.identity.vendor_id, candidate.identity.product_id)
        && beambench_galvo::usb_identity::classify_usb_id(vid, pid)
            == Some(GalvoUsbBoardHint::BslIdentificationOnly)
    {
        return Err(ServiceError::invalid_state(
            "This USB board supports identification only. Select a layout preset manually.",
        ));
    }
    let profile_name = input
        .profile_name
        .unwrap_or_else(|| stable_profile_name(&candidate.identity.display_name));
    // A USB descriptor identifies the controller family; the local Area
    // settings describe the lens fitted to this machine.
    let (bed_width_mm, bed_height_mm) = if candidate.controller_model == ControllerModel::Bsl
        && let Some(path) = std::env::var_os("BEAMBENCH_BSL_AREA_PROFILE")
    {
        let grids = super::bsl_calibration::read_source_grids(std::path::Path::new(&path))?;
        let field = grids.work_area_mm();
        (field, field)
    } else if candidate.controller_family == beambench_common::machine::ControllerFamily::Galvo {
        (110.0, 110.0)
    } else {
        (400.0, 300.0)
    };
    let profile_notes = if candidate.controller_model == ControllerModel::Unknown {
        let transport_label = match candidate.transport_kind {
            TransportKind::Serial => "serial",
            TransportKind::Tcp => "tcp",
            TransportKind::Udp => "udp",
            TransportKind::UsbPacket => "USB",
        };
        format!(
            "Draft profile from unverified {} target '{}'. Review all machine settings before use.",
            transport_label, candidate.identity.display_name
        )
    } else {
        format!(
            "Bootstrapped from {} via {:?}",
            candidate.identity.display_name, candidate.transport_kind
        )
    };
    let profile = profiles::save_profile(
        ctx,
        profiles::SaveProfileInput {
            profile_id: None,
            name: profile_name,
            preset_id: None,
            preset_version: None,
            bed_width_mm,
            bed_height_mm,
            max_speed_mm_min: match candidate.controller_model {
                ControllerModel::Ezcad2 | ControllerModel::Ezcad2Lite => 12000.0,
                ControllerModel::Bsl => beambench_core::machine_profile::BSL_MAX_SPEED_MM_MIN,
                _ => 6000.0,
            },
            acceleration_mm_s2: 0.0,
            grbl_use_controller_bed: candidate.controller_model == ControllerModel::Grbl,
            exhaust_direction: None,
            junction_deviation_mm: None,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: candidate.capabilities.can_home,
            home_on_connect: false,
            default_baud_rate: 115200,
            firmware_type: firmware_type_for_model(candidate.controller_model),
            notes: profile_notes,
            connection_preference: connection_preference_for_candidate(&candidate),
            selected_camera_id: None,
            selected_camera_name: None,
            camera_calibration: None,
            camera_alignment: None,
            origin: beambench_core::WorkspaceOrigin::default(),
            laser_offset_x: 0.0,
            laser_offset_y: 0.0,
            enable_laser_offset: false,
            swap_xy: false,
            job_checklist: false,
            frame_continuously: matches!(
                candidate.controller_model,
                ControllerModel::Bsl
                    | ControllerModel::JczLmc
                    | ControllerModel::Ezcad2
                    | ControllerModel::Ezcad2Lite
            ),
            laser_on_when_framing: false,
            tab_pulse_width_ms: 0.0,
            cnc_machine: false,
            use_constant_power: false,
            emit_s_every_g1: false,
            grbl_raster_clustering: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: "M7".to_string(),
            air_assist_off_gcode: "M9".to_string(),
            air_assist_on_delay_ms: 0,
            job_header_gcode: String::new(),
            job_footer_gcode: String::new(),
            transfer_mode: beambench_core::TransferMode::Buffered,
            serial_dtr_mode: beambench_core::SerialDtrMode::Auto,
            grbl_jog_mode: beambench_core::GrblJogMode::Auto,
            preferred_default_origin: None,
            scanning_offsets: Vec::new(),
            enable_scanning_offset: false,
            dot_width_mm: 0.0,
            enable_dot_width: false,
            supports_z_moves: false,
            z_move_feed_mm_min: 300.0,
            z_mode: beambench_core::ZAxisMode::default(),
            z_reverse_direction: false,
            optimize_z_moves: false,
            ruida_table_axis: beambench_core::RuidaTableAxis::Disabled,
            ruida_magic_key: None,
            ruida_two_tubes: false,
            ruida_head2_offset_x_mm: 0.,
            ruida_head2_offset_y_mm: 0.,
            ruida_rotary_axis: beambench_core::RuidaRotaryAxis::Y,
            ruida_rotary_steps_per_rotation: 10_000,
            marlin_laser_command_mode: beambench_core::MarlinLaserCommandMode::Standard,
            enable_laser_fire_button: false,
            default_fire_power_percent: 1.0,
            speed_time_unit: None,
            quality_test_settings: Default::default(),
            rotary_enabled: false,
            rotary_type: beambench_core::RotaryType::Roller,
            rotary_axis: beambench_core::RotaryAxis::Y,
            rotary_mm_per_rotation: 50.0,
            rotary_roller_diameter_mm: 16.0,
            rotary_object_diameter_mm: 75.0,
            rotary_reverse_direction: false,
            galvo_rotary_steps_per_rotation: None,
            galvo_rotary_strip_width_mm: None,
            galvo_rotary_front_to_back: None,
            galvo_rotary_overlap_mm: 0.0,
            galvo_rotary_run_whole_shapes: false,
            galvo_rotary_max_shape_size_mm: 0.0,
            galvo_z_axis: None,
            mirror_distance_mm: None,
            gcode_sources: Vec::new(),
            custom_gcode_dialect: None,
        },
    )?;
    if input.activate {
        profiles::set_active_profile(ctx, Some(profile.id))?;
    }
    ctx.emit_event(
        "profile.bootstrap.completed",
        json!({
            "candidate_id": input.candidate_id,
            "profile_id": profile.id,
            "activated": input.activate,
        }),
    );
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::machine::{ControllerFamily, MachineConnectionTarget, PortInfo};

    #[test]
    fn e3_diagnostics_preserve_raw_values_and_redact_usb_failures() {
        let ctx = ServiceContext::new();
        record_e3_status(
            &ctx,
            &Ok(e3::Status {
                activity: 3,
                flag: 0,
                buffer_word: 0x7ff1,
            }),
        );
        record_e3_status(&ctx, &Err((e3::Failure::Read, "private-device-id".into())));
        let events = ctx.recent_connection_events();
        assert!(events[0].error.is_none() && events[0].error_code.is_none());
        assert_eq!(
            events[0].message.as_deref(),
            Some("E3 activity=3 flag=0 buffer=0x7ff1")
        );
        assert_eq!(events[1].error_code.as_deref(), Some("e3_read_failed"));
        assert!(events[1].error.is_some() && events[1].port_name.is_none());
        assert!(
            !serde_json::to_string(&events)
                .unwrap()
                .contains("private-device-id")
        );
    }

    #[test]
    fn observed_bsl_usb_is_visible_without_enabling_machine_actions() {
        let mut board = GalvoUsbIdentity {
            vendor_id: 0x04b4,
            product_id: 0x1004,
            usb_version: None,
            device_version: None,
            hint: GalvoUsbBoardHint::Bsl,
            manufacturer: None,
            product: None,
            device_class: 0,
            device_subclass: 0,
            device_protocol: 0,
            interfaces: vec![],
            bus_id: "test".into(),
            port_numbers: vec![3, 2],
            driver: Some("CYUSB3".into()),
        };
        let observed_usb = vec![bsl_candidate_with_sdk(board.clone(), false).unwrap()];
        let state = completed_scan_state(
            &[],
            &DiscoveryRequest {
                observed_usb,
                ..Default::default()
            },
            None,
        );
        assert_eq!(state.scanned_usb_count, 1);
        let candidate = &state.candidates[0];
        assert_eq!(candidate.identity.vendor_id, Some(0x04b4));
        assert_eq!(candidate.identity.product_id, Some(0x1004));
        assert_eq!(candidate.controller_model, ControllerModel::Unknown);
        assert_eq!(
            candidate.capabilities,
            beambench_common::machine::DeviceCapabilities::disabled()
        );
        assert!(candidate.unsupported_reason.is_some());
        assert!(connection_preference_for_candidate(candidate).is_none());
        assert!(candidate.status_text.contains("CYUSB3"));
        board.product = Some("SEA-LASER".into());
        assert!(
            bsl_candidate_with_sdk(board.clone(), false)
                .unwrap()
                .unsupported_reason
                .is_some()
        );
        let monitor = bsl_candidate_with_sdk(board.clone(), true).unwrap();
        assert_eq!(monitor.controller_model, ControllerModel::Bsl);
        assert_eq!(monitor.controller_family, ControllerFamily::Galvo);
        assert_eq!(monitor.identity.usb_path.as_deref(), Some("test / 3.2"));
        assert!(monitor.unsupported_reason.is_none());
        assert_eq!(
            monitor.capabilities,
            beambench_common::machine::DeviceCapabilities::disabled()
        );
        assert!(connection_preference_for_candidate(&monitor).is_none());
        let mut e3 = board.clone();
        e3.vendor_id = 0x7580;
        e3.product_id = 0x0101;
        e3.product = Some("BSL-LASER".into());
        e3.hint = GalvoUsbBoardHint::BslIdentificationOnly;
        let passive = bsl_candidate_with_sdk(e3, true).unwrap();
        assert!(e3_port(&passive).is_ok());
        assert!(e3_port(&monitor).is_err());
        let mut wrong = passive.clone();
        wrong.identity.product = Some("SEA-LASER".into());
        assert!(e3_port(&wrong).is_err());
        assert!(passive.identity.display_name.contains("7580:0101"));
        assert_eq!(passive.controller_model, ControllerModel::Unknown);
        assert!(passive.unsupported_reason.is_some());
        assert!(connection_preference_for_candidate(&passive).is_none());
        let ctx = ServiceContext::new();
        ctx.discovery_state
            .lock()
            .unwrap()
            .candidates
            .push(passive.clone());
        assert!(
            read_e3_status(&ctx, &passive.id)
                .unwrap_err()
                .contains("out of date")
        );
        let events = ctx.recent_connection_events();
        assert_eq!(events.last().unwrap().stage, "e3_rescan");
        assert!(events.last().unwrap().error.is_none());
        assert!(read_e3_status(&ctx, "not-a-device").is_err());
        assert_eq!(ctx.recent_connection_events(), events);
        assert!(
            bootstrap_profile(
                &ctx,
                BootstrapProfileInput {
                    candidate_id: passive.id,
                    profile_name: None,
                    activate: true,
                }
            )
            .is_err()
        );
        assert_eq!(
            passive.capabilities,
            beambench_common::machine::DeviceCapabilities::disabled()
        );
        board.port_numbers.clear();
        assert!(
            bsl_candidate_with_sdk(board.clone(), true)
                .unwrap()
                .unsupported_reason
                .is_some()
        );
        board.hint = GalvoUsbBoardHint::UnprogrammedFx2;
        board.product_id = 0x8613;
        assert!(bsl_usb_candidate(board).is_none());
    }

    #[test]
    fn a_bsl_board_with_another_usb_name_can_be_set_up() {
        let board = GalvoUsbIdentity {
            vendor_id: 0x04b4,
            product_id: 0x1004,
            usb_version: None,
            device_version: None,
            hint: GalvoUsbBoardHint::Bsl,
            manufacturer: None,
            product: Some("OTHER-BSL".into()),
            device_class: 0,
            device_subclass: 0,
            device_protocol: 0,
            interfaces: vec![],
            bus_id: "test".into(),
            port_numbers: vec![3, 2],
            driver: None,
        };
        let candidate = bsl_candidate_with_sdk(board, true).unwrap();
        assert_eq!(candidate.controller_model, ControllerModel::Bsl);
        assert_eq!(candidate.controller_family, ControllerFamily::Galvo);
        assert!(candidate.unsupported_reason.is_none());
        assert_eq!(candidate.identity.display_name, "BSL galvo laser (USB)");
        // What the board calls itself still reaches a bug report.
        assert!(candidate.status_text.contains("OTHER-BSL"));
    }

    #[test]
    fn grbl_family_firmware_type_names_are_stable() {
        assert_eq!(firmware_type_for_model(ControllerModel::Grbl), "grbl");
        assert_eq!(
            firmware_type_for_model(ControllerModel::FluidNc),
            "fluid_nc"
        );
        assert_eq!(
            firmware_type_for_model(ControllerModel::GrblHal),
            "grbl_hal"
        );
        assert_eq!(firmware_type_for_model(ControllerModel::Marlin), "marlin");
        assert_eq!(
            firmware_type_for_model(ControllerModel::Snapmaker),
            "snapmaker"
        );
        assert_eq!(
            firmware_type_for_model(ControllerModel::Smoothieware),
            "smoothieware"
        );
    }

    #[test]
    fn generated_profile_name_does_not_embed_a_renumbered_windows_port() {
        assert_eq!(
            stable_profile_name("USB-SERIAL CH340 (COM7)"),
            "USB-SERIAL CH340"
        );
        assert_eq!(
            stable_profile_name("Ortur Laser Master 3"),
            "Ortur Laser Master 3"
        );
    }

    #[test]
    fn bootstrap_profile_from_discovery_candidate() {
        let ctx = ServiceContext::new();
        let state = start_discovery(
            &ctx,
            StartDiscoveryInput {
                tcp_targets: vec![DiscoveryTcpTarget {
                    host: "192.168.0.20".to_string(),
                    port: 50200,
                    label: Some("Ruida".to_string()),
                }],
                usb_targets: vec![],
            },
        )
        .unwrap();
        let candidate = state
            .candidates
            .iter()
            .find(|candidate| candidate.identity.host.as_deref() == Some("192.168.0.20"))
            .cloned()
            .expect("expected TCP candidate");
        assert_eq!(candidate.controller_family, ControllerFamily::Unknown);
        assert_eq!(candidate.controller_model, ControllerModel::Unknown);
        assert_eq!(
            candidate.product_tier,
            Some(beambench_common::machine::ControllerProductTier::Unavailable)
        );
        assert!(candidate.unsupported_reason.is_some());
        let profile = bootstrap_profile(
            &ctx,
            BootstrapProfileInput {
                candidate_id: candidate.id,
                profile_name: None,
                activate: true,
            },
        )
        .unwrap();
        assert_eq!(profile.firmware_type, "unknown");
        assert!(!profile.homing_enabled);
        assert_eq!(
            profile.connection_preference,
            Some(MachineConnectionPreference::Network {
                host: "192.168.0.20".to_string(),
                port: 50200,
                controller_selection: ControllerSelection::AutoDetect,
            })
        );
        assert!(
            profile
                .notes
                .contains("Draft profile from unverified tcp target")
        );
        assert_eq!(
            profiles::get_active_profile_id(&ctx).unwrap(),
            Some(profile.id)
        );
    }

    #[test]
    fn generated_passive_candidate_is_rejected_before_session_creation() {
        let candidate = beambench_discovery::candidate_from_serial(&PortInfo {
            port_name: "/dev/tty.test".to_string(),
            description: "GRBL Controller".to_string(),
            manufacturer: "Test Vendor".to_string(),
            vid: Some(0x1234),
            pid: Some(0x5678),
        });
        let candidate_id = candidate.id.clone();
        let expected_reason = candidate
            .unsupported_reason
            .clone()
            .expect("passive candidate must explain why it is unavailable");
        let ctx = ServiceContext::new();
        ctx.discovery_state.lock().unwrap().candidates = vec![candidate];
        let mut events = ctx.events.subscribe();

        let error = crate::ops::machine::connect_machine(
            &ctx,
            crate::ops::machine::ConnectMachineInput {
                target: MachineConnectionTarget::DiscoveryCandidate { candidate_id },
            },
        )
        .unwrap_err();

        assert_eq!(error.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(error.message.contains(&expected_reason));
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
        while let Ok(raw) = events.try_recv() {
            let event: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_ne!(event["type"].as_str(), Some("machine.connected"));
        }
    }
}
