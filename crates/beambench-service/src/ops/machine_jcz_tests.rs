//! The JCZ galvo backend through the same service calls the product uses:
//! connect, frame, stop, start and reset, against the virtual board.

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::{
    ControllerDriverId, ControllerEvidenceState, ControllerModel, ControllerProductTier, JobState,
    TransportKind,
};
use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
use beambench_core::project::Project;
use beambench_core::{AppSettings, MachineProfile};
use beambench_galvo::jcz::VirtualLmcBoard;
use beambench_galvo::jcz::protocol::{SingleCommand, fiber_current};

use super::*;
use crate::jcz_runtime::FIRST_USE_ACKNOWLEDGEMENT_REQUIRED;
use crate::jcz_runtime::test_support::{SharedBoard, virtual_device};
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
fn a_board_shows_the_notice_once_and_other_boards_show_it_again() {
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

    // Accepted: connected as Beta, software-tested only.
    let result = connect(&ctx, &board, true).unwrap();
    let ControllerConnectionResult::Connected { choice, .. } = result else {
        panic!("an explicit galvo selection connects directly");
    };
    assert_eq!(choice.driver, ControllerDriverId::JczGalvo);
    assert!(!choice.requires_experimental_mode);
    let state = runtime_state(&ctx).unwrap();
    assert_eq!(state.controller_model, Some(ControllerModel::JczLmc));
    assert_eq!(state.transport_kind, Some(TransportKind::UsbPacket));
    assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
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
    let uv = MachineProfile {
        preset_id: Some("commarker_omni_1".into()),
        ..profile
    };
    for kind in [GalvoSourceKind::Fiber, GalvoSourceKind::Co2] {
        let wrong = GalvoConnectionOptions {
            source_kind: Some(kind),
            ..Default::default()
        };
        assert!(jcz_galvo_settings(&uv, &wrong).is_err());
    }
}

#[test]
fn a_mark_starts_without_a_dry_run_and_at_the_power_the_layer_asks_for() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    // The very first job on a board: no frame and no Stop came first.
    assert_eq!(start_job(&ctx).unwrap().state, JobState::Running);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let marks = board.with(|board| board.marks().to_vec());
    assert!(!marks.is_empty());
    // Nothing limits the power: it is what the layer asks for.
    assert!(
        marks
            .iter()
            .all(|mark| mark.current == Some(fiber_current(LAYER_POWER_PERCENT)))
    );
    assert!(board.with(|board| board.is_dark()));

    // Framing still never opens the source or marks anything.
    frame(&ctx);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert_eq!(board.with(|board| board.marks().len()), marks.len());
    assert!(board.with(|board| board.is_dark()));
}

#[test]
fn a_settings_file_from_the_release_with_three_steps_needs_no_new_acceptance() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    let board_key = {
        let session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Jcz(session)) = session.as_ref() else {
            panic!("expected a JCZ session");
        };
        session.board_key().to_owned()
    };
    disconnect_machine(&ctx).unwrap();

    // Rewrite the saved record the way 0.2.47 stored it: notice accepted,
    // dry run and first mark still to do.
    let path = crate::persist::settings_path().unwrap();
    let mut saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    saved["galvo_first_use"]["boards"][&board_key] = json!({
        "acknowledged": true,
        "pointer_frame_completed": false,
        "stop_pressed_during_frame": false,
        "first_mark_completed": false
    });
    std::fs::write(&path, serde_json::to_string_pretty(&saved).unwrap()).unwrap();

    // After the update the board connects without asking and marks at once.
    let updated = ServiceContext::new();
    let board = SharedBoard::new();
    connect(&updated, &board, false).unwrap();
    load_rectangle_project(&updated);
    assert_eq!(start_job(&updated).unwrap().state, JobState::Running);
    assert_eq!(run_to_end(&updated), JobState::Completed);
    assert!(board.with(|board| {
        board
            .marks()
            .iter()
            .all(|mark| mark.current == Some(fiber_current(LAYER_POWER_PERCENT)))
    }));
}

#[test]
fn emergency_stop_while_framing_leaves_the_board_dark() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    frame(&ctx);
    tick_job(&ctx).unwrap();
    emergency_stop(&ctx).unwrap();
    assert!(board.with(|board| board.is_dark()));
    assert!(board.with(|board| board.marks().is_empty()));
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
    ctx.galvo_io.lock().unwrap().armed = true;
    board.with(|board| board.lose_reply_after(0));
    assert_eq!(run_to_end(&ctx), JobState::Failed);
    assert!(!ctx.galvo_io.lock().unwrap().armed);
    assert_eq!(session_state(&ctx).unwrap(), SessionState::Error);

    // The board answers again, so the stop itself is confirmed.
    emergency_stop(&ctx).unwrap();

    assert!(board.with(|board| board.is_dark()));
    assert_eq!(session_state(&ctx).unwrap(), SessionState::Error);
    assert!(frame_job(&ctx, "rectangular", &[], false, None).is_err());
    enable_galvo_rotary(&ctx, 10.);
    assert!(
        frame_galvo_rotary_centerline(&ctx, ctx.emergency_stop_generation.load(Ordering::Acquire))
            .is_err()
    );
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

fn frequency_material_test(cell_mm: f64) -> beambench_core::QualityTestRequest {
    use beambench_core::{MaterialTestAxis, MaterialTestAxisParam, MaterialTestSettings};
    let mut settings = MaterialTestSettings {
        x_axis: MaterialTestAxis {
            param: MaterialTestAxisParam::Frequency,
            count: 3,
            min: 20.0,
            max: 60.0,
        },
        y_axis: MaterialTestAxis {
            param: MaterialTestAxisParam::Power,
            count: 2,
            min: 20.0,
            max: 40.0,
        },
        cell_w_mm: cell_mm,
        cell_h_mm: cell_mm,
        ..MaterialTestSettings::default()
    };
    settings.sample_entry.speed_mm_min = 60_000.0;
    settings.text_entry.speed_mm_min = 60_000.0;
    settings.border_entry.speed_mm_min = 60_000.0;
    beambench_core::QualityTestRequest::Material(settings)
}

