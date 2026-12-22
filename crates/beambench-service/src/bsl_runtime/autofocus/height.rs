//! G3 height calibration. The factory track locates the pilots and provides
//! an optical datum. Distances between samples come from the lift counter.
//! No limit seeking, controller settings writes or changes to the bed overlay.
use super::*;
use bsl_height::spot::FocusSpot;
use std::fmt::Write;

const STEP: f64 = 2.;
const INVALID: &str =
    "Height calibration does not match this setup. Restore factory calibration or scan again.";
const CHANGED: &str = "The calibration session changed. Start a new scan.";
const TRACK: &str =
    "Height readings did not follow the lift. Check the empty bed, camera and lift.";
pub(super) const OUTSIDE: &str =
    "Outside the measured height range. Adjust the lift and try again.";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HeightAction {
    Status,
    Measure,
    Scan,
    Save {
        draft: Uuid,
    },
    TestStatus {
        source: String,
    },
    UseTestRow {
        source: String,
        test_id: Uuid,
        row: u8,
    },
    SaveTest {
        source: String,
    },
    ResetTest {
        source: String,
    },
    Restore,
}

impl HeightAction {
    pub fn request(&self, ctx: &ServiceContext) -> ServiceResult<FocusRequest> {
        match self {
            Self::Status | Self::Restore => FocusRequest::capture_with_reconcile(ctx, |_| {}),
            _ => FocusRequest::capture(ctx),
        }
    }
}

#[derive(Serialize, Clone)]
pub struct HeightProgress {
    pub completed: usize,
    pub total: usize,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HeightResult {
    Status {
        local: bool,
    },
    TestStatus {
        height_mm: Option<f64>,
        test: Option<TestRows>,
    },
    Measured {
        height_mm: f64,
    },
    Scanned {
        draft: Uuid,
        points: usize,
    },
    Saved {
        height_mm: f64,
    },
    Restored,
}

#[derive(Clone, Serialize)]
pub struct TestRows {
    id: Uuid,
    step_mm: f64,
}

pub(crate) struct CompletedTest {
    rows: TestRows,
    profile: MachineProfile,
    source: String,
    axes: [u32; 2],
    epoch: u64,
    generation: u64,
}

impl CompletedTest {
    pub(crate) fn new(
        profile: MachineProfile,
        source: String,
        step_mm: f64,
        axes: [u32; 2],
        epoch: u64,
        generation: u64,
    ) -> Self {
        Self {
            rows: TestRows {
                id: Uuid::new_v4(),
                step_mm,
            },
            profile,
            source,
            axes,
            epoch,
            generation,
        }
    }

    fn matches(&self, profile: &MachineProfile, source: &str, epoch: u64, generation: u64) -> bool {
        &self.profile == profile
            && self.source == source
            && self.epoch == epoch
            && self.generation == generation
    }

