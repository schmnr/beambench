//! Galvo marking machine support.
//!
//! Board-independent pieces live here: the neutral command list
//! ([`command`]), the compiler from a planner galvo program ([`compiler`]), a
//! virtual board that executes the list ([`virtual_board`]) and the read-only
//! USB identity listing ([`usb_identity`]).
//!
//! [`GalvoSession`] and [`GalvoJob`] below are an emulated session used as a
//! test fixture. It has no transport: stop and jog only change local state.
//! Beam Bench refuses to connect it as a machine.
pub mod bsl;
pub mod command;
pub mod compiler;
pub mod field_cal;
pub mod jcz;
pub mod rotary;
pub mod usb_identity;
pub mod virtual_board;

pub use command::{FIELD_CENTRE, FieldPoint, GalvoCommand, GalvoCommandList, GalvoListParams};
pub use compiler::{
    GalvoCompileConfig, GalvoCompileError, compile_galvo_program,
    compile_galvo_program_with_pass_starts, field_point,
};
pub use rotary::{
    GalvoRotaryConfig, GalvoRotaryError, GalvoRotaryStrip, SplitConfig, estimated_turn_secs,
    rotary_centerline_frame_points, split_for_rotary, split_galvo_program, total_turn,
};
pub use virtual_board::{
    VirtualBoardError, VirtualBoardState, VirtualGalvoBoard, VirtualMark, VirtualStep,
};

use beambench_common::machine::{
    ControllerModel, JobProgress, JobState, MachinePosition, MachineRunState, MachineStatus,
    SessionState,
};
use beambench_planner::ExecutionPlan;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GalvoSession {
    pub model: ControllerModel,
    pub device_path: String,
    pub session_state: SessionState,
    pub machine_status: MachineStatus,
}

#[derive(Debug, Clone)]
pub struct GalvoJob {
    progress: JobProgress,
    started_at: DateTime<Utc>,
    frame: bool,
}

impl GalvoSession {
    pub fn connect(model: ControllerModel, device_path: String) -> Self {
        Self {
            model,
            device_path,
            session_state: SessionState::Ready,
            machine_status: MachineStatus {
                run_state: MachineRunState::Idle,
                machine_position: MachinePosition::default(),
                work_position: MachinePosition::default(),
                feed_rate: 0.0,
                spindle_speed: 0.0,
                feed_override: 100,
                spindle_override: 100,
                rapid_override: 100,
                pin_states: String::new(),
                run_substate: None,
                machine_position_unavailable: false,
                work_position_unavailable: false,
                position_unavailable: false,
                spindle_enabled: None,
                invalid_spindle_speed: false,
            },
        }
    }

    pub fn disconnect(&mut self) {
        self.session_state = SessionState::Disconnected;
        self.machine_status.run_state = MachineRunState::Idle;
    }

    pub fn status(&self) -> MachineStatus {
        self.machine_status.clone()
    }

    pub fn frame_job(&mut self) -> GalvoJob {
        self.machine_status.run_state = MachineRunState::Run;
        GalvoJob::new(3, true)
    }

    pub fn start_job(&mut self, plan: &ExecutionPlan) -> GalvoJob {
        self.machine_status.run_state = MachineRunState::Run;
        GalvoJob::new(plan.segments.len().max(1), false)
    }
}

impl GalvoJob {
    fn new(total_lines: usize, frame: bool) -> Self {
        Self {
            progress: JobProgress {
                state: JobState::Running,
                total_lines,
                queued_lines: total_lines,
                sent_lines: 0,
                acknowledged_lines: 0,
                elapsed_secs: 0.0,
                estimated_remaining_secs: total_lines as f64,
                buffer_fill_bytes: 0,
                error_message: None,
                buckets: Vec::new(),
                continuous_frame: None,
                grbl_pause: None,
                depth_pass: None,
                planned_laser_source: None,
                resent_line_batches: 0,
                part: None,
            },
            started_at: Utc::now(),
            frame,
        }
    }

    pub fn tick(&mut self) -> JobProgress {
        if self.progress.state == JobState::Running {
            self.progress.sent_lines =
                (self.progress.sent_lines + 1).min(self.progress.total_lines);
            self.progress.acknowledged_lines =
                (self.progress.acknowledged_lines + 1).min(self.progress.total_lines);
            self.progress.queued_lines = self
                .progress
                .total_lines
                .saturating_sub(self.progress.sent_lines);
            self.progress.elapsed_secs =
                (Utc::now() - self.started_at).num_milliseconds() as f64 / 1000.0;
            self.progress.estimated_remaining_secs =
                self.progress
                    .total_lines
                    .saturating_sub(self.progress.acknowledged_lines) as f64;
            if self.progress.acknowledged_lines >= self.progress.total_lines {
                self.progress.state = JobState::Completed;
            }
        }
        self.progress.clone()
    }

    pub fn cancel(&mut self) -> JobProgress {
        self.progress.state = JobState::Cancelled;
        self.progress.clone()
    }

    pub fn progress(&self) -> JobProgress {
        self.progress.clone()
    }

