use super::*;
use beambench_galvo::bsl::{
    calibration::GridCorrection, mark_list::ListCall, staging::CalibratedList,
};
use std::num::NonZeroUsize;

/// One rotary strip prepared for BSL execution.
pub(super) struct PreparedBslRotaryStripPlan<Op> {
    pub(super) job: BslJobPlan<Op>,
    pub(super) turn_steps: i64,
    pub(super) instructions: usize,
}

/// One downward Z-stepped stretch prepared for non-G3 BSL execution.
pub(super) struct PreparedBslZStretchPlan<Op> {
    pub(super) job: BslJobPlan<Op>,
    pub(super) delta_down_mm: f64,
    pub(super) instructions: usize,
}

/// Rotary metadata for a multi-strip prepared BSL run: the first strip lives
/// in `PreparedBslRun::job` (for preflight inspection) and remaining strips
/// live in `rest`.
struct PreparedBslRotaryMeta<Op> {
    first_turn_steps: i64,
    first_instructions: usize,
    rest: Vec<PreparedBslRotaryStripPlan<Op>>,
    steps_per_rotation: f64,
}

/// Generic BSL `03 a0` downward Z-stepping metadata for non-G3 BSL profiles.
struct PreparedBslZMeta<Op> {
    first_delta_down_mm: f64,
    first_instructions: usize,
    rest: Vec<PreparedBslZStretchPlan<Op>>,
    z_axis: beambench_core::galvo::GalvoZAxisConfig,
}

/// Own a job's native calls and both immutable source calibrations together.
pub struct PreparedBslRun<Op = ListCall> {
    pub(super) job: BslJobPlan<Op>,
    grids: crate::ops::bsl_calibration::SourceGrids,
    estimated_secs: f64,
    rotary: Option<PreparedBslRotaryMeta<Op>>,
    z_stepped: Option<PreparedBslZMeta<Op>>,
}

fn single_source(
    mut kinds: impl Iterator<Item = GalvoSourceKind>,
) -> Option<beambench_common::machine::PlannedLaserSource> {
    use beambench_common::machine::PlannedLaserSource;
    let kind = kinds.next()?;
    if kinds.any(|other| other != kind) {
        return None;
    }
    match kind {
        GalvoSourceKind::Fiber => Some(PlannedLaserSource::Fiber),
        GalvoSourceKind::Diode => Some(PlannedLaserSource::Diode),
        _ => None,
    }
}

#[test]
fn mixed_jobs_have_no_single_planned_source() {
    use GalvoSourceKind::{Diode, Fiber};
    assert_eq!(single_source([Fiber, Diode].into_iter()), None);
    assert_eq!(single_source([Diode, Fiber].into_iter()), None);
}

impl PreparedBslRun {
    /// The first list and all subsequent strips or Z stretches, in execution order.
    pub(super) fn jobs(&self) -> impl Iterator<Item = &BslJobPlan<ListCall>> {
        std::iter::once(&self.job)
            .chain(
                self.rotary
                    .iter()
                    .flat_map(|meta| meta.rest.iter().map(|strip| &strip.job)),
            )
            .chain(
                self.z_stepped
                    .iter()
                    .flat_map(|meta| meta.rest.iter().map(|stretch| &stretch.job)),
            )
    }

    pub(super) fn groups(&self) -> impl Iterator<Item = &BslJobGroup<ListCall>> {
        self.jobs().flat_map(|job| &job.groups)
    }

    /// A source can be shown throughout the run only if all groups agree.
    pub(crate) fn planned_source(&self) -> Option<beambench_common::machine::PlannedLaserSource> {
        single_source(self.groups().map(|group| group.source_kind))
    }