    fn offset(&self, id: Uuid, row: u8, axes: [u32; 2]) -> ServiceResult<f64> {
        use beambench_core::quality_test::G3FocusTest;
        if self.rows.id != id
            || self.axes != axes
            || !(1..=G3FocusTest::ROWS).contains(&usize::from(row))
        {
            return Err(ServiceError::invalid_state(TEST_CHANGED));
        }
        Ok(G3FocusTest::offset(usize::from(row - 1), self.rows.step_mm))
    }
}

const TEST_CHANGED: &str = "The lift or focus test changed. Run a new test before choosing a row.";

// The UI only receives a token. Neither coordinates nor a target supplied
// by the window can become calibration data or a motion request.
pub(crate) struct Draft {
    id: Uuid,
    epoch: u64,
    generation: u64,
    binding: String,
    table: String,
}

impl Draft {
    fn matches(&self, id: Uuid, epoch: u64, generation: u64, identity: &str) -> bool {
        self.id == id
            && self.epoch == epoch
            && self.generation == generation
            && self.binding == identity
    }
}

#[derive(Serialize, Deserialize)]
struct Local {
    binding: String,
    table: String,
    reference_row: String,
    checksum: String,
}

fn digest(value: &impl Serialize) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn binding(setup: &Setup, controller: &str, plan: &FocusPlan) -> Result<String, String> {
    let p = &setup.profile;
    digest(&(
        p.id,
        setup.axis,
        setup.half_mm,
        p.galvo
            .as_ref()
            .map(|g| (g.field_width_mm.to_bits(), g.field_height_mm.to_bits())),
        &setup.camera,
        controller,
        &plan.table,
        plan.target.to_bits(),
    ))
}

pub(super) fn path(profile: &MachineProfile) -> Option<PathBuf> {
    Some(
        crate::persist::config_dir()?
            .join("camera-calibrations")
            .join(profile.id.to_string())
            .join("g3-height-v1.json"),
    )
}

fn local_path(profile: &MachineProfile) -> ServiceResult<PathBuf> {
    path(profile).ok_or_else(|| ServiceError::invalid_state("Missing configuration directory."))
}

fn validate_curve(table: &str, factory: &str, target: f64) -> Result<(), String> {
    let bounds = bsl_height::inspect_text(factory, None)?.table_height_range_mm;
    let [low, high] = bsl_height::inspect_text(table, None)?.table_height_range_mm;
    let points = bsl_height::parse_points(table)?;
    if low < bounds[0]
        || high > bounds[1]
        || !(low..high).contains(&target)
        || high - low < (bounds[1] - bounds[0]) * 0.85
    {
        return Err(TRACK.into());
    }
    let mut previous = None;
    for [x, row, height] in points {
        let expected = bsl_height::inspect_text(factory, Some(row))?
            .row_lookup
            .ok_or(TRACK)?;
        if (x - expected.reference_x_px).abs() > 16.
            || (height - expected.table_height_mm).abs() > STEP + (height - low) * 0.08
        {
            return Err(TRACK.into());
        }
        if let Some((last, anchor)) = previous {
            let delta: f64 = height - last;
            if (delta - STEP).abs() > 0.001
                || !valid_progress(STEP, expected.table_height_mm - anchor)
            {
                return Err(TRACK.into());
            }
        }
        previous = Some((height, expected.table_height_mm));
    }
    Ok(())
}

// A ruler reference must be in the focus region, not the end of the sweep.
// Compare in the original coordinates so the new curve cannot validate itself.
fn check_reference(factory: &str, target: f64, table: &str, row: f64) -> Result<(), String> {
    let local = bsl_height::inspect_text(table, Some(row))?;
    let [first, last] = local.table_height_range_mm;
    if !(first + STEP..=last - STEP).contains(&local.row_lookup.ok_or(TRACK)?.table_height_mm) {
        return Err("Set the ruler distance away from the scan endpoints before saving.".into());
    }
    let data = bsl_height::inspect_text(factory, Some(row))?;
    let [low, high] = data.table_height_range_mm;
    let reference = data.row_lookup.ok_or(TRACK)?.table_height_mm;
    if (reference - target).abs() > (high - low) * 0.05 {
        return Err(
            "Too far from the factory focus distance. Adjust the lift with a ruler and try again."
                .into(),
        );
    }
    Ok(())
}

impl Local {
    fn apply(self, plan: &mut FocusPlan, identity: &str) -> Result<(), String> {
        if identity != self.binding
            || self.checksum != digest(&(&self.binding, &self.table, &self.reference_row))?
        {
            return Err(INVALID.into());
        }
        validate_curve(&self.table, &plan.table, plan.target).map_err(|_| INVALID)?;
        let row = self.reference_row.parse::<f64>().map_err(|_| INVALID)?;
        check_reference(&plan.table, plan.target, &self.table, row)?;
        let target = bsl_height::lookup_height(&self.table, row).map_err(|_| INVALID)?;
        plan.table = self.table;
        plan.target = target;
        plan.row = row;
        Ok(())
    }
}

// Resolve the same connection-bound curve for the preview and for
// autofocus. Motion still requires Run::claim to verify the live setup.
pub(super) fn apply_local(
    setup: &Setup,
    controller: &str,
    plan: &mut FocusPlan,
) -> ServiceResult<bool> {
    let bytes = match std::fs::read(local_path(&setup.profile)?) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(ServiceError::persistence(e.to_string())),
    };
    let local: Local =
        serde_json::from_slice(&bytes).map_err(|_| ServiceError::invalid_state(INVALID))?;
    let identity = binding(setup, controller, plan).map_err(ServiceError::invalid_state)?;
    local
        .apply(plan, &identity)
        .map_err(ServiceError::invalid_state)?;
    Ok(true)
}

// A line test changes only the target for this source. It must never
// replace a height curve, the bed alignment or another source's target.
#[derive(Serialize, Deserialize)]
struct TestReference {
    row: String,
    checksum: String,
}