#[test]
fn queued_quality_tests_are_invalidated_by_stop_reconnect_or_profile_edit() {
    use crate::ops::quality_test::{QualityTestLaunch, quality_test_frame, quality_test_start};
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    let request = frequency_material_test(6.);
    for change in 0..3 {
        let start = QualityTestLaunch::capture(&ctx);
        let frame = QualityTestLaunch::capture(&ctx);
        match change {
            0 => {
                ctx.emergency_stop_generation.fetch_add(1, Ordering::AcqRel);
            }
            1 => {
                ctx.session_epoch.fetch_add(1, Ordering::AcqRel);
            }
            _ => {
                ctx.settings.lock().unwrap().machine_profiles[0].bed_width_mm += 1.;
            }
        }
        assert!(quality_test_start(&ctx, &request, start).is_err());
        assert!(quality_test_frame(&ctx, &request, frame).is_err());
    }
    for rotary in [true, false] {
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.rotary_enabled = rotary;
            if !rotary {
                profile.firmware_type = "bsl".to_string();
            }
        }
        assert!(quality_test_frame(&ctx, &request, QualityTestLaunch::capture(&ctx)).is_err());
        assert!(quality_test_start(&ctx, &request, QualityTestLaunch::capture(&ctx)).is_err());
    }
    assert!(ctx.job.lock().unwrap().is_none());
    assert_eq!(board.with(|board| board.jumps()), 0);
    assert!(board.with(|board| board.marks().is_empty()));
}

#[test]
fn a_material_test_frames_and_marks_on_a_galvo_board() {
    use crate::ops::quality_test::{quality_test_frame, quality_test_start};

    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    // The open project asks for a placement a galvo cannot use. The test
    // ignores it and sits in the middle of the field.
    load_rectangle_project(&ctx);
    ctx.project.lock().unwrap().as_mut().unwrap().start_from =
        beambench_common::StartFromMode::CurrentPosition;
    let request = frequency_material_test(6.0);

    // Frame traces the test with the source off.
    quality_test_frame(
        &ctx,
        &request,
        crate::ops::quality_test::QualityTestLaunch::capture(&ctx),
    )
    .unwrap();
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert!(board.with(|board| board.marks().is_empty()));
    assert!(board.with(|board| board.jumps()) > 0);

    // Start marks every square, at more than one frequency and power.
    assert_eq!(
        quality_test_start(
            &ctx,
            &request,
            crate::ops::quality_test::QualityTestLaunch::capture(&ctx)
        )
        .unwrap()
        .state,
        JobState::Running
    );
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let marks = board.with(|board| board.marks().to_vec());
    assert!(!marks.is_empty());
    let distinct = |values: Vec<Option<u16>>| {
        values
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    assert!(distinct(marks.iter().map(|mark| mark.qswitch_period).collect()) >= 3);
    assert!(distinct(marks.iter().map(|mark| mark.current).collect()) >= 2);
    assert!(board.with(|board| board.is_dark()));
    // The open project was not touched.
    assert_eq!(
        ctx.project.lock().unwrap().as_ref().unwrap().objects.len(),
        1
    );
}

#[test]
fn a_material_test_too_large_for_the_field_sends_nothing() {
    use crate::ops::quality_test::{quality_test_frame, quality_test_start};

    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    let request = frequency_material_test(40.0);

    for result in [
        quality_test_frame(
            &ctx,
            &request,
            crate::ops::quality_test::QualityTestLaunch::capture(&ctx),
        ),
        quality_test_start(
            &ctx,
            &request,
            crate::ops::quality_test::QualityTestLaunch::capture(&ctx),
        ),
    ] {
        assert!(
            matches!(
                result,
                Err(beambench_core::QualityTestError::BoundsExceeded { .. })
            ),
            "{result:?}"
        );
    }
    assert!(ctx.job.lock().unwrap().is_none());
    assert!(board.with(|board| board.marks().is_empty() && board.jumps() == 0));
}

fn continuous(mut settings: AppSettings) -> AppSettings {
    settings.machine_profiles[0].frame_continuously = true;
    settings
}

fn move_rectangle(ctx: &ServiceContext, dx: f64) {
    let mut project = ctx.project.lock().unwrap();
    let object = &mut project.as_mut().unwrap().objects[0];
    object.bounds.min.x += dx;
    object.bounds.max.x += dx;
}

fn open_project(ctx: &ServiceContext) -> uuid::Uuid {
    let project = ctx.project.lock().unwrap();
    *project.as_ref().unwrap().metadata.project_id.as_uuid()
}

fn traced_frame(ctx: &ServiceContext) -> Option<beambench_galvo::jcz::JczJob> {
    match ctx.job_resources.lock().unwrap().repeat.as_ref() {
        Some(PreparedFrame::Jcz(built)) => Some(built.job.clone()),
        _ => None,
    }
}

#[test]
fn a_continuous_frame_follows_the_artwork_from_its_next_lap() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(continuous(settings_with_galvo_profile()));
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    let id = frame(&ctx).continuous_frame.unwrap().id;
    let first = traced_frame(&ctx).unwrap();
    // Nothing moved: the frame keeps the lap it has.
    assert!(!update_frame(&ctx, id, open_project(&ctx), "rectangular", &[], None).unwrap());
    assert_eq!(traced_frame(&ctx).unwrap(), first);

    move_rectangle(&ctx, 10.0);
    assert!(update_frame(&ctx, id, open_project(&ctx), "rectangular", &[], None).unwrap());
    let moved = traced_frame(&ctx).unwrap();
    assert_ne!(moved, first);
    assert_eq!(moved.kind, beambench_galvo::jcz::JczJobKind::Frame);

    // The lap in progress ends and the next one starts, still a frame.
    let mut laps = 0;
    let mut sent = 0;
    for _ in 0..20_000 {
        let progress = tick_job(&ctx).unwrap().unwrap();
        assert!(progress.continuous_frame.is_some());
        assert_ne!(progress.state, JobState::Failed);
        if progress.sent_lines < sent {
            laps += 1;
        }
        sent = progress.sent_lines;
        if laps > 2 {
            break;
        }
    }
    assert!(laps > 2, "the frame did not start another lap");
    assert_eq!(traced_frame(&ctx).unwrap(), moved);
    assert!(board.with(|board| board.marks().is_empty()));
    emergency_stop(&ctx).unwrap();
    assert!(board.with(|board| board.is_dark()));
}