    pub fn from_execution_plan(
        plan: &beambench_planner::ExecutionPlan,
        project: &Project,
        profile: &MachineProfile,
        area: Option<PathBuf>,
    ) -> ServiceResult<Self> {
        super::super::galvo_job_settings(project, profile)?;
        if !crate::bsl_runtime::marking_profile_supported(profile) {
            return Err(ServiceError::invalid_input(
                crate::bsl_runtime::NEEDS_OWN_SETTINGS,
            ));
        }
        let grids = lens_grids(area, profile)?;
        Self::prepare(
            plan,
            project,
            profile,
            grids,
            PathMode::Compact,
            BslJobPlan::into_sdk_calls,
            ListCall::instruction_count,
        )
    }
}

#[cfg(any(test, feature = "test-center"))]
/// Keep uncalibrated logical lists separate from lists eligible for execution.
/// Only the latter implement native encoding and staging.
impl PreparedBslRun<BslJobStep> {
    pub(in crate::ops) fn virtual_lists(
        plan: &beambench_planner::ExecutionPlan,
        project: &Project,
        profile: &MachineProfile,
    ) -> ServiceResult<Vec<(i64, f64, BslJobPlan)>> {
        let empty = crate::ops::bsl_calibration::SourceGrids {
            red: None,
            blue: None,
            co2: None,
            uv: None,
        };
        let prepared = Self::prepare(plan, project, profile, empty, PathMode::Virtual, Ok, |_| 1)?;
        let mut lists = Vec::new();
        if let Some(rotary) = prepared.rotary {
            lists.push((rotary.first_turn_steps, 0., prepared.job));
            lists.extend(rotary.rest.into_iter().map(|s| (s.turn_steps, 0., s.job)));
        } else if let Some(z) = prepared.z_stepped {
            lists.push((0, z.first_delta_down_mm, prepared.job));
            lists.extend(z.rest.into_iter().map(|s| (0, s.delta_down_mm, s.job)));
        } else {
            lists.push((0, 0., prepared.job));
        }
        Ok(lists)
    }
}