fn test_file(
    setup: &Setup,
    controller: &str,
    plan: &FocusPlan,
    source: &str,
) -> ServiceResult<(PathBuf, String)> {
    let id = binding(setup, controller, plan).map_err(ServiceError::invalid_state)?;
    let key = digest(&(id, source)).map_err(ServiceError::invalid_state)?;
    let path = local_path(&setup.profile)?.with_file_name(format!("g3-focus-test-{key}.json"));
    Ok((path, key))
}

fn test_target(plan: &FocusPlan, row: f64) -> Result<f64, String> {
    let target = bsl_height::lookup_height(&plan.table, row)?;
    if !target.is_finite() || (target - plan.target).abs() > 3. {
        return Err("The test position is over 3 mm from the active focus reference. Check height calibration first.".into());
    }
    Ok(target)
}

pub(super) fn apply_test(
    setup: &Setup,
    controller: &str,
    plan: &mut FocusPlan,
    source: &str,
) -> ServiceResult<bool> {
    let (file, key) = test_file(setup, controller, plan, source)?;
    let bytes = match std::fs::read(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        other => other.map_err(|e| ServiceError::persistence(e.to_string()))?,
    };
    load_reference(plan, &key, &bytes)?;
    Ok(true)
}

fn load_reference(plan: &mut FocusPlan, key: &str, bytes: &[u8]) -> ServiceResult<()> {
    let reference: TestReference =
        serde_json::from_slice(bytes).map_err(|_| ServiceError::invalid_state(INVALID))?;
    if reference.checksum != digest(&(&key, &reference.row)).map_err(ServiceError::persistence)? {
        return Err(ServiceError::invalid_state(INVALID));
    }
    let row = reference
        .row
        .parse::<f64>()
        .map_err(|_| ServiceError::invalid_state(INVALID))?;
    plan.target = test_target(plan, row).map_err(ServiceError::invalid_state)?;
    plan.row = row;
    Ok(())
}

fn measure_row(
    start: f64,
    offset: f64,
    target: f64,
    tolerance: f64,
    advance: impl FnOnce(f64) -> Result<(FocusSpot, f64), String>,
) -> Result<FocusSpot, String> {
    if (start + offset - target).abs() > 3. {
        return Err("Selected row is over 3 mm from the active focus reference. Check height calibration first.".into());
    }
    let (after, distance) = advance(offset)?;
    if (height(&after) - start - distance).abs() > tolerance {
        return Err(TRACK.into());
    }
    Ok(after)
}

fn valid_progress(command: f64, observed: f64) -> bool {
    (command.abs() * 0.7..=command.abs() * 1.3).contains(&(observed * command.signum()))
}

fn height(p: &FocusSpot) -> f64 {
    p.calibration.table_height_mm
}

fn consistent(mut samples: Vec<FocusSpot>) -> Result<FocusSpot, String> {
    samples.sort_by(|a, b| height(a).total_cmp(&height(b)));
    if samples.len() < 2
        || samples.iter().any(|p| {
            !height(p).is_finite()
                || (p.image_x_px - samples[0].image_x_px).abs() > 2.
                || height(p) - height(&samples[0]) > 0.25
        })
    {
        return Err("The height readings disagree. Check the surface and try again.".into());
    }
    Ok(samples.swap_remove(samples.len() / 2))
}

struct Camera<'a, 'b> {
    run: &'a Run<'b>,
    table: &'a str,
    axes: [u32; 2],
    trace: FocusTrace,
    started: Instant,
}

impl Camera<'_, '_> {
    fn sample(&self, count: usize) -> Result<FocusSpot, String> {
        let mut bg = None;
        let mut samples = Vec::with_capacity(count);
        for _ in 0..count {
            let (reading, _, axes) = self.run.pilot_pair(
                self.table,
                Some(self.axes),
                &mut bg,
                &self.trace,
                self.started,
            )?;
            if axes != self.axes {
                return Err(CHANGED.into());
            }
            let spot = reading.measured()?;
            self.trace.add(json!({"event":"sample","counter":axes[usize::from(self.run.setup.axis)],
                "height_mm":height(&spot),"absolute_blue_x":spot.image_x_px,"absolute_blue_row":spot.image_row_px}));
            samples.push(spot);
        }
        self.run.check()?;
        consistent(samples)
    }