#[test]
fn an_outline_that_leaves_the_field_keeps_the_frame_it_has() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(continuous(settings_with_galvo_profile()));
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    let id = frame(&ctx).continuous_frame.unwrap().id;
    let first = traced_frame(&ctx).unwrap();
    move_rectangle(&ctx, 60.0);
    assert!(update_frame(&ctx, id, open_project(&ctx), "rectangular", &[], None).is_err());
    assert_eq!(traced_frame(&ctx).unwrap(), first);
    // An update meant for a project that is no longer open changes nothing.
    move_rectangle(&ctx, -50.0);
    assert!(update_frame(&ctx, id, uuid::Uuid::new_v4(), "rectangular", &[], None).is_err());
    assert_eq!(traced_frame(&ctx).unwrap(), first);
    move_rectangle(&ctx, 50.0);
    // Back inside, it follows again.
    move_rectangle(&ctx, -50.0);
    assert!(update_frame(&ctx, id, open_project(&ctx), "rectangular", &[], None).unwrap());
}

#[test]
fn a_frame_that_is_finishing_or_stopped_is_never_started_again() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(continuous(settings_with_galvo_profile()));
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    let id = frame(&ctx).continuous_frame.unwrap().id;
    move_rectangle(&ctx, 10.0);
    // Another frame's id changes nothing.
    assert!(
        update_frame(
            &ctx,
            uuid::Uuid::new_v4(),
            open_project(&ctx),
            "rectangular",
            &[],
            None
        )
        .is_err()
    );
    finish_framing(&ctx, id).unwrap();
    assert!(update_frame(&ctx, id, open_project(&ctx), "rectangular", &[], None).is_err());
    assert!(traced_frame(&ctx).is_none());
    assert_eq!(run_to_end(&ctx), JobState::Completed);

    let id = frame(&ctx).continuous_frame.unwrap().id;
    emergency_stop(&ctx).unwrap();
    assert!(update_frame(&ctx, id, open_project(&ctx), "rectangular", &[], None).is_err());
}

#[test]
fn a_frame_that_runs_once_has_nothing_to_follow() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    assert!(frame(&ctx).continuous_frame.is_none());
    assert!(
        update_frame(
            &ctx,
            uuid::Uuid::new_v4(),
            open_project(&ctx),
            "rectangular",
            &[],
            None
        )
        .is_err()
    );
}

#[test]
fn a_selection_with_nothing_in_it_is_refused_and_no_selection_is_the_whole_job() {
    assert!(frame_selection(None).unwrap().is_empty());
    assert_eq!(frame_selection(Some(vec!["a".into()])).unwrap(), ["a"]);
    let error = frame_selection(Some(Vec::new())).unwrap_err();
    assert!(error.message.starts_with("[frame_nothing_selected]"));
}

/// The galvo launch path is not the GRBL one: parts and serial numbers must
/// be credited there too, and only for a mark that ran to its end.
#[test]
fn a_galvo_mark_counts_a_part_and_steps_its_serial_only_when_it_completes() {
    use crate::ops::project::tests::{serial_current, serial_text};
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);
    let text = {
        let mut guard = ctx.project.lock().unwrap();
        let project = guard.as_mut().unwrap();
        let text = serial_text(project, beambench_core::TextAlignment::Left, 1, |_| {});
        // Inside the 100 mm field.
        let object = project.find_object_mut(text).unwrap();
        let (width, height) = (object.bounds.width(), object.bounds.height());
        object.bounds = Bounds::new(
            Point2D::new(30.0, 70.0),
            Point2D::new(30.0 + width, 70.0 + height),
        );
        text
    };
    crate::ops::project::set_production_run(&ctx, true, 0).unwrap();
    let state = |ctx: &ServiceContext| {
        let guard = ctx.project.lock().unwrap();
        let project = guard.as_ref().unwrap();
        (
            project.production.unwrap().parts_done,
            serial_current(project, text),
        )
    };
    let marks_of_run = |from: usize| board.with(|board| board.marks()[from..].to_vec());

    // A frame is not a part.
    frame(&ctx);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert_eq!(state(&ctx), (0, 1));

    let started = start_job(&ctx).unwrap();
    assert_eq!(started.part.unwrap().number, 1);
    assert_eq!(state(&ctx), (0, 1));
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert_eq!(state(&ctx), (1, 2));
    let first = marks_of_run(0);
    assert!(!first.is_empty());

    // The second part engraves the next number: the same rectangle, other text.
    assert_eq!(start_job(&ctx).unwrap().part.unwrap().number, 2);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert_eq!(state(&ctx), (2, 3));
    let second = marks_of_run(first.len());
    assert_ne!(first, second);

    // A stopped mark is not a part and uses no number.
    start_job(&ctx).unwrap();
    emergency_stop(&ctx).unwrap();
    assert_eq!(state(&ctx), (2, 3));
}

/// With no serial text and counting off, every run sends the same marks.
#[test]
fn a_plain_galvo_project_marks_the_same_on_every_run() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);
    let before = ctx.project.lock().unwrap().clone();

    assert_eq!(start_job(&ctx).unwrap().part, None);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let first = board.with(|board| board.marks().to_vec());
    start_job(&ctx).unwrap();
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let second = board.with(|board| board.marks()[first.len()..].to_vec());

    assert_eq!(first, second);
    assert_eq!(*ctx.project.lock().unwrap(), before);
}