impl<Op> PreparedBslRun<Op> {
    fn prepare(
        plan: &beambench_planner::ExecutionPlan,
        project: &Project,
        profile: &MachineProfile,
        grids: crate::ops::bsl_calibration::SourceGrids,
        mode: PathMode,
        compile: fn(BslJobPlan) -> ServiceResult<BslJobPlan<Op>>,
        count: fn(&Op) -> usize,
    ) -> ServiceResult<Self> {
        let settings = super::super::galvo_job_settings(project, profile)?;
        if profile.rotary_enabled {
            let rotary_cfg = beambench_galvo::GalvoRotaryConfig::from_profile(profile, settings)
                .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
            let program = super::super::lower_galvo_artwork(
                plan,
                project,
                settings,
                true,
                super::super::CylinderCentre::Workspace,
            )?;
            let strips = beambench_galvo::split_galvo_program(&program, &rotary_cfg);
            if strips.is_empty() {
                return Err(ServiceError::invalid_input(
                    "The enabled artwork contains no marking paths.",
                ));
            }
            let field_center = Point2D::new(
                settings.field_width_mm / 2.0,
                settings.field_height_mm / 2.0,
            );
            let mut estimated_secs =
                beambench_galvo::estimated_turn_secs(&strips, rotary_cfg.steps_per_rotation);
            let mut prepared_strips = Vec::with_capacity(strips.len());
            let mut pending_turn = 0_i64;
            for strip in strips {
                // Turns are relative to the previous planned strip, including
                // strips that become empty after filtering non-marking paths.
                pending_turn = pending_turn.checked_add(strip.turn).ok_or_else(|| {
                    ServiceError::invalid_input("Rotary travel exceeds the controller range.")
                })?;
                let paths = super::super::bsl_artwork::paths_from_program(
                    strip.program,
                    &plan.warnings,
                    project,
                    settings,
                    &grids,
                    field_center,
                    profile.max_power_percent,
                    None,
                    mode,
                )?;
                let strip_job = job_from_paths(paths, profile)?;
                estimated_secs += strip_job.estimated_secs();
                let strip_job = compile(strip_job)?;
                if strip_job.groups.is_empty() {
                    continue;
                }
                let instructions = strip_job
                    .groups
                    .iter()
                    .flat_map(|g| &g.operations)
                    .map(count)
                    .sum();
                prepared_strips.push(PreparedBslRotaryStripPlan {
                    job: strip_job,
                    turn_steps: std::mem::take(&mut pending_turn),
                    instructions,
                });
            }
            if prepared_strips.is_empty() {
                return Err(ServiceError::invalid_input(
                    "The enabled artwork contains no marking paths.",
                ));
            }
            let mut iter = prepared_strips.into_iter();
            let first = iter.next().expect("non-empty rotary strips");
            let rest: Vec<PreparedBslRotaryStripPlan<Op>> = iter.collect();
            return Ok(Self {
                job: first.job,
                grids,
                estimated_secs,
                rotary: Some(PreparedBslRotaryMeta {
                    first_turn_steps: first.turn_steps,
                    first_instructions: first.instructions,
                    rest,
                    steps_per_rotation: rotary_cfg.steps_per_rotation,
                }),
                z_stepped: None,
            });
        }
        // Generic motorized downward Z-stepping (`03 a0`) strictly for non-G3
        // BSL profiles without G3's calibrated focus lift.
        if profile.focus_step_pulses_per_mm().is_none() && profile.has_generic_galvo_z_axis() {
            let program = super::super::lower_galvo_artwork(
                plan,
                project,
                settings,
                true,
                super::super::CylinderCentre::Workspace,
            )?;
            if program
                .strokes
                .iter()
                .any(|stroke| stroke.focus_drop_mm.abs() > 1e-9)
            {
                if let Some(problem) = &program.focus_step_problem {
                    return Err(ServiceError::invalid_input(problem.clone()));
                }
                let depths: Vec<f64> = program
                    .strokes
                    .iter()
                    .map(|stroke| stroke.focus_drop_mm)
                    .collect();
                let planned = beambench_galvo::bsl::z_axis::plan_downward_z_stretches(
                    &depths,
                    settings.z_axis.max_travel_mm,
                )
                .map_err(ServiceError::invalid_input)?;
                let field_center = Point2D::new(
                    settings.field_width_mm / 2.0,
                    settings.field_height_mm / 2.0,
                );
                let mut estimated_secs = 0.0;
                let mut prepared_stretches = Vec::with_capacity(planned.len());
                let mut pending_drop = 0.;
                for (stretch_idx, stretch) in planned.iter().enumerate() {
                    pending_drop += stretch.delta_down_mm;
                    let is_last = stretch_idx + 1 == planned.len();
                    let mut strokes = program.strokes[stretch.start..stretch.end].to_vec();
                    for stroke in &mut strokes {
                        stroke.focus_drop_mm = 0.0;
                    }
                    let smooth_points = if program.smooth_points.len() >= stretch.end {
                        program.smooth_points[stretch.start..stretch.end].to_vec()
                    } else {
                        Vec::new()
                    };
                    let pass_markers = program
                        .pass_markers
                        .iter()
                        .filter(|m| m.first_stroke >= stretch.start && m.first_stroke < stretch.end)
                        .map(|m| beambench_planner::GalvoPassMarker {
                            first_stroke: m.first_stroke - stretch.start,
                            ..*m
                        })
                        .collect();
                    let waits = program
                        .waits
                        .iter()
                        .filter(|w| {
                            (w.before_stroke >= stretch.start && w.before_stroke < stretch.end)
                                || (is_last && w.before_stroke == program.strokes.len())
                        })
                        .map(|w| beambench_planner::GalvoWait {
                            before_stroke: (w.before_stroke - stretch.start)
                                .min(stretch.end - stretch.start),
                            seconds: w.seconds,
                        })
                        .collect();
                    let stretch_program = beambench_planner::GalvoProgram {
                        params: program.params.clone(),
                        strokes,
                        pass_markers,
                        waits,
                        focus_step_problem: None,
                        smooth_points,
                        grayscale_ranges: Vec::new(),
                    };
                    let paths = super::super::bsl_artwork::paths_from_program(
                        stretch_program,
                        &plan.warnings,
                        project,
                        settings,
                        &grids,
                        field_center,
                        profile.max_power_percent,
                        None,
                        mode,
                    )?;
                    let stretch_job = job_from_paths(paths, profile)?;
                    estimated_secs += stretch_job.estimated_secs();
                    let stretch_job = compile(stretch_job)?;
                    if stretch_job.groups.is_empty() {
                        continue;
                    }
                    if pending_drop > 1e-9 {
                        estimated_secs += beambench_galvo::bsl::z_axis::STEP_ESTIMATE_SECS;
                    }
                    let instructions = stretch_job
                        .groups
                        .iter()
                        .flat_map(|g| &g.operations)
                        .map(count)
                        .sum();
                    prepared_stretches.push(PreparedBslZStretchPlan {
                        job: stretch_job,
                        delta_down_mm: std::mem::take(&mut pending_drop),
                        instructions,
                    });
                }
                if !prepared_stretches.is_empty() {
                    let mut iter = prepared_stretches.into_iter();
                    let first = iter.next().expect("non-empty Z stretches");
                    let rest: Vec<PreparedBslZStretchPlan<Op>> = iter.collect();
                    return Ok(Self {
                        job: first.job,
                        grids,
                        estimated_secs,
                        rotary: None,
                        z_stepped: Some(PreparedBslZMeta {
                            first_delta_down_mm: first.delta_down_mm,
                            first_instructions: first.instructions,
                            rest,
                            z_axis: settings.z_axis,
                        }),
                    });
                }
            }
        }
        let paths = paths_from_plan(
            plan,
            project,
            settings,
            &grids,
            profile.max_power_percent,
            profile.focus_step_pulses_per_mm(),
            mode,
        )?;
        let job = job_from_paths(paths, profile)?;
        let estimated_secs = job.estimated_secs();
        let job = compile(job)?;
        if job.groups.is_empty() {
            let mut entries = project
                .layers
                .iter()
                .filter(|layer| !layer.is_tool_layer)
                .flat_map(|layer| &layer.entries)
                .peekable();
            if !project.objects.is_empty()
                && entries.peek().is_some()
                && entries.all(|entry| !entry.output_enabled)
            {
                return Err(ServiceError::invalid_input(
                    "Output is off for every artwork operation in this project. The laser has no marking paths to run.",
                ));
            }
            return Err(ServiceError::invalid_input(
                "The enabled artwork contains no marking paths.",
            ));
        }
        Ok(Self {
            job,
            grids,
            estimated_secs,
            rotary: None,
            z_stepped: None,
        })
    }
}

