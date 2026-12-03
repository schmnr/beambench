//! The JCZ galvo backend through the same service calls the product uses:
//! connect, frame, stop, start and reset, against the virtual board.

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::{
    ControllerDriverId, ControllerEvidenceState, ControllerModel, ControllerProductTier, JobState,
    TransportKind,
};
use beambench_core::galvo::{GALVO_FIRST_MARK_POWER_CAP_PERCENT, GalvoFirstUseRecord};
use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
use beambench_core::project::Project;
use beambench_core::{AppSettings, MachineProfile};
use beambench_galvo::jcz::VirtualLmcBoard;
use beambench_galvo::jcz::protocol::{SingleCommand, fiber_current};

use super::*;
use crate::jcz_runtime::test_support::{SharedBoard, virtual_device};
use crate::jcz_runtime::{DRY_RUN_REQUIRED, FIRST_USE_ACKNOWLEDGEMENT_REQUIRED};
use crate::ops::galvo_first_use::{
    get_galvo_first_use_status, reset_galvo_first_use_checks, stored_record,
};
use crate::test_support::PersistTestGuard;

const LAYER_POWER_PERCENT: f64 = 80.0;

fn settings_with_galvo_profile() -> AppSettings {
    let profile = MachineProfile {
        bed_width_mm: 100.0,
        bed_height_mm: 100.0,
        ..MachineProfile::default()
    };
    AppSettings {
        active_profile_id: Some(profile.id),
        machine_profiles: vec![profile],
        ..AppSettings::default()
    }
}

fn options(acknowledged: bool) -> GalvoConnectionOptions {
    GalvoConnectionOptions {
        source_kind: Some(GalvoSourceKind::Fiber),
        first_use_acknowledged: acknowledged,
        ..GalvoConnectionOptions::default()
    }
}

fn connect(
    ctx: &ServiceContext,
    board: &SharedBoard,
    acknowledged: bool,
) -> ServiceResult<ControllerConnectionResult> {
    let options = options(acknowledged);
    let galvo = jcz_galvo_settings(&active_profile(ctx)?, &options)?;
    finish_jcz_usb_connection(ctx, board.clone(), virtual_device(), galvo, &options)
}

fn load_rectangle_project(ctx: &ServiceContext) {
    let mut project = Project::new("Galvo first use");
    // The project workspace follows the machine profile, as in the app.
    project.workspace.bed_width_mm = 100.0;
    project.workspace.bed_height_mm = 100.0;
    let layer_id = project.ensure_default_layer();
    for layer in &mut project.layers {
        layer.primary_entry_mut().power_percent = LAYER_POWER_PERCENT;
    }
    project.add_object(ProjectObject::new(
        "Rect",
        layer_id,
        Bounds::new(Point2D::new(30.0, 30.0), Point2D::new(60.0, 60.0)),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: 30.0,
            height: 30.0,
            corner_radius: 0.0,
        },
    ));
    *ctx.project.lock().unwrap() = Some(project);
}

fn run_to_end(ctx: &ServiceContext) -> JobState {
    for _ in 0..20_000 {
        match tick_job(ctx).unwrap() {
            Some(progress)
                if matches!(
                    progress.state,
                    JobState::Completed | JobState::Failed | JobState::Cancelled
                ) =>
            {
                return progress.state;
            }
            Some(_) => {}
            None => panic!("the job disappeared before it finished"),
        }
    }
    panic!("the job did not finish");
}

fn frame(ctx: &ServiceContext) -> JobProgress {
    frame_job(ctx, "rectangular", &[], false, None).unwrap()
}