#[test]
fn uv_jcz_blocks_pointer_frames_but_marks_and_runs_frequency_tests() {
    use crate::ops::quality_test::{QualityTestLaunch, quality_test_start};
    use beambench_galvo::jcz::protocol::{uv_first_pulse_killer, uv_frequency, uv_power_ratio};

    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(continuous(settings_with_galvo_profile()));
    let board = SharedBoard::new();
    let options = GalvoConnectionOptions {
        source_kind: Some(GalvoSourceKind::Uv),
        first_use_acknowledged: true,
        ..GalvoConnectionOptions::default()
    };
    let galvo = jcz_galvo_settings(&active_profile(&ctx).unwrap(), &options).unwrap();
    finish_jcz_usb_connection(&ctx, board.clone(), virtual_device(), galvo, &options).unwrap();

    // Stored profile and controller info identify the UV source.
    let stored = active_profile(&ctx).unwrap().galvo.unwrap();
    assert_eq!(stored.sources.len(), 1);
    assert_eq!(stored.sources[0].kind, GalvoSourceKind::Uv);
    assert_eq!(
        runtime_state(&ctx)
            .unwrap()
            .controller_info
            .unwrap()
            .get("Laser source")
            .map(String::as_str),
        Some("UV")
    );
    assert_eq!(
        board.with(|board| board.single_count(SingleCommand::FiberSetMo)),
        0
    );

    // Marking emits UV words (MarkFrequency, SetCo2Fpk, power-scaled MarkPowerRatio)
    // and never sends FiberSetMo or MarkCurrent.
    load_rectangle_project(&ctx);
    assert_eq!(start_job(&ctx).unwrap().state, JobState::Running);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let marks = board.with(|board| board.marks().to_vec());
    assert!(!marks.is_empty());
    let expected_freq = uv_frequency(30.0);
    let expected_fpk = uv_first_pulse_killer(expected_freq);
    let expected_ratio = uv_power_ratio(LAYER_POWER_PERCENT, 30.0);
    assert!(marks.iter().all(|mark| {
        !mark.mo_open
            && mark.current.is_none()
            && mark.qswitch_period.is_none()
            && mark.mark_frequency == Some(expected_freq)
            && mark.co2_fpk == Some([expected_fpk, expected_fpk])
            && mark.power_ratio == Some(expected_ratio)
    }));
    assert!(board.with(|board| board.is_dark()));

    let blocked = crate::ops::galvo_io::UV_FRAME_DISABLED;
    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    use crate::ops::galvo_field_cal_ops::{
        CrosshairTarget, galvo_frame_center_crosshair, galvo_frame_field_cal_pattern,
    };
    for result in [
        galvo_frame_center_crosshair(&ctx, None, CrosshairTarget::FieldCenter, generation),
        galvo_frame_field_cal_pattern(&ctx, 20., generation),
        crate::ops::galvo_red_dot::galvo_frame_red_dot_test_square(
            &ctx, 20., [0.; 2], [100.; 2], generation,
        ),
        frame_galvo_rotary_centerline(&ctx, generation),
    ] {
        assert_eq!(result.unwrap_err().message, blocked);
    }
    for mode in ["rectangular", "rubber_band", "contour"] {
        assert_eq!(
            frame_job(&ctx, mode, &[], false, None).unwrap_err().message,
            blocked
        );
    }
    {
        let mut session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Jcz(jcz)) = session.as_mut() else {
            panic!()
        };
        assert!(!jcz.capabilities().can_frame);
        let bit = beambench_galvo::jcz::protocol::DEFAULT_POINTER_PORT_BIT;
        assert_eq!(jcz.set_output_bit(bit, true).unwrap_err(), blocked);
        jcz.set_output_bit(bit, false).unwrap();
    }
    assert!(board.with(|board| board.is_dark()
        && board.port_bits() == 0
        && board.marks().len() == marks.len()));

    // A material test sweeping frequency produces distinct UV period and FPK words.
    let before_test = board.with(|board| board.marks().len());
    let request = frequency_material_test(6.0);
    assert_eq!(
        quality_test_start(&ctx, &request, QualityTestLaunch::capture(&ctx))
            .unwrap()
            .state,
        JobState::Running
    );
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    let test_marks = board.with(|board| board.marks()[before_test..].to_vec());
    assert!(!test_marks.is_empty());
    let distinct_freqs: std::collections::BTreeSet<_> =
        test_marks.iter().map(|mark| mark.mark_frequency).collect();
    let distinct_fpks: std::collections::BTreeSet<_> =
        test_marks.iter().map(|mark| mark.co2_fpk).collect();
    let distinct_ratios: std::collections::BTreeSet<_> =
        test_marks.iter().map(|mark| mark.power_ratio).collect();
    assert!(distinct_freqs.len() >= 3);
    assert!(distinct_fpks.len() >= 3);
    assert!(distinct_ratios.len() >= 3);
    assert!(test_marks.iter().all(|mark| {
        !mark.mo_open && mark.current.is_none() && mark.power_ratio.is_some_and(|r| r > 0)
    }));
    assert_eq!(
        board.with(|board| board.single_count(SingleCommand::FiberSetMo)),
        0
    );
    assert!(board.with(|board| board.is_dark()));
}

fn enable_galvo_rotary(ctx: &ServiceContext, strip_width_mm: f64) {
    let mut settings = ctx.settings.lock().unwrap();
    let profile = &mut settings.machine_profiles[0];
    profile.rotary_enabled = true;
    profile.rotary_type = beambench_core::RotaryType::Chuck;
    profile.rotary_object_diameter_mm = 100.0 / std::f64::consts::PI; // 100 mm circumference => 32 steps/mm
    profile.galvo_rotary_steps_per_rotation = Some(3200.0);
    profile.galvo_rotary_strip_width_mm = Some(strip_width_mm);
    profile.galvo_rotary_front_to_back = Some(false);
    profile.rotary_reverse_direction = false;
}