impl PreparedBslRun {
    /// Run time of the lists as the board runs them, settling delays
    /// included, and of the focus lift's moves between them.
    pub(crate) fn estimated_secs(&self) -> f64 {
        self.estimated_secs
    }

    /// Whether the job moves the focus lift.
    pub(crate) fn moves_lift(&self) -> bool {
        self.groups().any(|group| group.lift_pulses != 0)
    }

    pub(crate) fn fiber_start_us(&self) -> Option<u16> {
        self.job.fiber_start_us()
    }

    pub(crate) fn mopa_oscillator_blocker(&self) -> Option<String> {
        self.jobs().find_map(BslJobPlan::mopa_oscillator_blocker)
    }
}

impl BslJobPlan<ListCall> {
    pub(super) fn fiber_start_us(&self) -> Option<u16> {
        use super::OscillatorCommand::{NDisableLaser, NEnableLaser};
        let plan = self.fiber_oscillator.as_ref()?;
        match (&plan.job_ready, &plan.job_exit, &plan.stopped_job_cleanup) {
            (
                NEnableLaser { delay_us },
                NDisableLaser { delay_us: 0 },
                NDisableLaser { delay_us: 0 },
            ) => Some(*delay_us),
            _ => None,
        }
    }

    /// If this job includes a MOPA fiber group without a valid oscillator
    /// startup plan, explain why in plain language for preflight checks.
    fn mopa_oscillator_blocker(&self) -> Option<String> {
        if self.fiber_start_us().is_some() {
            return None;
        }
        let mopa = self.groups.iter().find(|group| {
            group.source_kind == GalvoSourceKind::Fiber && group.g3_laser_mode == Some(3)
        })?;
        if self
            .groups
            .iter()
            .any(|group| group.source_id != mopa.source_id)
        {
            return Some(
                "Beam Bench cannot mix MOPA fiber and another laser source in one galvo job yet. Run each laser source separately."
                    .into(),
            );
        }
        if self
            .groups
            .windows(2)
            .any(|pair| pair[0].lift_pulses == pair[1].lift_pulses)
        {
            return Some(
                "Fiber marking requires one calibrated fiber group per focus height.".into(),
            );
        }
        let Some(timing) = mopa.g3_mo_timing else {
            return Some(
                "This laser's profile is missing the saved MOPA master oscillator timing. Re-import the laser's factory settings in Machine Setup."
                    .into(),
            );
        };
        match timing.leak_type {
            None => Some(
                "This laser's profile is missing the saved MOPA leak mode (leakType). Re-import the laser's factory settings in Machine Setup."
                    .into(),
            ),
            Some(0) => {
                if u16::try_from(timing.open_us).is_err() {
                    Some(format!(
                        "Fiber oscillator startup for {} requires {} µs, which exceeds the command limit of 65535 µs.",
                        mopa.source_id, timing.open_us
                    ))
                } else {
                    Some(
                        "MOPA fiber marking requires saved master oscillator startup timing.".into(),
                    )
                }
            }
            Some(mode) => Some(format!(
                "This laser uses MOPA leak mode {mode}, which Beam Bench does not support yet (only leak mode 0 is verified)."
            )),
        }
    }
}

