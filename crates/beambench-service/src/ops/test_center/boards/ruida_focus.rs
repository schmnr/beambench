//! Run the same staged transfer and lift state machine used by live jobs.
//! The only motion here is inside the isolated controller.
use super::*;
use crate::ruida_runtime::{RuidaRuntimeSession, focus::Program};
use beambench_common::{JobState, TransportKind};
use beambench_ruida::{
    RDC6442S_ETHERNET_TARGET, RuidaCodec, RuidaJogAxis, RuidaReplyExpectation, RuidaTransferConfig,
    RuidaTransferError, RuidaTransport, RuidaVirtualController, RuidaVirtualExecutionState,
    RuidaVirtualIo,
};
use std::sync::{Arc, Mutex, atomic::AtomicU64};

#[derive(Clone)]
struct Board(Arc<Mutex<RuidaVirtualIo>>);

impl RuidaTransport for Board {
    fn transport_name(&self) -> &'static str {
        self.0.lock().unwrap().transport_name()
    }
    fn preferred_magic(&self) -> u8 {
        self.0.lock().unwrap().preferred_magic()
    }
    fn settle(
        &mut self,
        codec: RuidaCodec,
        config: &RuidaTransferConfig,
        address: u16,
    ) -> Result<(), RuidaTransferError> {
        self.0.lock().unwrap().settle(codec, config, address)
    }
    fn await_acknowledgement(
        &mut self,
        codec: RuidaCodec,
        config: &RuidaTransferConfig,
    ) -> Result<bool, RuidaTransferError> {
        self.0.lock().unwrap().await_acknowledgement(codec, config)
    }
    fn exchange(
        &mut self,
        codec: RuidaCodec,
        config: &RuidaTransferConfig,
        clear: &[u8],
        expectation: RuidaReplyExpectation,
        attempts: &mut usize,
    ) -> Result<Option<Vec<u8>>, RuidaTransferError> {
        self.0
            .lock()
            .unwrap()
            .exchange(codec, config, clear, expectation, attempts)
    }
}

const BASE: i32 = 25_000;

fn machine(profile: &MachineProfile) -> Result<(Board, RuidaRuntimeSession), String> {
    let target = RDC6442S_ETHERNET_TARGET.with_magic(profile.effective_ruida_magic_key());
    let mut board = RuidaVirtualController::for_target(target, "RDC6442S");
    board.set_table_position_micrometres(BASE, BASE);
    let io = Board(Arc::new(Mutex::new(RuidaVirtualIo::from_controller(board))));
    let session = RuidaRuntimeSession::connect_transport(
        Box::new(io.clone()),
        "virtual".into(),
        TransportKind::Udp,
    )?;
    Ok((io, session))
}