#[test]
fn a_board_asks_for_the_first_use_warning_once_and_other_boards_ask_again() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());

    // Not accepted: refused, and the board saw the identity questions only.
    let board = SharedBoard::new();
    let refused = connect(&ctx, &board, false).unwrap_err();
    assert!(
        refused.message.contains(FIRST_USE_ACKNOWLEDGEMENT_REQUIRED),
        "{}",
        refused.message
    );
    assert!(ctx.session.lock().unwrap().is_none());
    assert_eq!(
        board.with(|board| board
            .singles()
            .iter()
            .map(|(command, _)| *command)
            .collect::<Vec<_>>()),
        vec![SingleCommand::GetSerialNo, SingleCommand::GetVersion]
    );
    assert!(ctx.settings.lock().unwrap().galvo_first_use.is_empty());

    // Accepted: connected, visibly Experimental and software-tested only.
    let result = connect(&ctx, &board, true).unwrap();
    let ControllerConnectionResult::Connected { choice, .. } = result else {
        panic!("an explicit galvo selection connects directly");
    };
    assert_eq!(choice.driver, ControllerDriverId::JczGalvo);
    assert!(choice.requires_experimental_mode);
    let state = runtime_state(&ctx).unwrap();
    assert_eq!(state.controller_model, Some(ControllerModel::JczLmc));
    assert_eq!(state.transport_kind, Some(TransportKind::UsbPacket));
    assert_eq!(
        state.product_tier,
        Some(ControllerProductTier::Experimental)
    );
    assert_eq!(
        state.evidence_state,
        Some(ControllerEvidenceState::Emulated)
    );
    let capabilities = state.capabilities.unwrap();
    assert!(capabilities.can_frame && capabilities.can_run_job);
    assert!(!capabilities.can_jog && !capabilities.can_home && !capabilities.can_manual_fire);
    assert!(board.with(|board| board.is_dark()));
    disconnect_machine(&ctx).unwrap();

    // The same board again, after the app restarted: no second warning.
    let restarted = ServiceContext::new();
    assert!(connect(&restarted, &SharedBoard::new(), false).is_ok());
    disconnect_machine(&restarted).unwrap();

    // Another board has its own record and asks.
    let other = SharedBoard(std::sync::Arc::new(std::sync::Mutex::new(
        VirtualLmcBoard::with_serial([0x1111, 0x2222, 0x3333]),
    )));
    let refused = connect(&restarted, &other, false).unwrap_err();
    assert!(
        refused.message.contains(FIRST_USE_ACKNOWLEDGEMENT_REQUIRED),
        "{}",
        refused.message
    );
}

#[test]
fn the_source_is_never_assumed() {
    let profile = MachineProfile::default();
    let error = jcz_galvo_settings(&profile, &GalvoConnectionOptions::default()).unwrap_err();
    assert!(error.message.contains("laser source"), "{}", error.message);
    let diode = GalvoConnectionOptions {
        source_kind: Some(GalvoSourceKind::Diode),
        ..GalvoConnectionOptions::default()
    };
    assert!(jcz_galvo_settings(&profile, &diode).is_err());
}