impl PreparedBslRun {
    pub(crate) fn instruction_count(&self) -> usize {
        if let Some(rotary) = &self.rotary {
            return rotary.first_instructions
                + rotary.rest.iter().map(|s| s.instructions).sum::<usize>();
        }
        if let Some(z_stepped) = &self.z_stepped {
            return z_stepped.first_instructions
                + z_stepped.rest.iter().map(|s| s.instructions).sum::<usize>();
        }
        self.groups()
            .flat_map(|g| &g.operations)
            .map(ListCall::instruction_count)
            .sum()
    }

    /// Encode this prepared BSL job into native controller lists (either a
    /// single flat job or a multi-strip rotary job).
    pub(crate) fn encode_native(&self) -> ServiceResult<crate::bsl_runtime::BslEncodedWork> {
        if let Some(reason) = self.mopa_oscillator_blocker() {
            return Err(ServiceError::invalid_state(reason));
        }
        let startup = self.fiber_start_us();
        if let Some(rotary) = &self.rotary {
            let mut encoded_strips = Vec::with_capacity(1 + rotary.rest.len());
            let first_lists = self.sequence()?;
            let first_encoded = beambench_galvo::bsl::native::prepare_job(&first_lists, startup)
                .map_err(ServiceError::invalid_state)?;
            encoded_strips.push(crate::bsl_runtime::PreparedBslRotaryStrip {
                encoded: first_encoded,
                turn_steps: rotary.first_turn_steps,
                instructions: rotary.first_instructions,
            });
            for strip in &rotary.rest {
                let lists = self.lists_for(&strip.job)?;
                let encoded =
                    beambench_galvo::bsl::native::prepare_job(&lists, strip.job.fiber_start_us())
                        .map_err(ServiceError::invalid_state)?;
                encoded_strips.push(crate::bsl_runtime::PreparedBslRotaryStrip {
                    encoded,
                    turn_steps: strip.turn_steps,
                    instructions: strip.instructions,
                });
            }
            return Ok(crate::bsl_runtime::BslEncodedWork::Rotary {
                strips: encoded_strips,
                steps_per_rotation: rotary.steps_per_rotation,
            });
        }
        if let Some(z_stepped) = &self.z_stepped {
            let mut encoded_stretches = Vec::with_capacity(1 + z_stepped.rest.len());
            let first_lists = self.sequence()?;
            let first_encoded = beambench_galvo::bsl::native::prepare_job(&first_lists, startup)
                .map_err(ServiceError::invalid_state)?;
            encoded_stretches.push(crate::bsl_runtime::PreparedBslZStretch {
                encoded: first_encoded,
                delta_down_mm: z_stepped.first_delta_down_mm,
                instructions: z_stepped.first_instructions,
            });
            for stretch in &z_stepped.rest {
                let lists = self.lists_for(&stretch.job)?;
                let encoded =
                    beambench_galvo::bsl::native::prepare_job(&lists, stretch.job.fiber_start_us())
                        .map_err(ServiceError::invalid_state)?;
                encoded_stretches.push(crate::bsl_runtime::PreparedBslZStretch {
                    encoded,
                    delta_down_mm: stretch.delta_down_mm,
                    instructions: stretch.instructions,
                });
            }
            return Ok(crate::bsl_runtime::BslEncodedWork::ZStepped {
                stretches: encoded_stretches,
                z_axis: z_stepped.z_axis,
            });
        }
        let lists = self.sequence()?;
        let encoded = beambench_galvo::bsl::native::prepare_job(&lists, startup)
            .map_err(ServiceError::invalid_state)?;
        Ok(crate::bsl_runtime::BslEncodedWork::Flat(encoded))
    }