pub(super) fn run(profile: &MachineProfile, program: Program) -> Result<Trace, String> {
    let (axis, feed) = program.lift.ok_or("Missing Ruida lift")?;
    let (io, mut session) = machine(profile)?;
    let mut expected: std::collections::VecDeque<_> = program
        .stages
        .iter()
        .map(|(offset, file)| (*offset, file.clear_bytes.clone()))
        .collect();
    let ticks = 16
        + expected
            .iter()
            .map(|(_, bytes)| 16 + bytes.len() / 128)
            .sum::<usize>();
    let mut job = session.start_program(program, Arc::new(AtomicU64::new(0)), 0)?;
    let mut trace = Trace::new("Ruida RD replay with verified virtual lift");
    let mut head = Head::default();
    for _ in 0..ticks {
        let progress = job.tick(&mut session);
        let mut io = io.0.lock().unwrap();
        let board = io.controller_mut();
        let (z, u) = board.table_position_micrometres();
        let offset = match axis {
            RuidaJogAxis::Z if u == BASE => z - BASE,
            RuidaJogAxis::U if z == BASE => u - BASE,
            _ => return Err("Unexpected Ruida lift channel.".into()),
        };
        match board.execution_state() {
            RuidaVirtualExecutionState::ManualMotion => {
                if board.output_active() || !board.files().is_empty() {
                    return Err("Ruida table moved before idle and file cleanup.".into());
                }
                let mm = f64::from(offset) / 1000.;
                let ms = (mm - head.z).abs() * 60_000. / feed;
                head.z = mm;
                head.emit(&mut trace, 0., ms, "RD D9 lift")?;
                board.settle_manual_motion();
            }
            RuidaVirtualExecutionState::Running => {
                let (height, bytes) = expected.pop_front().ok_or("Unexpected Ruida pass.")?;
                if height != offset || board.selected_file().is_none_or(|f| f.clear_bytes != bytes)
                {
                    return Err("Wrong height or file at Ruida job start.".into());
                }
                dsp::replay_rd(&bytes, &mut head, &mut trace, None)?;
                board.complete_execution();
            }
            RuidaVirtualExecutionState::PartEnd => {
                board.settle_completion();
            }
            _ => {}
        }
        match progress.state {
            JobState::Completed
                if expected.is_empty() && offset == 0 && board.files().is_empty() =>
            {
                return Ok(trace);
            }
            JobState::Running | JobState::Preparing => {}
            _ => {
                return Err(progress
                    .error_message
                    .unwrap_or_else(|| "Incomplete Ruida focus sequence.".into()));
            }
        }
    }
    Err("Virtual Ruida focus sequence did not finish.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::test_center::{fixtures, release_catalog};
    use crate::ruida_runtime::focus;
    use beambench_core::RuidaTableAxis;
    use std::sync::atomic::Ordering;

    fn input() -> (MachineProfile, Project, ExecutionPlan) {
        let data = release_catalog();
        let t = data.targets.iter().find(|t| t.driver == "ruida").unwrap();
        let mut profile = t.profile.clone();
        let project = fixtures::build(t, &mut profile, "focus").unwrap();
        let plan = beambench_planner::build_plan(&project).unwrap();
        (profile, project, plan)
    }

    #[test]
    fn both_table_ports_resolve_offsets_from_start_and_return_after_the_last_pass() {
        let (mut profile, mut project, plan) = input();
        project.layers[0].primary_entry_mut().z_offset_mm = 0.2;
        for axis in [RuidaTableAxis::Z, RuidaTableAxis::U] {
            profile.ruida_table_axis = axis;
            for (reverse, sign) in [(true, -1.), (false, 1.)] {
                profile.z_reverse_direction = reverse;
                let program = focus::compile(&plan, &project, &profile).unwrap();
                let trace = run(&profile, program).unwrap();
                let heights: Vec<_> = trace
                    .motions
                    .iter()
                    .filter(|m| m.command == "RD D9 lift")
                    .map(|m| {
                        assert_eq!(m.power, 0.);
                        m.z
                    })
                    .collect();
                assert_eq!(heights, [sign * 0.2, sign * -0.3, 0.]);
            }
        }
        assert!(machine::compile_ruida_execution_plan(&plan, &project, &profile).is_err());
        profile.supports_z_moves = false;
        assert!(focus::compile(&plan, &project, &profile).is_err());
        profile.supports_z_moves = true;
        profile.rotary_enabled = true;
        assert!(focus::compile(&plan, &project, &profile).is_err());
        profile.rotary_enabled = false;
        project.start_from = beambench_common::StartFromMode::CurrentPosition;
        assert!(focus::compile(&plan, &project, &profile).is_err());
    }

    #[test]
    fn decimal_steps_can_cross_the_initial_height() {
        let (profile, mut project, _) = input();
        let entry = project.layers[0].primary_entry_mut();
        entry.z_offset_mm = 0.3;
        entry.z_step_per_pass_mm = -0.1;
        entry.vector_settings.as_mut().unwrap().passes = 5;
        let plan = beambench_planner::build_plan(&project).unwrap();
        let program = focus::compile(&plan, &project, &profile).unwrap();
        assert_eq!(
            program.stages.iter().map(|(z, _)| *z).collect::<Vec<_>>(),
            [300, 200, 100, 0, -100]
        );
        run(&profile, program).unwrap();
    }

    #[test]
    fn an_early_idle_response_does_not_repeat_a_table_move_or_start_the_file() {
        let (profile, mut project, plan) = input();
        project.layers[0].primary_entry_mut().z_offset_mm = 0.25;
        let (io, mut session) = machine(&profile).unwrap();
        let program = focus::compile(&plan, &project, &profile).unwrap();
        let mut job = session.start_program(program, Arc::default(), 0).unwrap();
        job.tick(&mut session);
        {
            let mut io = io.0.lock().unwrap();
            let board = io.controller_mut();
            assert!(board.settle_manual_motion());
            board.set_table_position_micrometres(BASE, BASE);
        }
        assert_eq!(job.tick(&mut session).state, JobState::Preparing);
        {
            let mut io = io.0.lock().unwrap();
            let board = io.controller_mut();
            assert_eq!(board.recorded_manual_moves().len(), 1);
            assert!(board.files().is_empty() && !board.has_pending_upload());
            board.set_table_position_micrometres(BASE + 250, BASE);
        }
        assert_eq!(job.tick(&mut session).state, JobState::Preparing);
        assert!(session.is_uploading());
    }

    #[test]
    fn bad_later_target_or_missing_readback_prevents_the_first_upload() {
        let (profile, project, plan) = input();
        for missing in [false, true] {
            let (io, mut session) = machine(&profile).unwrap();
            if missing {
                io.0.lock().unwrap().drop_next_sends(100);
            } else {
                io.0.lock()
                    .unwrap()
                    .controller_mut()
                    .set_table_position_micrometres(200, BASE);
            }
            let program = focus::compile(&plan, &project, &profile).unwrap();
            assert!(session.start_program(program, Arc::default(), 0).is_err());
            let io = io.0.lock().unwrap();
            assert!(io.controller().files().is_empty() && !io.controller().has_pending_upload());
            assert!(io.controller().recorded_manual_moves().is_empty());
        }
    }

    #[test]
    fn stop_or_position_error_between_files_never_starts_another_job_or_returns_automatically() {
        let (profile, project, plan) = input();
        for cause in ["cancel", "estop", "drift", "disconnect"] {
            let (io, mut session) = machine(&profile).unwrap();
            let generation = Arc::new(AtomicU64::new(0));
            let program = focus::compile(&plan, &project, &profile).unwrap();
            let mut job = session
                .start_program(program, generation.clone(), 0)
                .unwrap();
            for _ in 0..30 {
                job.tick(&mut session);
                let mut io = io.0.lock().unwrap();
                let board = io.controller_mut();
                if board.settle_manual_motion() {
                    break;
                }
                if !board.complete_execution() {
                    board.settle_completion();
                }
            }
            assert_eq!(
                io.0.lock()
                    .unwrap()
                    .controller()
                    .table_position_micrometres()
                    .0,
                BASE - 500
            );
            match cause {
                "cancel" => {
                    job.cancel(&mut session).unwrap();
                }
                "estop" => {
                    generation.fetch_add(1, Ordering::AcqRel);
                }
                "drift" => {
                    io.0.lock()
                        .unwrap()
                        .controller_mut()
                        .set_table_position_micrometres(BASE - 499, BASE)
                }
                _ => io.0.lock().unwrap().drop_next_sends(100),
            }
            for _ in 0..3 {
                assert!(
                    matches!(
                        job.tick(&mut session).state,
                        JobState::Failed | JobState::Cancelled
                    ),
                    "{cause}"
                );
            }
            let io = io.0.lock().unwrap();
            let board = io.controller();
            assert!(
                !board.output_active() && board.files().is_empty() && !board.has_pending_upload()
            );
            assert_eq!(
                board.recorded_manual_moves(),
                &[(RuidaJogAxis::Z, BASE - 500)]
            );
        }
    }
}