    fn advance(&mut self, mm: f64, span: f64, samples: usize) -> Result<(FocusSpot, f64), String> {
        let setup = self.run.setup;
        let axis = usize::from(setup.axis);
        let pulses = lift_pulses(setup.half_mm, mm, span)?;
        let mut target = self.axes;
        target[axis] = target[axis].checked_add_signed(pulses).ok_or(TRACK)?;
        self.run.check()?;
        let after = sdk::step_lift_at(
            &self.run.port,
            setup.axis,
            pulses,
            self.axes,
            &self.run.guard,
            &|| self.run.cancelled(),
        )?;
        if after.axes.map(|a| a.position_word) != target {
            return Err(TRACK.into());
        }
        let distance = (f64::from(target[axis]) - f64::from(self.axes[axis]))
            / (2. * f64::from(setup.half_mm));
        self.axes = target;
        Ok((self.sample(samples)?, distance))
    }
}

/// Find a repeatable low point on the camera track. Leave a margin at
/// both ends and approach in fractions so the next reading stays in range.
fn sweep(
    factory: &str,
    target: f64,
    mut spot: FocusSpot,
    mut advance: impl FnMut(f64, f64) -> Result<(FocusSpot, f64), String>,
    mut report: impl FnMut(HeightProgress) -> Result<(), String>,
) -> Result<String, String> {
    let [lo, hi] = bsl_height::inspect_text(factory, None)?.table_height_range_mm;
    let span = hi - lo;
    if !(60. ..=300.).contains(&span) || !(lo + 2. * STEP..hi - 2. * STEP).contains(&target) {
        return Err("Unsupported G3 calibration range.".into());
    }
    report(HeightProgress {
        completed: 0,
        total: 0,
    })?;
    let home = lo + STEP;
    for attempt in 0..20 {
        let remaining = home - height(&spot);
        if remaining.abs() <= 1. {
            break;
        }
        // Verify direction and scale with one sample interval before
        // trusting a long downward correction.
        let delta = if attempt == 0 && remaining.abs() >= STEP {
            remaining.signum() * STEP
        } else if remaining.abs() < STEP {
            remaining
        } else {
            // During recalibration, recheck at least once per tenth
            // of the imported track even when the initial error is large.
            (remaining * 0.75).clamp(-span / 10., span / 10.)
        };
        let (next, moved) = advance(delta, span)?;
        if !valid_progress(moved, height(&next) - height(&spot)) {
            return Err(TRACK.into());
        }
        spot = next;
    }
    let start = height(&spot);
    if (start - home).abs() > 1. {
        return Err(TRACK.into());
    }
    let total = ((hi - STEP - start) / STEP).floor() as usize + 1;
    let mut rows = String::new();
    let mut distance = 0.;
    for i in 0..total {
        writeln!(
            rows,
            "Point{i}={:.9},{:.9},{:.9}",
            spot.image_x_px,
            spot.image_row_px,
            start + distance
        )
        .unwrap();
        report(HeightProgress {
            completed: i + 1,
            total,
        })?;
        if i + 1 == total || hi - height(&spot) < STEP * 1.5 {
            let table = format!("[HCALIB]\nPointCount={}\n{rows}", i + 1);
            validate_curve(&table, factory, target)?;
            return Ok(table);
        }
        let (next, moved) = advance(STEP, span)?;
        distance += moved;
        if (moved - STEP).abs() > 0.001
            || !valid_progress(moved, height(&next) - height(&spot))
            || (height(&next) - start - distance).abs() > STEP + distance * 0.08
        {
            return Err(TRACK.into());
        }
        spot = next;
    }
    Err(TRACK.into())
}