    /// Each depth pass and the cumulative instruction count through its marker.
    pub(crate) fn pass_markers(&self) -> Vec<(beambench_common::DepthPassProgress, usize)> {
        self.groups()
            .flat_map(|group| &group.operations)
            .scan(0, |index, call| {
                *index += call.instruction_count();
                Some((*index, call))
            })
            .filter_map(|(index, call)| match *call {
                ListCall::PassStart { pass, total, round } => Some((
                    beambench_common::DepthPassProgress { pass, total, round },
                    index,
                )),
                _ => None,
            })
            .collect()
    }

    pub(super) fn fixed_focus(&self) -> ServiceResult<String> {
        check_focus_offsets(
            self.groups()
                .map(|group| group.focus.unwrap_or_default().z_offset_mm),
        )
    }

    pub(super) fn lists_for<'a>(
        &'a self,
        job: &'a BslJobPlan<ListCall>,
    ) -> ServiceResult<Vec<CalibratedList<'a>>> {
        job.groups
            .iter()
            .map(|group| {
                group.staging_with_grid(super::super::bsl_artwork::source_grid(
                    &self.grids,
                    group.source_kind,
                    &group.source_id,
                )?)
            })
            .collect()
    }

    /// Validate every group before the first handoff, keeping the execution
    /// plan's order and retaining its calibration bytes throughout the job.
    pub fn sequence(&self) -> ServiceResult<Vec<CalibratedList<'_>>> {
        self.fixed_focus()?;
        self.lists_for(&self.job)
    }
}

/// Own the same verified grid bytes used during path preparation.
#[derive(Serialize)]
pub struct PreparedBslGroup {
    pub group: NonZeroUsize,
    pub plan: BslJobGroup<ListCall>,
    pub warnings: Vec<PlanWarning>,
    #[serde(skip)]
    grid: GridCorrection,
}

impl PreparedBslGroup {
    pub fn staging(&self) -> ServiceResult<CalibratedList<'_>> {
        self.plan.staging_with_grid(&self.grid)
    }
}