#[test]
fn jcz_rotary_job_splits_into_strips_turns_between_them_and_returns_to_origin() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    enable_galvo_rotary(&ctx, 10.0);
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx); // 30 mm tall rectangle => 3 strips of 10 mm

    let preflight = run_preflight_check(&ctx).unwrap();
    assert_eq!(preflight.outcome, PreflightOutcome::Pass, "{preflight:?}");

    start_job(&ctx).unwrap();
    assert_eq!(run_to_end(&ctx), JobState::Completed);

    // 3 strips => turns before strip 1 (-320 -> wire +320), strip 2 (-320 -> wire +640),
    // then return-to-origin (+640 -> wire 0).
    let (moves, pos, dark, marks) = board.with(|b| {
        (
            b.axis_moves().to_vec(),
            b.axis_position(),
            b.is_dark(),
            b.marks().len(),
        )
    });
    assert_eq!(moves, vec![320, 640, 0]);
    assert_eq!(pos, 0);
    assert!(dark);
    assert!(marks >= 3);
}

#[test]
fn jcz_rotary_mid_strip_emergency_stop_halts_laser_and_skips_remaining_turns_and_origin_return() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    enable_galvo_rotary(&ctx, 10.0);
    let board = SharedBoard::new();
    board.with(|b| b.set_commands_per_poll(2));
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    start_job(&ctx).unwrap();
    // Advance into strip 0 before it finishes.
    for _ in 0..8 {
        tick_job(&ctx).unwrap();
    }
    emergency_stop(&ctx).unwrap();

    let (moves, stop_count, dark) = board.with(|b| {
        (
            b.axis_moves().to_vec(),
            b.single_count(SingleCommand::StopExecute),
            b.is_dark(),
        )
    });
    assert!(stop_count >= 1);
    assert!(dark);
    assert!(
        moves.is_empty(),
        "stopping mid-strip 0 must cancel all remaining rotary turns, got {moves:?}"
    );
}

#[test]
fn jcz_rotary_stop_after_first_turn_does_not_return_to_origin() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    enable_galvo_rotary(&ctx, 10.0);
    let board = SharedBoard::new();
    board.with(|b| b.set_axis_busy_polls(10));
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    start_job(&ctx).unwrap();
    // Tick until strip 0 finishes and the first rotary turn (to wire +320) starts.
    let mut turned_started = false;
    for _ in 0..200 {
        tick_job(&ctx).unwrap();
        if !board.with(|b| b.axis_moves().is_empty()) {
            turned_started = true;
            break;
        }
    }
    assert!(turned_started);
    emergency_stop(&ctx).unwrap();

    let (moves, dark) = board.with(|b| (b.axis_moves().to_vec(), b.is_dark()));
    assert_eq!(
        moves,
        vec![320],
        "emergency stop must not run strip 2 or return rotary to origin"
    );
    assert!(dark);
}

#[test]
fn jcz_galvo_rotary_turn_command_moves_extra_axis_when_idle() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    enable_galvo_rotary(&ctx, 10.0);
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();

    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let epoch = ctx.session_epoch.load(Ordering::Acquire);
    let completed = galvo_rotary_turn(&ctx, -3200, Some(3200.0), generation, epoch).unwrap();
    assert!(completed);
    let (moves, pos, param, accel) = board.with(|b| {
        (
            b.axis_moves().to_vec(),
            b.axis_position(),
            b.axis_motion_param(),
            b.axis_accel(),
        )
    });
    assert_eq!(moves, vec![3200]);
    assert_eq!(pos, 3200);
    assert_eq!(param, Some((300, 1422)));
    assert_eq!(accel, Some(100));
}

#[test]
fn jcz_foot_pedal_full_pulse_and_hardware_stop_via_virtual_board() {
    use beambench_core::galvo::GalvoIoConfig;
    use std::sync::Arc;

    let _guard = PersistTestGuard::new();
    let ctx = Arc::new(ServiceContext::with_settings(settings_with_galvo_profile()));
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();

    let profile_id = active_profile(&ctx).unwrap().id;
    let io_cfg = GalvoIoConfig {
        start_input_bit: Some(1),
        start_active_high: false, // active-low foot pedal
        require_full_pulse: true,
        stop_input_bit: Some(2),
        stop_active_high: true,
        door_input_bit: None,
        door_active_high: false,
        done_output_bit: None,
        done_active_high: true,
        done_pulse_ms: 200,
    };
    crate::ops::profiles::set_galvo_io_config(&ctx, profile_id, io_cfg).unwrap();

    let mut events = ctx.events.subscribe();
    // Mark armed without spawning the background thread so polls are 100% deterministic.
    ctx.galvo_io.lock().unwrap().armed = true;

    // Script: baseline released (bit 1 high), pressed (bit 1 low), released (bit 1 high) -> triggers!
    board.with(|b| b.queue_input_port_changes([1 << 1, 0, 1 << 1]));
    let t0 = crate::ops::galvo_io::poll_galvo_io_once(&ctx)
        .unwrap()
        .unwrap();
    assert!(!t0.start_triggered);
    let t1 = crate::ops::galvo_io::poll_galvo_io_once(&ctx)
        .unwrap()
        .unwrap();
    assert!(!t1.start_triggered, "full pulse must wait for release");
    let t2 = crate::ops::galvo_io::poll_galvo_io_once(&ctx)
        .unwrap()
        .unwrap();
    assert!(t2.start_triggered, "release must trigger foot pedal event");

    let mut saw_pedal_event = false;
    while let Ok(raw) = events.try_recv() {
        if raw.contains("\"galvo.io.foot_pedal_triggered\"") {
            saw_pedal_event = true;
        }
    }
    assert!(
        saw_pedal_event,
        "expected galvo.io.foot_pedal_triggered event"
    );

    // Hardware stop input triggers emergency stop and disarms the foot pedal.
    let estop_before = ctx.emergency_stop_generation.load(Ordering::Acquire);
    board.with(|b| b.set_input_port_bits((1 << 1) | (1 << 2)));
    let t_stop = crate::ops::galvo_io::poll_galvo_io_once(&ctx)
        .unwrap()
        .unwrap();
    assert!(t_stop.stop_triggered);
    assert!(
        ctx.emergency_stop_generation.load(Ordering::Acquire) > estop_before,
        "hardware stop must invoke emergency_stop"
    );
    assert!(!ctx.galvo_io.lock().unwrap().armed);
    // Holding a latched stop across disarm must not issue a stop every poll.
    let held = crate::ops::galvo_io::poll_galvo_io_once(&ctx)
        .unwrap()
        .unwrap();
    assert!(held.stop_active && !held.stop_triggered);
    assert_eq!(
        ctx.emergency_stop_generation.load(Ordering::Acquire),
        estop_before + 1
    );
    board.with(|b| b.set_input_port_bits(0));
    crate::ops::galvo_io::poll_galvo_io_once(&ctx).unwrap();
    board.with(|b| b.set_input_port_bits(1 << 2));
    assert!(
        crate::ops::galvo_io::poll_galvo_io_once(&ctx)
            .unwrap()
            .unwrap()
            .stop_triggered
    );
}