    pub fn is_frame(&self) -> bool {
        self.frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_planner::ExecutionPlan;
    use uuid::Uuid;

    fn sample_plan() -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "abc".to_string(),
            created_at: Utc::now(),
            bounds: beambench_common::Bounds::new(
                beambench_common::Point2D::new(0.0, 0.0),
                beambench_common::Point2D::new(10.0, 10.0),
            ),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments: Vec::new(),
            layer_order: Vec::new(),
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        }
    }

    #[test]
    fn galvo_job_runs_to_completion() {
        let mut session =
            GalvoSession::connect(ControllerModel::Ezcad2, "/dev/usb/galvo0".to_string());
        let mut job = session.start_job(&sample_plan());
        let progress = job.tick();
        assert!(matches!(progress.state, JobState::Completed));
    }
}

#[cfg(test)]
fn wobble_fixture(
    passes: u32,
    rounds: u32,
    step_mm: f64,
) -> (
    beambench_core::Project,
    ExecutionPlan,
    beambench_core::galvo::GalvoProfileSettings,
) {
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_core::{
        Layer, ObjectData, OperationType, Project, ProjectObject, ShapeKind, galvo::*,
    };
    use beambench_planner::{DepthMapOutput, PlannerInput, build_plan_with_input};
    let mut project = Project::new("Contours");
    project.workspace.bed_width_mm = 100.;
    project.workspace.bed_height_mm = 100.;
    let mut layer = Layer::new("Line", OperationType::Line);
    layer.global_passes = rounds;
    let entry = layer.primary_entry_mut();
    entry.vector_settings.as_mut().unwrap().passes = passes;
    entry.galvo = Some(GalvoEntrySettings {
        wobble: Some(GalvoWobble {
            enabled: true,
            diameter_mm: 0.2,
            step_mm,
        }),
        ..Default::default()
    });
    project.objects.push(ProjectObject::new(
        "Square",
        layer.id,
        Bounds::new(Point2D::new(45., 45.), Point2D::new(55., 55.)),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: 10.,
            height: 10.,
            corner_radius: 0.,
        },
    ));
    project.layers = vec![layer];
    let input = PlannerInput::new(Default::default(), Default::default(), Default::default())
        .with_depth_map_output(DepthMapOutput::Galvo);
    let plan = build_plan_with_input(&project, &input).unwrap();
    let settings = GalvoProfileSettings {
        field_width_mm: 100.,
        field_height_mm: 100.,
        sources: vec![GalvoSource::default()],
        ..Default::default()
    };
    (project, plan, settings)
}

#[test]
fn warped_wobble_preserves_turns_and_duration_across_sub_layers() {
    use beambench_common::geometry::Point2D;
    use beambench_core::galvo::{CylinderAxis, CylinderCorrection};
    use beambench_planner::{
        CylinderWarp, PlanSegment, estimate_galvo_duration_secs, galvo::lower_plan_to_bsl,
    };
    let (mut project, mut plan, settings) = wobble_fixture(1, 2, 0.2);
    let mut second = project.layers[0].clone();
    let new_layer = beambench_core::Layer::new("Second", beambench_core::OperationType::Line);
    second.id = new_layer.id;
    second.entries[0].id = new_layer.primary_entry().id;
    let mut other = plan.segments.clone();
    for segment in &mut other {
        if let PlanSegment::GalvoPath {
            path,
            layer_id,
            cut_entry_id,
            wait,
            ..
        } = segment
        {
            *layer_id = second.id.to_string();
            *cut_entry_id = second.primary_entry().id.to_string();
            path.translate(2., 0.);
            wait.before_s = 0.2;
        }
    }
    project.layers.push(second);
    plan.segments.extend(other);
    let mut materialized = plan.clone();
    for segment in &mut materialized.segments {
        if let PlanSegment::GalvoPath {
            path,
            layer_id,
            cut_entry_id,
            source_object_id,
            wait,
            power_percent,
            speed_mm_min,
            ..
        } = segment
        {
            *segment = PlanSegment::Vector {
                polyline: path.points().collect(),
                closed: false,
                power_percent: *power_percent,
                speed_mm_min: *speed_mm_min,
                layer_id: layer_id.clone(),
                cut_entry_id: cut_entry_id.clone(),
                source_object_id: source_object_id.clone(),
                source_subpath_index: None,
                perforation_enabled: false,
                perforation_on_ms: 0.,
                perforation_off_ms: 0.,
                wait: *wait,
            };
        }
    }
    let center = Point2D::new(50., 50.);
    let warp = CylinderWarp::new(
        &CylinderCorrection {
            enabled: true,
            diameter_mm: 75.,
            axis: CylinderAxis::X,
            concave: false,
        },
        250.,
        center,
        50.,
    )
    .unwrap();
    let lower = |plan: &ExecutionPlan| {
        warp.check_plan(plan).unwrap();
        let mut program = lower_plan_to_bsl(plan, &project, &settings, 1000).unwrap();
        warp.apply(&mut program).unwrap();
        program
    };
    let flat = |plan| lower_plan_to_bsl(plan, &project, &settings, 1000).unwrap();
    assert_eq!(flat(&plan).bounds(), flat(&materialized).bounds());
    let compact = lower(&plan);
    let expanded = lower(&materialized);
    assert_eq!(compact.strokes.len(), 4);
    assert_eq!(compact.waits, expanded.waits);
    assert_eq!(compact.bounds(), expanded.bounds());
    assert_eq!(
        estimate_galvo_duration_secs(&compact, &settings.timing, center),
        estimate_galvo_duration_secs(&expanded, &settings.timing, center)
    );
    assert_eq!(
        compile_galvo_program(&compact, &settings, &Default::default()).unwrap(),
        compile_galvo_program(&expanded, &settings, &Default::default()).unwrap()
    );
}