impl BslJobGroup<ListCall> {
    pub(super) fn staging_with_grid<'a>(
        &'a self,
        grid: &'a GridCorrection,
    ) -> ServiceResult<CalibratedList<'a>> {
        CalibratedList::new(
            self.source_setup()?,
            self.calibration.as_ref().ok_or_else(|| {
                ServiceError::invalid_state("Uncalibrated virtual lists cannot be staged.")
            })?,
            grid,
            self.delay_mode,
            &self.operations,
        )
        .map(|list| {
            list.with_lift(self.lift_pulses)
                .with_source_start(self.source_start_us)
        })
        .map_err(ServiceError::invalid_input)
    }
}

/// Prepare a single group and its calibrated controller setup without a device.
pub fn prepare_bsl_staging_group(
    project: Project,
    profile: &MachineProfile,
    area: Option<PathBuf>,
    group: NonZeroUsize,
) -> ServiceResult<PreparedBslGroup> {
    staging_group(project, profile, area, group, PathMode::Explicit)
}

pub struct BslStagingSummary {
    pub source_id: String,
    pub focus: Option<BslFocusSetting>,
    pub instructions: usize,
}

pub fn summarize_bsl_staging_group(
    project: Project,
    profile: &MachineProfile,
    area: Option<PathBuf>,
    group: NonZeroUsize,
) -> ServiceResult<BslStagingSummary> {
    let plan = staging_group(project, profile, area, group, PathMode::Compact)?.plan;
    Ok(BslStagingSummary {
        source_id: plan.source_id,
        focus: plan.focus,
        instructions: plan
            .operations
            .iter()
            .map(ListCall::instruction_count)
            .sum(),
    })
}

fn staging_group(
    project: Project,
    profile: &MachineProfile,
    area: Option<PathBuf>,
    group: NonZeroUsize,
    mode: PathMode,
) -> ServiceResult<PreparedBslGroup> {
    let grids = lens_grids(area, profile)?;
    let mut artwork = plan_paths(project, profile, &grids, mode)?;
    let count = artwork.groups.len();
    let selected = artwork
        .groups
        .into_iter()
        .nth(group.get() - 1)
        .ok_or_else(|| {
            ServiceError::invalid_input(format!(
                "Galvo job group {group} is unavailable. The plan contains {count} groups."
            ))
        })?;
    let grid = grids
        .into_kind(selected.source_kind)
        .ok_or_else(|| ServiceError::invalid_input("The selected source has no calibration."))?;
    artwork.groups = vec![selected];
    let job = job_from_paths(artwork, profile)?.into_sdk_calls()?;
    let prepared = PreparedBslGroup {
        group,
        plan: job.groups.into_iter().next().expect("one selected group"),
        warnings: job.warnings,
        grid,
    };
    prepared.staging()?;
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::super::tests::staged_with_empty_middle;

    #[test]
    fn z_stretches_preserve_markers_and_travel_across_an_empty_pass() {
        let mut run = staged_with_empty_middle(false);
        let markers = run.pass_markers();
        assert_eq!(
            markers.iter().map(|(tag, _)| tag.pass).collect::<Vec<_>>(),
            vec![1, 3]
        );
        let z = run.z_stepped.as_ref().unwrap();
        assert_eq!(z.rest.len(), 1);
        assert!((z.rest[0].delta_down_mm - 0.2).abs() < 1e-9);
        assert!(markers[1].1 > z.first_instructions);
        assert!(markers[1].1 < run.instruction_count());
        assert!(run.mopa_oscillator_blocker().is_none());
        run.z_stepped.as_mut().unwrap().rest[0].job.fiber_oscillator = None;
        assert!(run.mopa_oscillator_blocker().is_some());
    }

    #[test]
    fn an_empty_middle_strip_retains_its_turn_and_each_strip_needs_oscillator_timing() {
        let mut run = staged_with_empty_middle(true);
        let rotary = run.rotary.as_ref().unwrap();
        assert_eq!(rotary.rest.len(), 1);
        assert_eq!(rotary.rest[0].turn_steps, -640);
        assert!(run.mopa_oscillator_blocker().is_none());
        run.rotary.as_mut().unwrap().rest[0].job.fiber_oscillator = None;
        assert!(run.mopa_oscillator_blocker().is_some());
    }
}