#[test]
fn jcz_simultaneous_stop_and_door_open_publish_both_events() {
    let _guard = PersistTestGuard::new();
    let mut settings = settings_with_galvo_profile();
    let galvo = settings.machine_profiles[0].galvo.get_or_insert_default();
    galvo.io.stop_input_bit = Some(2);
    galvo.io.stop_active_high = true;
    galvo.io.door_input_bit = Some(3);
    galvo.io.door_active_high = true;
    let ctx = ServiceContext::with_settings(settings);
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    let mut events = ctx.events.subscribe();
    board.with(|b| b.set_input_port_bits((1 << 2) | (1 << 3)));
    let transitions = crate::ops::galvo_io::poll_galvo_io_once(&ctx)
        .unwrap()
        .unwrap();
    assert!(transitions.stop_triggered && transitions.door_alarm_changed);
    let mut stop = false;
    let mut door = false;
    while let Ok(raw) = events.try_recv() {
        let event: serde_json::Value = serde_json::from_str(&raw).unwrap();
        stop |= event["type"] == "galvo.io.stop_triggered";
        door |= event["type"] == "galvo.io.door_state" && event["payload"]["alarm_active"] == true;
    }
    assert!(stop && door, "stop={stop}, door={door}");
}

#[test]
fn jcz_connect_starts_door_only_monitor_and_disarming_keeps_it_alive() {
    use crate::ops::galvo_io::*;
    let _guard = PersistTestGuard::new();
    let mut settings = settings_with_galvo_profile();
    let galvo = settings.machine_profiles[0].galvo.get_or_insert_default();
    galvo.io.start_input_bit = Some(1);
    galvo.io.door_input_bit = Some(3);
    galvo.io.door_active_high = true;
    let ctx = std::sync::Arc::new(ServiceContext::with_settings(settings));
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    board.with(|b| b.set_input_port_bits(1 << 3));
    let mut events = ctx.events.subscribe();
    ensure_monitor_if_stop_configured(&ctx);
    let mut expect_door = |alarm| {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            while let Ok(raw) = events.try_recv() {
                let event: serde_json::Value = serde_json::from_str(&raw).unwrap();
                if event["type"] == "galvo.io.door_state" {
                    assert_eq!(event["payload"]["alarm_active"], alarm);
                    return;
                }
            }
            assert!(Instant::now() < deadline, "door monitor did not poll");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    expect_door(true);
    // A shutdown attempt can fail and leave the board connected.
    ctx.shutting_down.store(true, Ordering::Release);
    board.with(|b| b.set_input_port_bits(0));
    expect_door(false);
    ctx.shutting_down.store(false, Ordering::Release);
    board.with(|b| b.set_input_port_bits(1 << 3));
    expect_door(true);
    let delayed_arm = PedalRequest::capture(&ctx, true).unwrap();
    assert!(!set_galvo_foot_pedal_armed(&ctx, false).unwrap());
    assert!(!delayed_arm.apply(&ctx).unwrap());
    assert!(!ctx.galvo_io.lock().unwrap().armed);
    board.with(|b| b.set_input_port_bits(0));
    expect_door(false);
    disconnect_machine(&ctx).unwrap();
}

#[test]
fn jcz_pedal_only_monitor_can_retire_and_restart_after_disarm() {
    use crate::ops::galvo_io::set_galvo_foot_pedal_armed;
    let _guard = PersistTestGuard::new();
    let mut settings = settings_with_galvo_profile();
    settings.machine_profiles[0]
        .galvo
        .get_or_insert_default()
        .io
        .start_input_bit = Some(1);
    let ctx = std::sync::Arc::new(ServiceContext::with_settings(settings));
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    for _ in 0..2 {
        assert!(set_galvo_foot_pedal_armed(&ctx, true).unwrap());
        assert!(ctx.galvo_io_monitor_running.load(Ordering::Acquire));
        assert!(!set_galvo_foot_pedal_armed(&ctx, false).unwrap());
        let deadline = Instant::now() + Duration::from_secs(3);
        while ctx.galvo_io_monitor_running.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "disarmed monitor did not retire");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    disconnect_machine(&ctx).unwrap();
}

#[test]
fn jcz_door_interlock_blocks_preflight_start_and_halts_mid_job() {
    use beambench_core::galvo::GalvoIoConfig;

    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    let profile_id = active_profile(&ctx).unwrap().id;
    let io_cfg = GalvoIoConfig {
        door_input_bit: Some(3),
        door_active_high: false, // active-low alarm: 0 = door open, 1 = door closed
        ..GalvoIoConfig::default()
    };
    crate::ops::profiles::set_galvo_io_config(&ctx, profile_id, io_cfg).unwrap();

    // Door open (bit 3 = 0): preflight fails and start_job refuses.
    board.with(|b| b.set_input_port_bits(0));
    let report = run_preflight_check(&ctx).unwrap();
    assert_eq!(report.outcome, PreflightOutcome::Fail);
    assert!(
        report
            .checks
            .iter()
            .any(|c| !c.passed && c.message.contains("[galvo_io_door_open]")),
        "{:?}",
        report.checks
    );
    let err = start_job(&ctx).unwrap_err();
    assert!(
        err.message.contains("Preflight failed") || err.message.contains("[galvo_io_door_open]"),
        "{}",
        err.message
    );

    // Door closed (bit 3 = 1): preflight passes and job starts.
    board.with(|b| {
        b.set_input_port_bits(1 << 3);
        b.set_commands_per_poll(2);
    });
    assert_eq!(
        run_preflight_check(&ctx).unwrap().outcome,
        PreflightOutcome::Pass
    );
    assert_eq!(start_job(&ctx).unwrap().state, JobState::Running);
    // Advance two steps safely while closed.
    let _ = tick_job(&ctx).unwrap();
    let _ = tick_job(&ctx).unwrap();

    // Door opens mid-job -> immediate emergency stop and failed job on next tick!
    board.with(|b| b.set_input_port_bits(0));
    let progress = tick_job(&ctx).unwrap().unwrap();
    assert_eq!(progress.state, JobState::Failed);
    assert!(
        progress
            .error_message
            .as_deref()
            .unwrap_or("")
            .contains("[galvo_io_door_open]")
    );
    assert!(
        board.with(|b| b.is_dark()),
        "board must be dark after door trip"
    );

    // Disabling the door check lets the job run even with bit 3 low.
    crate::ops::profiles::set_bsl_door_check(&ctx, profile_id, false).unwrap();
    board.with(|b| b.set_commands_per_poll(usize::MAX));
    assert_eq!(
        run_preflight_check(&ctx).unwrap().outcome,
        PreflightOutcome::Pass
    );
    assert_eq!(start_job(&ctx).unwrap().state, JobState::Running);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
}

#[test]
fn a_galvo_fill_may_reach_the_edge_of_the_field_but_not_pass_it() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);
    {
        let mut project = ctx.project.lock().unwrap();
        let layer = &mut project.as_mut().unwrap().layers[0];
        *layer.primary_entry_mut() =
            beambench_core::CutEntry::new(beambench_core::OperationType::Fill);
    }

    // The rectangle starts at 30 mm. Mirrors need no run-up, so a fill 1 mm
    // from the edge fits and one 1 mm past it does not.
    move_rectangle(&ctx, -29.0);
    let report = run_preflight_check(&ctx).unwrap();
    assert_eq!(report.outcome, PreflightOutcome::Pass, "{report:#?}");
    move_rectangle(&ctx, -2.0);
    assert!(run_preflight_check(&ctx).is_ok_and(|report| report.outcome == PreflightOutcome::Fail));
}

