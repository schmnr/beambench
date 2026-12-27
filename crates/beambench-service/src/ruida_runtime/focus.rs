//! A Ruida file is planar. For a motorized table, compile a series of
//! independent Machine Zero files. No jog command is embedded in a file.
use super::*;
use crate::ops::{machine, output};
use beambench_common::StartFromMode;
use beambench_core::{MachineProfile, Project, RuidaTableAxis};
use beambench_planner::{ExecutionPlan, PlanSegment};
use std::collections::VecDeque;

pub(crate) struct Program {
    pub(crate) stages: VecDeque<(i32, RuidaCompiledJob)>,
    pub(crate) lift: Option<(RuidaJogAxis, f64)>,
}

pub(crate) fn compile(
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> Result<Program, String> {
    if output::require_planar_output(plan, &project.layers, "Ruida").is_ok() {
        return Ok(Program {
            stages: VecDeque::from([(
                0,
                machine::compile_ruida_execution_plan(plan, project, profile)?,
            )]),
            lift: None,
        });
    }
    if !plan.failed_entries.is_empty() || plan.has_depth_passes() {
        return Err("Ruida table steps need a complete job without 3D slices.".into());
    }
    if !profile.supports_z_moves || profile.ruida_table_axis == RuidaTableAxis::Disabled {
        return Err(
            "Select the motorized Ruida table axis and enable job focus moves in Device Settings."
                .into(),
        );
    }
    if profile.rotary_enabled
        || output::machine_start_from(project.start_from, profile) != StartFromMode::AbsoluteCoords
    {
        return Err("Ruida table steps need Absolute Coordinates with rotary mode off to keep passes aligned.".into());
    }
    let axis = match profile.ruida_table_axis {
        RuidaTableAxis::Z => RuidaJogAxis::Z,
        RuidaTableAxis::U => RuidaJogAxis::U,
        RuidaTableAxis::Disabled => unreachable!(),
    };
    beambench_ruida::jog_speed_command(profile.z_move_feed_mm_min).map_err(|e| e.to_string())?;
    let mut entries = HashMap::new();
    for layer in &project.layers {
        for entry in &layer.entries {
            if entries
                .insert(entry.id.to_string(), (entry, layer))
                .is_some()
            {
                return Err("Ambiguous cut entry for a Ruida table step.".into());
            }
        }
    }

    // Preserve planner order, including interleaved fill batches. Compute
    // absolute destinations from the starting datum, never from a count of
    // stage transitions. Retain each segment's original power, pauses and air.
    let mut stage = plan.clone();
    let mut stages = VecDeque::new();
    let mut offset = None;
    for mut segment in std::mem::take(&mut stage.segments) {
        let id = match &segment {
            PlanSegment::Travel { .. } => continue, // RD generates travel from each first vertex.
            PlanSegment::Vector { cut_entry_id, .. }
            | PlanSegment::Dot { cut_entry_id, .. }
            | PlanSegment::Raster { cut_entry_id, .. } => cut_entry_id,
            _ => return Err("Unsupported operation in a Ruida focus job.".into()),
        };
        let &(entry, layer) = entries
            .get(id)
            .ok_or("Missing cut settings for a Ruida focus pass.")?;
        let pass = segment.wait().pass;
        if layer.global_passes > 1 && layer.focus_step_mm != 0. {
            return Err(
                "Use the cut entry's Z step per pass for a Ruida table, not galvo focus rounds."
                    .into(),
            );
        }
        let mm = entry.z_offset_mm + f64::from(pass) * entry.z_step_per_pass_mm;
        let um = (mm
            * if profile.z_reverse_direction {
                -1000.
            } else {
                1000.
            })
        .round();
        if !um.is_finite() || um.abs() > f64::from(i32::MAX) || (mm.abs() > 1e-10 && um == 0.) {
            return Err("Ruida focus target is outside the table's micrometre resolution.".into());
        }
        let next = um as i32;
        if let Some(prev) = offset
            && prev != next
        {
            stages.push_back((
                prev,
                machine::compile_ruida_stage(&stage, project, profile)?,
            ));
            stage.segments.clear();
        }
        offset = Some(next);
        if let Some(wait) = segment.wait_mut() {
            wait.pass = 0;
        }
        stage.segments.push(segment);
    }
    stages.push_back((
        offset.ok_or("No Ruida focus passes.")?,
        machine::compile_ruida_stage(&stage, project, profile)?,
    ));
    if stages.iter().all(|(z, _)| *z == 0) {
        return Err("No planned Ruida focus change. Check the pass settings.".into());
    }
    Ok(Program {
        stages,
        lift: Some((axis, profile.z_move_feed_mm_min)),
    })
}

pub(super) struct Sequence {
    axis: RuidaJogAxis,
    feed: f64,
    origin: i32,
    expected: i32,
    pub(super) moving: Option<(i32, Instant)>,
    stages: VecDeque<(i32, RuidaCompiledJob)>,
    total: usize,
    pub(super) finished: usize,
    generation: Arc<AtomicU64>,
    before: u64,
}

impl Sequence {
    pub(super) fn check_stop(&self) -> Result<(), String> {
        if self.generation.load(Ordering::Acquire) != self.before {
            return Err("Ruida focus sequence interrupted by Stop.".into());
        }
        Ok(())
    }

    pub(super) fn verify(&self, session: &mut RuidaRuntimeSession) -> Result<(), String> {
        self.check_stop()?;
        let (actual, _) = session
            .runtime
            .verified_lift(self.axis)
            .map_err(|e| e.to_string())?;
        if actual != self.expected {
            return Err(format!(
                "Ruida table position changed. Expected {} µm, read {actual} µm.",
                self.expected
            ));
        }
        self.check_stop()
    }

    // Progress only after confirmed file cleanup. Return to the initial
    // height on success only. Failures and cancellation never send a return.
    pub(super) fn advance(&mut self, session: &mut RuidaRuntimeSession) -> Result<bool, String> {
        self.check_stop()?;
        if let Some((target, deadline)) = self.moving {
            if Instant::now() > deadline {
                return Err("Ruida table did not confirm arrival in time.".into());
            }
            if !session
                .runtime
                .lift_arrived(self.axis, self.expected)
                .map_err(|e| e.to_string())?
            {
                return Ok(false);
            }
            self.expected = target;
            self.verify(session)?;
            session.machine_status = machine_status_from_snapshot(&session.runtime.snapshot());
            self.moving = None;
            session.moving_focus_table = false;
        }
        let next = self.stages.front().map_or(self.origin, |(z, _)| *z);
        if next != self.expected {
            let seconds = f64::from(next.abs_diff(self.expected)) * 0.06 / self.feed;
            self.moving = Some((
                next,
                Instant::now() + Duration::from_secs_f64(seconds + 10.),
            ));
            let result = session
                .runtime
                .move_lift(self.axis, self.expected, next, self.feed);
            session.machine_status = machine_status_from_snapshot(&session.runtime.snapshot());
            session.moving_focus_table = result.is_ok()
                || matches!(
                    session.runtime.phase(),
                    RuidaRuntimePhase::ManualMotion | RuidaRuntimePhase::RecoveryRequired
                );
            result.map_err(|e| e.to_string())?;
            return Ok(false);
        }
        self.verify(session)?;
        if let Some((_, file)) = self.stages.pop_front() {
            let snapshot = session
                .runtime
                .begin_upload(&file)
                .map_err(|e| e.to_string())?;
            session.machine_status = machine_status_from_snapshot(&snapshot);
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) fn progress(&self) -> (usize, usize) {
        (self.total + 1, self.finished)
    }
}

impl RuidaRuntimeSession {
    /// Check all destinations during preflight and again at launch. Only
    /// the launch reading is used as the datum for actual moves.
    pub(crate) fn check_lift_targets(
        &mut self,
        program: &Program,
        axis: RuidaJogAxis,
    ) -> Result<i32, String> {
        if self.runtime.phase() != RuidaRuntimePhase::Ready {
            return Err("Wait for an idle Ruida controller with no pending file.".into());
        }
        let (origin, travel) = self
            .runtime
            .verified_lift(axis)
            .map_err(|e| e.to_string())?;
        for (offset, _) in &program.stages {
            if !origin
                .checked_add(*offset)
                .is_some_and(|dest| (0..=travel).contains(&dest))
            {
                return Err("Ruida focus move exceeds the reported table travel.".into());
            }
        }
        Ok(origin)
    }

    pub(crate) fn start_program(
        &mut self,
        mut program: Program,
        generation: Arc<AtomicU64>,
        before: u64,
    ) -> Result<RuidaRuntimeJob, String> {
        let Some((axis, feed)) = program.lift else {
            return self.start_job(&program.stages.front().ok_or("Empty Ruida job.")?.1, false);
        };
        let origin = self.check_lift_targets(&program, axis)?;
        for (z, _) in &mut program.stages {
            *z += origin;
        }
        let sequence = Sequence {
            axis,
            feed,
            origin,
            expected: origin,
            moving: None,
            total: program.stages.len(),
            stages: program.stages,
            finished: 0,
            generation,
            before,
        };
        sequence.check_stop()?;
        let mut job = self.preparing_job(false);
        job.focus = Some(Box::new(sequence));
        Ok(job)
    }
}