#[test]
fn the_dry_run_gates_start_and_the_first_mark_is_limited() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    // Start is refused before the dry run, and nothing is marked.
    let refused = start_job(&ctx).unwrap_err();
    let details = refused.details.clone().unwrap_or_default().to_string();
    assert!(details.contains(DRY_RUN_REQUIRED), "{details}");
    assert!(board.with(|board| board.marks().is_empty()));

    // One pointer frame to its end.
    frame(&ctx);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let status = get_galvo_first_use_status(&ctx).unwrap();
    assert!(status.board_connected && status.pointer_frame_completed);
    assert!(!status.dry_run_complete);
    assert!(start_job(&ctx).is_err());

    // One Stop while framing.
    frame(&ctx);
    tick_job(&ctx).unwrap();
    cancel_job(&ctx).unwrap();
    let status = get_galvo_first_use_status(&ctx).unwrap();
    assert!(status.dry_run_complete);
    assert_eq!(
        status.power_cap_percent,
        Some(GALVO_FIRST_MARK_POWER_CAP_PERCENT)
    );
    // Framing never opened the source or marked anything.
    assert!(board.with(|board| board.marks().is_empty()));
    assert!(board.with(|board| board.is_dark()));

    // The first mark runs with its power limited.
    assert_eq!(start_job(&ctx).unwrap().state, JobState::Running);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let first = board.with(|board| board.marks().to_vec());
    assert!(!first.is_empty());
    assert!(
        first
            .iter()
            .all(|mark| mark.current == Some(fiber_current(GALVO_FIRST_MARK_POWER_CAP_PERCENT)))
    );
    assert!(board.with(|board| board.is_dark()));
    let status = get_galvo_first_use_status(&ctx).unwrap();
    assert!(status.first_mark_completed);
    assert_eq!(status.power_cap_percent, None);

    // The limit has lifted by itself.
    start_job(&ctx).unwrap();
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let second = board.with(|board| board.marks()[first.len()..].to_vec());
    assert!(!second.is_empty());
    assert!(
        second
            .iter()
            .all(|mark| mark.current == Some(fiber_current(LAYER_POWER_PERCENT)))
    );
    assert!(board.with(|board| board.is_dark()));

    // All of it is on disk under this board's key, and a restart keeps it.
    let board_key = {
        let session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Jcz(session)) = session.as_ref() else {
            panic!("expected a JCZ session");
        };
        session.board_key().to_owned()
    };
    disconnect_machine(&ctx).unwrap();
    let restarted = ServiceContext::new();
    assert_eq!(
        stored_record(&restarted, &board_key).unwrap(),
        GalvoFirstUseRecord {
            acknowledged: true,
            pointer_frame_completed: true,
            stop_pressed_during_frame: true,
            first_mark_completed: true,
        }
    );
    connect(&restarted, &SharedBoard::new(), false).unwrap();
    load_rectangle_project(&restarted);
    assert_eq!(start_job(&restarted).unwrap().state, JobState::Running);
    cancel_job(&restarted).unwrap();
}

#[test]
fn emergency_stop_while_framing_counts_and_leaves_the_board_dark() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    // An emergency stop with nothing running proves nothing.
    emergency_stop(&ctx).unwrap();
    assert!(
        !get_galvo_first_use_status(&ctx)
            .unwrap()
            .stop_pressed_during_frame
    );

    frame(&ctx);
    tick_job(&ctx).unwrap();
    emergency_stop(&ctx).unwrap();
    assert!(board.with(|board| board.is_dark()));
    let status = get_galvo_first_use_status(&ctx).unwrap();
    assert!(status.stop_pressed_during_frame);
    assert!(!status.pointer_frame_completed);
}

#[test]
fn a_galvo_job_is_advanced_at_the_fast_tick_rate() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    frame(&ctx);

    // Each step is one exchange with the board, so the tick rate is the rate
    // the board is fed at. The slow rate is for controllers that are polled.
    assert_eq!(job_tick_interval(&ctx), Duration::from_millis(5));
}

#[test]
fn a_confirmed_emergency_stop_does_not_clear_a_reconnect_requirement() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);
    frame(&ctx);
    tick_job(&ctx).unwrap();

    // A reply goes missing mid-job: the job fails and asks for a reconnect.
    board.with(|board| board.lose_reply_after(0));
    assert_eq!(run_to_end(&ctx), JobState::Failed);
    assert_eq!(session_state(&ctx).unwrap(), SessionState::Error);

    // The board answers again, so the stop itself is confirmed.
    emergency_stop(&ctx).unwrap();

    assert!(board.with(|board| board.is_dark()));
    assert_eq!(session_state(&ctx).unwrap(), SessionState::Error);
    assert!(frame_job(&ctx, "rectangular", &[], false, None).is_err());
}

#[test]
fn resetting_the_checks_while_connected_brings_all_three_back() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);
    frame(&ctx);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    frame(&ctx);
    tick_job(&ctx).unwrap();
    cancel_job(&ctx).unwrap();
    assert!(get_galvo_first_use_status(&ctx).unwrap().dry_run_complete);

    let status = reset_galvo_first_use_checks(&ctx).unwrap();
    assert!(!status.acknowledged && !status.dry_run_complete);
    assert_eq!(status.remembered_boards, 0);
    assert_eq!(
        status.power_cap_percent,
        Some(GALVO_FIRST_MARK_POWER_CAP_PERCENT)
    );
    // Start is refused again on the board that is still connected.
    assert!(start_job(&ctx).is_err());
    assert!(board.with(|board| board.marks().is_empty()));

    // And the next connection asks for the warning again.
    disconnect_machine(&ctx).unwrap();
    let refused = connect(&ctx, &SharedBoard::new(), false).unwrap_err();
    assert!(
        refused.message.contains(FIRST_USE_ACKNOWLEDGEMENT_REQUIRED),
        "{}",
        refused.message
    );
}