#[test]
fn jcz_done_output_pulses_on_mark_completion_and_not_on_frame() {
    use beambench_core::galvo::GalvoIoConfig;

    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);

    let profile_id = active_profile(&ctx).unwrap().id;
    let io_cfg = GalvoIoConfig {
        done_output_bit: Some(4),
        done_active_high: true,
        done_pulse_ms: 50,
        ..GalvoIoConfig::default()
    };
    crate::ops::profiles::set_galvo_io_config(&ctx, profile_id, io_cfg).unwrap();

    // Frame completion must NOT pulse done_output_bit.
    frame(&ctx);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert_eq!(board.with(|b| b.port_bits()), 0);

    // Mark completion asserts done_output_bit (bit 4).
    assert_eq!(start_job(&ctx).unwrap().state, JobState::Running);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert_eq!(board.with(|b| b.port_bits()), 1 << 4);

    assert!(start_job(&ctx).is_err());
    // Wait for pulse duration and clear via clear_done_pulse_if_due.
    std::thread::sleep(Duration::from_millis(60));
    assert!(crate::ops::galvo_io::clear_done_pulse_if_due(&ctx));
    assert_eq!(board.with(|b| b.port_bits()), 0);
}

#[test]
fn jcz_active_low_completion_stays_inactive_through_frame_stop_and_disconnect() {
    let _guard = PersistTestGuard::new();
    let mut settings = settings_with_galvo_profile();
    let io = &mut settings.machine_profiles[0]
        .galvo
        .get_or_insert_default()
        .io;
    io.done_output_bit = Some(4);
    io.done_active_high = false;
    io.done_pulse_ms = 1000;
    let ctx = ServiceContext::with_settings(settings);
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    load_rectangle_project(&ctx);
    assert_eq!(board.with(|b| b.port_bits()), 16);
    frame(&ctx);
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert_eq!(board.with(|b| b.port_bits()), 16);
    start_job(&ctx).unwrap();
    assert_eq!(run_to_end(&ctx), JobState::Completed);
    assert_eq!(board.with(|b| b.port_bits()), 0);
    assert!(frame_job(&ctx, "rectangular", &[], false, None).is_err());
    emergency_stop(&ctx).unwrap();
    assert_eq!(board.with(|b| b.port_bits()), 16);
    disconnect_machine(&ctx).unwrap();
    assert_eq!(board.with(|b| b.port_bits()), 16);
}