pub fn bsl_height_action(
    ctx: &ServiceContext,
    request: FocusRequest,
    profile_id: MachineProfileId,
    action: HeightAction,
    report: impl FnMut(HeightProgress) -> Result<(), String>,
) -> ServiceResult<HeightResult> {
    let FocusRequest {
        generation,
        epoch,
        profile,
    } = request;
    if profile.id != profile_id || !factory_mode(&profile) {
        return Err(ServiceError::invalid_state(CHANGED));
    }
    let path = local_path(&profile)?;
    let draft_slot = || {
        ctx.height_draft
            .lock()
            .map_err(|_| ServiceError::busy(CHANGED))
    };
    if matches!(action, HeightAction::Status) {
        let local = path
            .try_exists()
            .map_err(|e| ServiceError::persistence(e.to_string()))?;
        return Ok(HeightResult::Status { local });
    }
    if matches!(action, HeightAction::Restore) {
        // No controller or camera access. Exclude concurrent jobs and
        // measurements, even when the original camera is unavailable.
        let busy = || ServiceError::busy("Wait for the laser to be idle.");
        let job = ctx.job.try_lock().map_err(|_| busy())?;
        let mut session = ctx.session.try_lock().map_err(|_| busy())?;
        if let Some(MachineSessionHandle::Bsl(board)) = session.as_mut() {
            board.reap_wait();
            if board.wait.is_some() || board.marking_started {
                return Err(busy());
            }
        }
        if job.is_some()
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || active_profile(ctx)?.id != profile_id
        {
            return Err(busy());
        }
        let mut slot = draft_slot()?;
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(ServiceError::persistence(e.to_string()));
        }
        *slot = None;
        return Ok(HeightResult::Restored);
    }
    let test_source = match &action {
        HeightAction::UseTestRow { source, .. }
        | HeightAction::TestStatus { source }
        | HeightAction::SaveTest { source }
        | HeightAction::ResetTest { source } => Some(source),
        _ => None,
    };
    let source = profile
        .galvo
        .iter()
        .flat_map(|g| &g.sources)
        .find(|s| test_source.map_or(s.kind == GalvoSourceKind::Fiber, |id| id == &s.id))
        .ok_or_else(|| ServiceError::invalid_state(SETUP_REQUIRED))?
        .id
        .clone();
    let setup = setup(ctx, &source, profile)?;
    let live = session_focus(ctx, &setup.profile, false)?;
    let mut plan = focus_plan(
        &setup,
        &source,
        crate::ops::bsl_setup::height_table_path(profile_id).ok(),
        Some(&live),
    )?;
    require_factory_camera(ctx, &setup.profile)?;
    let test_slot = || {
        ctx.focus_test
            .lock()
            .map_err(|_| ServiceError::busy(TEST_CHANGED))
    };
    let current = |test: &&CompletedTest| test.matches(&setup.profile, &source, epoch, generation);
    if matches!(action, HeightAction::TestStatus { .. }) {
        let guard = {
            let session = ctx
                .session
                .lock()
                .map_err(|_| ServiceError::busy(CHANGED))?;
            let Some(MachineSessionHandle::Bsl(board)) = session.as_ref() else {
                return Err(ServiceError::invalid_state(CHANGED));
            };
            board.focus_preflight(&setup.profile)?
        };
        let controller = guard.controller_fingerprint();
        apply_local(&setup, controller, &mut plan)?;
        let saved = apply_test(&setup, controller, &mut plan, &source)?;
        let test = test_slot()?
            .as_ref()
            .filter(current)
            .map(|t| t.rows.clone());
        return Ok(HeightResult::TestStatus {
            height_mm: saved.then_some(plan.target),
            test,
        });
    }
    let run = Run::claim(ctx, &setup, Some(&plan), generation, epoch)?;
    let controller = run.guard.controller_fingerprint();
    let identity = binding(&setup, controller, &plan).map_err(ServiceError::invalid_state)?;
    if matches!(action, HeightAction::Measure) || test_source.is_some() {
        apply_local(&setup, controller, &mut plan)?;
    }
    if matches!(action, HeightAction::ResetTest { .. }) {
        let (file, _) = test_file(&setup, controller, &plan, &source)?;
        run.check().map_err(ServiceError::machine)?;
        if let Err(e) = std::fs::remove_file(file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(ServiceError::persistence(e.to_string()));
        }
        return Ok(HeightResult::Restored);
    }
    let mut draft = None;
    if let HeightAction::Save { draft: id } = action {
        let slot = draft_slot()?;
        let pending = slot
            .as_ref()
            .filter(|d| d.matches(id, epoch, generation, &identity))
            .ok_or_else(|| ServiceError::invalid_state(CHANGED))?;
        draft = Some(pending.table.clone());
    }
    let _light = run.pause_light()?;
    run.prepare_pair()?;
    let mut camera = Camera {
        run: &run,
        table: draft.as_deref().unwrap_or(&plan.table),
        axes: run.sample_axes().map_err(ServiceError::machine)?,
        trace: if matches!(
            action,
            HeightAction::Measure | HeightAction::SaveTest { .. } | HeightAction::UseTestRow { .. }
        ) {
            FocusTrace::for_run()
        } else {
            FocusTrace::default()
        },
        started: Instant::now(),
    };
    let initial = camera.sample(3);
    let reading =
        if let (Ok(before), HeightAction::UseTestRow { test_id, row, .. }) = (&initial, &action) {
            let offset = {
                let mut slot = test_slot()?;
                let test = slot
                    .as_ref()
                    .filter(current)
                    .filter(|t| t.rows.id == *test_id)
                    .ok_or_else(|| ServiceError::invalid_state(TEST_CHANGED))?;
                let offset = test.offset(*test_id, *row, camera.axes);
                // Consume before motion. A failed read after a move must never
                // allow a retry to add the same offset twice.
                *slot = None;
                offset?
            };
            if offset == 0. {
                initial
            } else {
                measure_row(
                    height(before),
                    offset,
                    plan.target,
                    setup.tolerance_mm,
                    |mm| camera.advance(mm, 1.5, 3),
                )
            }
        } else {
            initial
        };
    if matches!(
        action,
        HeightAction::Measure | HeightAction::SaveTest { .. } | HeightAction::UseTestRow { .. }
    ) {
        camera.trace.add(json!({"event":"stationary","source":source,"signed_half_mm_pulses":setup.half_mm,"work_light_before":run.work_light,
            "counter":camera.axes[usize::from(setup.axis)],"result_mm":reading.as_ref().ok().map(height),"error":reading.as_ref().err()}));
        camera.trace.finish();
    }
    let point = reading.map_err(ServiceError::machine)?;
    match action {
        HeightAction::Measure => Ok(HeightResult::Measured {
            height_mm: height(&point),
        }),
        HeightAction::Scan => {
            *draft_slot()? = None;
            let table = sweep(
                &plan.table,
                plan.target,
                point,
                |mm, span| camera.advance(mm, span, 2),
                report,
            )
            .map_err(ServiceError::machine)?;
            run.check().map_err(ServiceError::machine)?;
            let points = bsl_height::parse_points(&table)
                .map_err(ServiceError::machine)?
                .len();
            let id = Uuid::new_v4();
            *draft_slot()? = Some(Draft {
                id,
                epoch,
                generation,
                binding: identity,
                table,
            });
            Ok(HeightResult::Scanned { draft: id, points })
        }
        HeightAction::Save { .. } => {
            let table = draft
                .clone()
                .ok_or_else(|| ServiceError::invalid_state(CHANGED))?;
            check_reference(&plan.table, plan.target, &table, point.image_row_px)
                .map_err(ServiceError::invalid_state)?;
            let row = point.image_row_px.to_string();
            let checksum = digest(&(&identity, &table, &row)).map_err(ServiceError::persistence)?;
            let local = Local {
                binding: identity,
                table,
                reference_row: row,
                checksum,
            };
            let json = serde_json::to_string(&local)
                .map_err(|e| ServiceError::persistence(e.to_string()))?;
            run.check().map_err(ServiceError::machine)?;
            if run.sample_axes().map_err(ServiceError::machine)? != camera.axes {
                return Err(ServiceError::invalid_state(CHANGED));
            }
            run.check().map_err(ServiceError::machine)?;
            crate::persist::write_json_atomic(&path, &json).map_err(ServiceError::persistence)?;
            *draft_slot()? = None;
            Ok(HeightResult::Saved {
                height_mm: height(&point),
            })
        }
        HeightAction::UseTestRow { .. } | HeightAction::SaveTest { .. } => {
            let (file, key) = test_file(&setup, controller, &plan, &source)?;
            let height_mm =
                test_target(&plan, point.image_row_px).map_err(ServiceError::invalid_state)?;
            let row = point.image_row_px.to_string();
            let checksum = digest(&(&key, &row)).map_err(ServiceError::persistence)?;
            let data = serde_json::to_string(&TestReference { row, checksum })
                .map_err(|e| ServiceError::persistence(e.to_string()))?;
            if run.sample_axes().map_err(ServiceError::machine)? != camera.axes {
                return Err(ServiceError::invalid_state(CHANGED));
            }
            run.check().map_err(ServiceError::machine)?;
            crate::persist::write_json_atomic(&file, &data).map_err(ServiceError::persistence)?;
            *test_slot()? = None;
            if !apply_test(&setup, controller, &mut plan, &source)? || plan.target != height_mm {
                return Err(ServiceError::persistence(INVALID));
            }
            Ok(HeightResult::Saved { height_mm })
        }
        HeightAction::TestStatus { .. }
        | HeightAction::ResetTest { .. }
        | HeightAction::Status
        | HeightAction::Restore => {
            unreachable!()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TABLE: &str = "[HCALIB]\nPointCount=2\nPoint0=1200,1500,0\nPoint1=1200,900,200\n";
    fn sample(mm: f64) -> FocusSpot {
        FocusSpot {
            image_row_px: 1500. - 3. * mm,
            image_x_px: 1200.,
            calibration: bsl_height::TableRow {
                image_row_px: 1500. - 3. * mm,
                reference_x_px: 1200.,
                table_height_mm: mm,
            },
        }
    }

    #[test]
    fn homes_from_both_sides_then_calibrates_using_actual_travel() {
        for start in [0., 1., 95., 199.] {
            let mut pos = start;
            let mut moves = vec![];
            let mut progress = Vec::new();
            let table = sweep(
                TABLE,
                100.,
                sample(start),
                |delta, _| {
                    moves.push(delta);
                    pos += delta * 1.03;
                    assert!((0. ..=200.).contains(&pos));
                    Ok((sample(pos), delta))
                },
                |p| {
                    progress.push(p.completed);
                    Ok(())
                },
            )
            .unwrap();
            let points = bsl_height::parse_points(&table).unwrap();
            assert!(points.len() > 90);
            assert!(moves[0].abs() <= STEP);
            assert!(moves.iter().all(|d| d.abs() <= 20.));
            assert_eq!(progress, (0..=points.len()).collect::<Vec<_>>());
            assert!((points[0][2] - STEP).abs() <= 1.);
            assert!((points[1][2] - points[0][2] - STEP).abs() < 1e-7);
            let mm = bsl_height::lookup_height(&table, 1200.).unwrap();
            assert!((96. ..98.).contains(&mm));
        }
    }

    #[test]
    fn stale_reversed_excessive_and_stopped_scans_do_not_produce_a_curve() {
        for gain in [0., -1., 1.6] {
            let mut moves = 0;
            assert!(
                sweep(
                    TABLE,
                    100.,
                    sample(100.),
                    |d, _| {
                        moves += 1;
                        Ok((sample(100. + gain * d), d))
                    },
                    |_| Ok(())
                )
                .is_err()
            );
            assert_eq!(moves, 1);
        }
        let mut moves = 0;
        assert_eq!(
            sweep(
                TABLE,
                100.,
                sample(2.),
                |_, _| {
                    moves += 1;
                    Ok((sample(4.), 2.))
                },
                |p| if p.completed == 2 {
                    Err(STOPPED.into())
                } else {
                    Ok(())
                }
            )
            .unwrap_err(),
            STOPPED
        );
        assert_eq!(moves, 1);
        assert!(
            sweep(
                TABLE,
                100.,
                sample(2.),
                |_, _| Err("disconnected".into()),
                |_| Ok(())
            )
            .is_err()
        );
    }

    #[test]
    fn draft_is_scoped_to_one_scan_controller_connection_and_stop_generation() {
        let d = Draft {
            id: Uuid::new_v4(),
            epoch: 4,
            generation: 8,
            binding: "a".into(),
            table: TABLE.into(),
        };
        assert!(d.matches(d.id, 4, 8, "a"));
        assert!(!d.matches(Uuid::new_v4(), 4, 8, "a"));
        assert!(!d.matches(d.id, 5, 8, "a"));
        assert!(!d.matches(d.id, 4, 9, "a"));
        assert!(!d.matches(d.id, 4, 8, "b"));
    }

    #[test]
    fn stationary_measurement_rejects_glare_and_keeps_the_median() {
        assert_eq!(
            height(&consistent(vec![sample(90.1), sample(90.), sample(90.2)]).unwrap()),
            90.1
        );
        assert!(consistent(vec![sample(90.), sample(91.)]).is_err());
        let mut glare = sample(90.);
        glare.image_x_px += 3.;
        assert!(consistent(vec![sample(90.), glare]).is_err());
    }

    #[test]
    fn g3_focus_test_rows_require_the_same_return_position_setup_and_session() {
        let profile = MachineProfile::default();
        let axes = [5, 42000];
        let test = CompletedTest::new(profile.clone(), "fiber".into(), 0.2, axes, 7, 9);
        let id = test.rows.id;
        assert!(test.matches(&profile, "fiber", 7, 9));
        assert!(!test.matches(&profile, "diode", 7, 9));
        assert!(!test.matches(&profile, "fiber", 8, 9));
        assert!(!test.matches(&profile, "fiber", 7, 10));
        let mut different = profile.clone();
        different.rotary_enabled = !different.rotary_enabled;
        assert!(!test.matches(&different, "fiber", 7, 9));
        assert!(test.offset(Uuid::new_v4(), 2, axes).is_err());
        assert!(test.offset(id, 2, [5, 39440]).is_err());
        for row in [0, 8, 255] {
            assert!(test.offset(id, row, axes).is_err());
        }
        assert_eq!(test.offset(id, 4, axes).unwrap(), 0.);
        for (row, pulses) in [(1, -3840), (2, -2560), (6, 2560), (7, 3840)] {
            assert_eq!(
                lift_pulses(-3200, test.offset(id, row, axes).unwrap(), 1.5).unwrap(),
                pulses
            );
        }
    }

    #[test]
    fn g3_focus_test_rechecks_the_actual_surface_and_converges_to_the_saved_height() {
        let spot = measure_row(99.6, 0.4, 100., 0.25, |mm| {
            assert_eq!(mm, 0.4);
            Ok((sample(100.05), mm))
        })
        .unwrap();
        let mut plan = FocusPlan {
            table: TABLE.into(),
            row: 1200.,
            target: 100.,
            origin: PlanOrigin::Imported(GalvoSourceKind::Fiber),
        };
        let row = spot.image_row_px.to_string();
        let key = "test";
        let data = TestReference {
            checksum: digest(&(key, &row)).unwrap(),
            row,
        };
        let bytes = serde_json::to_vec(&data).unwrap();
        assert!(load_reference(&mut plan, "other", &bytes).is_err());
        load_reference(&mut plan, key, &bytes).unwrap();
        assert!((plan.target - 100.05).abs() < 1e-8);
        for start in [98., 102., plan.target] {
            let height = Cell::new(start);
            let result = crate::focus::converge_mode(
                crate::focus::Feedback::FactoryBlue,
                0.25,
                plan.target,
                20.,
                |_| Ok(height.get()),
                |mm| {
                    height.set(height.get() + mm);
                    Ok(())
                },
            )
            .unwrap();
            assert!(result.residual_mm.abs() < 1e-8);
            assert!((height.get() - plan.target).abs() < 1e-8);
            assert_eq!(result.moves == 0, start == plan.target);
        }
        for wrong in [99.2, 99.6, 101.8] {
            assert!(measure_row(99.6, 0.4, 100., 0.25, |mm| Ok((sample(wrong), mm))).is_err());
        }
        assert!(measure_row(103., 0.4, 100., 0.25, |_| panic!("must not move")).is_err());
    }

    #[test]
    fn g3_focus_test_uses_the_optical_row_and_rejects_a_counter_sized_jump() {
        let plan = FocusPlan {
            table: TABLE.into(),
            row: 1200.,
            target: 100.,
            origin: PlanOrigin::Imported(GalvoSourceKind::Fiber),
        };
        assert!((test_target(&plan, sample(99.2).image_row_px).unwrap() - 99.2).abs() < 0.001);
        assert!(test_target(&plan, sample(131.41).image_row_px).is_err());
        assert!(test_target(&plan, f64::NAN).is_err());
        assert_ne!(
            digest(&("binding", "fiber")).unwrap(),
            digest(&("binding", "diode")).unwrap()
        );
    }

    #[test]
    fn local_reference_roundtrips_and_rejects_stale_or_corrupt_data() {
        let mut pos = 2.;
        let table = sweep(
            TABLE,
            100.,
            sample(pos),
            |d, _| {
                pos += d;
                Ok((sample(pos), d))
            },
            |_| Ok(()),
        )
        .unwrap();
        let binding = "a".to_owned();
        let reference_row = 1197.11111111111_f64.to_string();
        let checksum = digest(&(&binding, &table, &reference_row)).unwrap();
        let local = Local {
            binding,
            table,
            reference_row,
            checksum,
        };
        let text = serde_json::to_string(&local).unwrap();
        let decode = || serde_json::from_str::<Local>(&text).unwrap();
        let mut plan = FocusPlan {
            table: TABLE.into(),
            row: 1200.,
            target: 100.,
            origin: PlanOrigin::Imported(GalvoSourceKind::Fiber),
        };
        assert!(decode().apply(&mut plan, "different").is_err());
        let mut bad = decode();
        bad.table.push(' ');
        assert!(bad.apply(&mut plan, "a").is_err());
        assert_eq!(plan.table, TABLE);
        assert!(check_reference(TABLE, 100., &local.table, 906.).is_err());
        assert!(validate_curve(TABLE, TABLE, 100.).is_err());
        decode().apply(&mut plan, "a").unwrap();
        assert!((plan.target - 100.963).abs() < 0.001);
        assert!(bsl_height::lookup_height(&plan.table, 1500.).is_err());
    }
}
