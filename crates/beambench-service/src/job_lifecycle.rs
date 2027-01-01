use beambench_common::machine::{ContinuousFrameProgress, PartProgress};
use uuid::Uuid;

use crate::ops::machine::PreparedFrame;
use crate::power::SleepGuard;

/// Installation and cleanup are protected by the job lock. The finish request
/// only needs the resources mutex to disarm the next lap.
#[derive(Default)]
pub(crate) struct JobResources {
    pub(crate) _sleep: Option<SleepGuard>,
    pub(crate) repeat: Option<PreparedFrame>,
    pub(crate) continuous_frame_id: Option<Uuid>,
    pub(crate) is_frame: bool,
    /// True when the active continuous frame belongs to the Guided Red-Dot
    /// Alignment Wizard and accepts live pointer offset/scale updates.
    pub(crate) red_dot_alignment: bool,
    /// Emergency-stop generation when the job started. A repeated frame never
    /// restarts after a later emergency stop.
    pub(crate) estop_generation: u64,
    /// Set for a job that makes a part of the open project. Frames and
    /// generated test jobs leave it empty.
    pub(crate) run: Option<RunRecord>,
}

/// What a completed job is credited to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunRecord {
    pub(crate) run_id: Uuid,
    /// Only normal jobs can be repeated. A continuation or a test has no repeat recipe.
    pub(crate) repeat_options: Option<crate::ops::planning::SessionJobOptions>,
    pub(crate) project_id: Uuid,
    pub(crate) part: Option<PartProgress>,
    /// The serial texts the job engraves. Only these step when it completes.
    pub(crate) advancing_text_ids: Vec<Uuid>,
}
impl JobResources {
    pub(crate) fn continuous_frame(&self) -> Option<ContinuousFrameProgress> {
        self.continuous_frame_id.map(|id| ContinuousFrameProgress {
            id,
            finishing: self.repeat.is_none(),
        })
    }
}