#[test]
fn recovery_pulse_cannot_trap_shutdown_or_leave_a_disconnected_timer() {
    use crate::ops::galvo_io::*;
    let _guard = PersistTestGuard::new();
    for (shutdown, lose_stop_reply) in [(true, false), (false, false), (false, true)] {
        let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
        let board = SharedBoard::new();
        connect(&ctx, &board, true).unwrap();
        ctx.galvo_io.lock().unwrap().pending_done_pulse = Some(PendingDonePulse {
            bit: 4,
            active_high: true,
            ends_at: Instant::now(),
            session_epoch: ctx.session_epoch.load(Ordering::Acquire),
            estop_gen: ctx.emergency_stop_generation.load(Ordering::Acquire),
        });
        board.with(|b| b.lose_reply_after(0));
        assert!(!clear_done_pulse_if_due(&ctx));
        assert!(ctx.galvo_io.lock().unwrap().pending_done_pulse.is_some());
        if shutdown {
            prepare_shutdown(&ctx).unwrap();
        } else {
            if lose_stop_reply {
                board.with(|b| b.lose_reply_after(0));
            }
            let mut events = ctx.events.subscribe();
            disconnect_machine(&ctx).unwrap();
            let warning = super::tests::disconnect_stop_warning(&mut events).unwrap();
            assert_eq!(warning.is_some(), lose_stop_reply, "{warning:?}");
        }
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.galvo_io.lock().unwrap().pending_done_pulse.is_none());
        require_done_inactive(&ctx).unwrap();
        assert!(board.with(|b| b.is_dark()));
    }
}

#[test]
fn jcz_pending_pulse_survives_a_failed_clear_and_disarm_for_both_polarities() {
    use crate::ops::galvo_io::*;
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();
    for high in [true, false] {
        ctx.galvo_io.lock().unwrap().pending_done_pulse = Some(PendingDonePulse {
            bit: 4,
            active_high: high,
            ends_at: std::time::Instant::now() + Duration::from_secs(10),
            session_epoch: ctx.session_epoch.load(Ordering::Acquire),
            estop_gen: ctx.emergency_stop_generation.load(Ordering::Acquire),
        });
        disarm_foot_pedal(&ctx);
        assert!(clear_done_locked(&ctx, &mut None, false).is_err());
        assert!(ctx.galvo_io.lock().unwrap().pending_done_pulse.is_some());
        assert!(clear_done_pulse_if_due(&ctx));
        assert_eq!(board.with(|b| b.port_bits() & (1 << 4) != 0), !high);
    }
}
#[test]
fn jcz_detect_input_pin_identifies_live_toggled_bit_and_polarity() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();

    // Active-high: bit 6 transitions 0 -> 1.
    board.with(|b| b.queue_input_port_changes([0x0000, 0x0000, 1 << 6]));
    let detected = crate::ops::galvo_io::detect_galvo_input_pin(&ctx, Some(2_000)).unwrap();
    assert_eq!(detected.bit, 6);
    assert!(detected.active_high);

    // Active-low: bit 9 transitions 1 -> 0.
    board.with(|b| b.queue_input_port_changes([0xFFFF, 0xFFFF, 0xFFFF ^ (1 << 9)]));
    let detected = crate::ops::galvo_io::detect_galvo_input_pin(&ctx, Some(2_000)).unwrap();
    assert_eq!(detected.bit, 9);
    assert!(!detected.active_high);
}

#[test]
fn jcz_rotary_centerline_frame_traces_dark_and_requires_rotary_enabled() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();

    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    // Refused when rotary is disabled.
    assert!(frame_galvo_rotary_centerline(&ctx, generation).is_err());

    // Enabled -> starts continuous dark frame tracing the centerline/strip window.
    enable_galvo_rotary(&ctx, 10.0);
    ctx.galvo_io.lock().unwrap().pending_done_pulse =
        Some(crate::ops::galvo_io::PendingDonePulse {
            bit: 4,
            active_high: true,
            ends_at: Instant::now() + Duration::from_secs(10),
            session_epoch: ctx.session_epoch.load(Ordering::Acquire),
            estop_gen: generation,
        });
    let err = frame_galvo_rotary_centerline(&ctx, generation).unwrap_err();
    assert!(err.message.contains("job-complete"));
    assert_eq!(board.with(|b| b.jumps()), 0);
    ctx.galvo_io.lock().unwrap().pending_done_pulse = None;
    let progress = frame_galvo_rotary_centerline(&ctx, generation)
        .unwrap()
        .expect("JCZ returns JobProgress for centerline frame");
    assert!(progress.continuous_frame.is_some());
    for _ in 0..40 {
        let _ = job_progress(&ctx).unwrap();
    }
    cancel_job(&ctx).unwrap();
    assert!(board.with(|b| b.marks().is_empty()));
    assert!(board.with(|b| b.jumps() > 0));
    assert!(board.with(|b| b.is_dark()));
}

#[test]
fn jcz_move_galvo_z_axis_enforces_enable_rotary_and_travel_bounds() {
    let _guard = PersistTestGuard::new();
    let ctx = ServiceContext::with_settings(settings_with_galvo_profile());
    let board = SharedBoard::new();
    connect(&ctx, &board, true).unwrap();

    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let epoch = ctx.session_epoch.load(Ordering::Acquire);

    // Refused when z_axis.enabled is false.
    assert!(move_galvo_z_axis(&ctx, -1.0, generation, epoch).is_err());

    // Enable z_axis on profile -> move succeeds and clamps at max_travel_mm.
    {
        let mut s = ctx.settings.lock().unwrap();
        s.machine_profiles[0].firmware_type = "jcz".to_string();
        s.machine_profiles[0].galvo.as_mut().unwrap().z_axis =
            beambench_core::galvo::GalvoZAxisConfig {
                enabled: true,
                steps_per_mm: 800.0,
                reverse: false,
                max_travel_mm: 10.0,
            };
    }
    let res = move_galvo_z_axis(&ctx, -2.5, generation, epoch).unwrap();
    assert!(res.completed);
    assert!((res.offset_mm.unwrap() - (-2.5)).abs() < 1e-9);
    assert_eq!(board.with(|b| b.axis_moves().to_vec()), vec![-2000]);

    // Exceeding max_travel_mm fails closed.
    assert!(move_galvo_z_axis(&ctx, -8.0, generation, epoch).is_err());

    // Enabling rotary blocks Z moves (shared extra axis).
    enable_galvo_rotary(&ctx, 10.0);
    assert!(move_galvo_z_axis(&ctx, 1.0, generation, epoch).is_err());
}