#[test]
fn the_checks_cannot_be_reset_under_a_running_job() {
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);
    frame(&ctx);
    assert!(reset_galvo_first_use_checks(&ctx).is_err());
    cancel_job(&ctx).unwrap();
}

#[test]
fn a_job_outside_absolute_coordinates_is_refused() {
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);
    ctx.project.lock().unwrap().as_mut().unwrap().start_from = StartFromMode::UserOrigin;
    ctx.project.lock().unwrap().as_mut().unwrap().user_origin = Some((10.0, 10.0));
    assert!(frame_job(&ctx, "rectangular", &[], false, None).is_err());
    assert_eq!(board.with(|board| board.jumps()), 0);
}

#[test]
fn the_connection_remembers_the_galvo_setup_on_the_profile() {
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    let options = GalvoConnectionOptions {
        source_kind: Some(GalvoSourceKind::Co2),
        flip_y: true,
        first_use_acknowledged: true,
        ..GalvoConnectionOptions::default()
    };
    let galvo = jcz_galvo_settings(&active_profile(&ctx).unwrap(), &options).unwrap();
    finish_jcz_usb_connection(&ctx, board.clone(), virtual_device(), galvo, &options).unwrap();
    let stored = active_profile(&ctx).unwrap().galvo.unwrap();
    assert!(stored.flip_y && !stored.flip_x && !stored.swap_xy);
    assert_eq!(stored.sources.len(), 1);
    assert_eq!(stored.sources[0].kind, GalvoSourceKind::Co2);
    assert_eq!(
        (stored.field_width_mm, stored.field_height_mm),
        (100.0, 100.0)
    );
}

#[test]
fn an_unreadable_correction_file_stops_the_connection_before_setup() {
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    let options = GalvoConnectionOptions {
        source_kind: Some(GalvoSourceKind::Fiber),
        correction_file: Some("/nonexistent/lens.cor".to_owned()),
        first_use_acknowledged: true,
        ..GalvoConnectionOptions::default()
    };
    let galvo = jcz_galvo_settings(&active_profile(&ctx).unwrap(), &options).unwrap();
    let error = finish_jcz_usb_connection(&ctx, board.clone(), virtual_device(), galvo, &options)
        .unwrap_err();
    assert!(
        error.message.contains("correction file"),
        "{}",
        error.message
    );
    assert!(ctx.session.lock().unwrap().is_none());
    assert_eq!(board.with(|board| board.singles().len()), 2);
}

#[test]
fn a_layer_added_while_a_galvo_board_is_connected_starts_weak() {
    use crate::ops::project::{AddLayerInput, add_layer};

    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    load_rectangle_project(&ctx);
    let input = || AddLayerInput {
        name: "New".to_owned(),
        operation: beambench_core::OperationType::Line,
    };
    let before = add_layer(&ctx, input()).unwrap();
    assert_eq!(before.primary_entry().power_percent, 50.0);

    connect(&ctx, &SharedBoard::new(), true).unwrap();
    let added = add_layer(&ctx, input()).unwrap();
    assert_eq!(
        added.primary_entry().power_percent,
        beambench_core::galvo::GALVO_NEW_LAYER_POWER_PERCENT
    );
    assert_eq!(
        added.primary_entry().speed_mm_min,
        beambench_core::galvo::GALVO_NEW_LAYER_SPEED_MM_MIN
    );
    // Layers that already existed keep what the user set.
    let project = ctx.project.lock().unwrap();
    assert_eq!(
        project.as_ref().unwrap().layers[0]
            .primary_entry()
            .power_percent,
        LAYER_POWER_PERCENT
    );
}
