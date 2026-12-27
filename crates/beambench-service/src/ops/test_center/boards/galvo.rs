use super::*;
use crate::jcz_runtime::{JczJobInputs, build_jcz_mark_job, build_jcz_rotary_mark_job};
use crate::ops::planning;
use beambench_core::galvo::{GalvoProfileSettings, GalvoZAxisConfig};
use beambench_galvo::{
    FieldPoint, GalvoRotaryConfig,
    jcz::{
        JczJob, JczListConfig, JczSession, JczSessionConfig, JczSourceMode, JczUsbIo,
        VirtualLmcBoard,
        list::decode_packet,
        protocol::{ListCommand, PACKET_SIZE, REPLY_SIZE, UV_DEFAULT_POWER_RATIO},
    },
};
use std::{io, time::Duration};

fn settings<'a>(
    profile: &'a MachineProfile,
    project: &Project,
) -> Result<&'a GalvoProfileSettings, String> {
    machine::require_absolute_coordinates_for_galvo(project).map_err(|e| e.message)?;
    let galvo = profile
        .galvo
        .as_ref()
        .ok_or("unsupported: A galvo profile with a configured source is required.")?;
    galvo.validate().map_err(|e| e.to_string())?;
    Ok(galvo)
}

fn center(trace: &mut Trace, settings: &GalvoProfileSettings) -> Result<Head, String> {
    let mut head = Head::default();
    head.line(
        trace,
        (settings.field_width_mm / 2., settings.field_height_mm / 2.),
        0.,
        0.,
        "Field center",
    )?;
    Ok(head)
}

// Observe the actual USB packets (including streamed jobs) on the way into
// VirtualLmcBoard. The board independently executes them and tracks axes.
struct Lmc {
    board: VirtualLmcBoard,
    trace: Trace,
    head: Head,
    width: f64,
    height: f64,
    units: f64,
    source: JczSourceMode,
    jumps: f64,
    marks: f64,
    power_word: u16,
    period: u16,
    mark_commands: usize,
}

impl Lmc {
    fn power(&self) -> f64 {
        let full = match self.source {
            JczSourceMode::Fiber => 4095.,
            JczSourceMode::Co2 => 2. * f64::from(self.period),
            JczSourceMode::Uv => (1.6 * f64::from(self.period))
                .floor()
                .min(f64::from(UV_DEFAULT_POWER_RATIO)),
        };
        if full == 0. {
            0.
        } else {
            (f64::from(self.power_word) * 100. / full).min(100.)
        }
    }

    fn decode(&mut self, data: &[u8]) -> Result<(), String> {
        use ListCommand::*;
        for (code, args) in decode_packet(data) {
            let Some(op) = ListCommand::from_opcode(code) else {
                continue;
            };
            let value = f64::from(args[0]);
            match op {
                JumpSpeed => self.jumps = value * 1000. / self.units,
                MarkSpeed => self.marks = value * 1000. / self.units,
                MarkFrequency => self.period = args[0],
                MarkCurrent | MarkPowerRatio => self.power_word = args[0],
                LaserOnPoint => {
                    self.mark_commands += 1;
                    let power = self.power();
                    self.head
                        .emit(&mut self.trace, power, value / 100., "LMC LaserOnPoint")?;
                }
                DelayTime if args[0] > 0 => {
                    self.head
                        .emit(&mut self.trace, 0., value / 100., "LMC DelayTime")?
                }
                JumpTo | MarkTo => {
                    let at =
                        |word: u16, size: f64| size * (0.5 + (f64::from(word) - 32768.) / 65534.);
                    let target = (at(args[0], self.width), at(args[1], self.height));
                    let (power, speed, label) = if op == MarkTo {
                        self.mark_commands += 1;
                        (self.power(), self.marks, "LMC MarkTo")
                    } else {
                        (0., self.jumps, "LMC JumpTo")
                    };
                    self.head
                        .line(&mut self.trace, target, power, speed, label)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl JczUsbIo for Lmc {
    fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<()> {
        self.board.write(data, timeout)?;
        if data.len() == PACKET_SIZE {
            self.decode(data).map_err(io::Error::other)?;
        }
        Ok(())
    }
    fn read_reply(&mut self, timeout: Duration) -> io::Result<[u8; REPLY_SIZE]> {
        self.board.read_reply(timeout)
    }
}

fn execute(session: &mut JczSession<Lmc>, job: JczJob) -> Result<(), String> {
    let limit = 256 + job.packet_count() * 260;
    let expected = job.final_position;
    session.start(job).map_err(|e| e.to_string())?;
    for _ in 0..limit {
        if session.advance().map_err(|e| e.to_string())?.completed {
            let board = &session.io().board;
            if board.is_executing() || board.port_bits() != session.inactive_port() {
                return Err("The virtual LMC board did not reach its idle output state.".into());
            }
            let fiber = session.io().source == JczSourceMode::Fiber;
            if board.mo_open()
                || board.marks().iter().any(|mark| {
                    mark.mo_open != fiber
                        || !beambench_galvo::jcz::virtual_board::marking_bit_set(mark.port_bits)
                })
            {
                return Err("The virtual LMC marking output or source gate was incorrect.".into());
            }
            if board.position() != expected || board.marks().len() != session.io().mark_commands {
                return Err("The virtual LMC board did not execute the full marking list.".into());
            }
            return Ok(());
        }
    }
    Err("The virtual JCZ board did not finish the command list.".into())
}

fn move_axis(
    session: &mut JczSession<Lmc>,
    steps: i64,
    rotation: Option<f64>,
    axis: &GalvoZAxisConfig,
) -> Result<(), String> {
    if steps == 0 {
        return Ok(());
    }
    match rotation {
        Some(turn) => session.start_rotary_turn(steps, turn),
        None => session.start_z_move(steps, axis.steps_per_mm),
    }
    .map_err(|e| e.to_string())?;
    for _ in 0..16 {
        if session.advance_axis_move().map_err(|e| e.to_string())? {
            let lmc = session.io_mut();
            let pos = lmc.board.axis_position() as f64;
            if let Some(turn) = rotation {
                // The JCZ wire protocol negates rotary steps, unlike Z steps.
                lmc.head.a = -pos * 360. / turn;
                return lmc.head.emit(
                    &mut lmc.trace,
                    0.,
                    2500. * steps.unsigned_abs() as f64 / turn,
                    "LMC Rotary",
                );
            }
            lmc.head.z = pos / axis.steps_per_mm * if axis.reverse { -1. } else { 1. };
            if lmc.head.z.abs() > axis.max_travel_mm {
                return Err("Virtual JCZ move exceeds the configured Z travel.".into());
            }
            return lmc.head.emit(&mut lmc.trace, 0., 600., "LMC Z");
        }
    }
    Err("The virtual JCZ axis did not stop.".into())
}

pub(super) fn jcz(
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
) -> Result<Trace, String> {
    let settings = settings(profile, project)?;
    let inputs = JczJobInputs {
        settings: settings.clone(),
        start: FieldPoint::CENTRE,
    };
    let built = if profile.rotary_enabled {
        let rotary =
            GalvoRotaryConfig::from_profile(profile, settings).map_err(|e| e.to_string())?;
        build_jcz_rotary_mark_job(&inputs, plan, project, &rotary)?
    } else {
        let cylinder = planning::cylinder_warp(project, settings, planning::CylinderCentre::Field)
            .map_err(|e| e.message)?;
        build_jcz_mark_job(&inputs, plan, project, cylinder.as_ref())?
    };
    let config =
        JczListConfig::from_profile(settings, FieldPoint::CENTRE).map_err(|e| e.to_string())?;
    let mut trace = Trace::new("JCZ virtual LMC board and USB list replay");
    trace.warnings.push("Coordinates are oriented field positions before lens correction. Nominal speeds exclude scanner settling and use estimated axis times.".into());
    let head = center(&mut trace, settings)?;
    let lmc = Lmc {
        board: VirtualLmcBoard::new(),
        trace,
        head,
        width: settings.field_width_mm,
        height: settings.field_height_mm,
        units: config.units.units_per_mm,
        source: config.source,
        jumps: 0.,
        marks: 0.,
        power_word: 0,
        period: 0,
        mark_commands: 0,
    };
    let setup = JczSessionConfig::from_profile(settings).map_err(|e| e.to_string())?;
    let mut session = JczSession::connect(lmc, setup).map_err(|e| e.to_string())?;
    session.initialize(None).map_err(|e| e.to_string())?;
    let axis = &settings.z_axis;
    if let Some(z) = &built.z_plan {
        move_axis(&mut session, z.first_z_delta_steps, None, axis)?;
    }
    execute(&mut session, built.job)?;
    if let Some(z) = built.z_plan {
        for stretch in z.remaining {
            move_axis(&mut session, stretch.z_delta_steps, None, axis)?;
            execute(&mut session, stretch.job)?;
        }
        let back = -session.axis_position();
        move_axis(&mut session, back, None, axis)?;
    }
    if let Some(rotary) = built.rotary {
        let turn = Some(rotary.steps_per_rotation);
        for strip in rotary.remaining {
            move_axis(&mut session, strip.turn, turn, axis)?;
            execute(&mut session, strip.job)?;
        }
        let back = -session.axis_position();
        move_axis(&mut session, back, turn, axis)?;
    }
    Ok(session.into_io().trace)
}

fn bsl_turn(head: &mut Head, trace: &mut Trace, steps: i64, per_turn: f64) -> Result<(), String> {
    let record = beambench_galvo::bsl::rotary::rotary_turn_record(steps, per_turn);
    let magnitude = u32::from_be_bytes([record[6], record[7], record[8], record[9]]);
    let actual = if record[4] == 0 {
        -i64::from(magnitude)
    } else {
        i64::from(magnitude)
    };
    if actual != steps {
        return Err("Rotary steps exceed the BSL record size.".into());
    }
    head.a += actual as f64 * 360. / per_turn;
    head.emit(
        trace,
        0.,
        2500. * f64::from(magnitude) / per_turn,
        "BSL 03 A0 Rotary",
    )
}

pub(super) fn bsl(
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
) -> Result<Trace, String> {
    use beambench_galvo::bsl::{native::LIFT_PULSES_PER_SECOND, z_axis};
    use planning::BslJobStep::*;
    let settings = settings(profile, project)?;
    if settings.sources.is_empty() {
        return Err(format!(
            "unsupported: {}",
            crate::bsl_runtime::NEEDS_OWN_SETTINGS
        ));
    }
    let mut trace = Trace::new("BSL logical list replay before lens correction");
    trace.warnings.push("Uncalibrated field positions and requested source powers. No local area files, native laser setup or board timing checks. Axis times are estimates.".into());
    let mut head = center(&mut trace, settings)?;
    let lists =
        planning::PreparedBslRun::virtual_lists(plan, project, profile).map_err(|e| e.message)?;
    let turn = if profile.rotary_enabled {
        GalvoRotaryConfig::from_profile(profile, settings)
            .map_err(|e| e.to_string())?
            .steps_per_rotation
    } else {
        0.
    };
    let mut total = 0i64;
    let mut lift = 0;
    let absolute = |x: f64, y: f64| {
        (
            x + settings.field_width_mm / 2.,
            y + settings.field_height_mm / 2.,
        )
    };
    for (steps, drop_mm, job) in lists {
        if steps != 0 {
            bsl_turn(&mut head, &mut trace, steps, turn)?;
            total = total
                .checked_add(steps)
                .ok_or("BSL rotary travel overflow.")?;
        }
        if drop_mm > 1e-9 {
            let scale = settings.z_axis.steps_per_mm;
            for part in z_axis::chunk_z_steps((drop_mm * scale).round() as u64) {
                let record = z_axis::z_down_record(part);
                head.z -= f64::from(u16::from_be_bytes([record[12], record[13]])) / scale;
                head.emit(
                    &mut trace,
                    0.,
                    z_axis::STEP_ESTIMATE_SECS * 1000.,
                    "BSL 03 A0 Z",
                )?;
            }
        }
        for group in job.groups {
            if group.lift_pulses != lift {
                let scale = profile
                    .focus_step_pulses_per_mm()
                    .ok_or("No BSL lift calibration.")?;
                let travel = group.lift_pulses.abs_diff(lift);
                lift = group.lift_pulses;
                head.z = -f64::from(lift) / scale;
                head.emit(
                    &mut trace,
                    0.,
                    f64::from(travel) * 1000. / f64::from(LIFT_PULSES_PER_SECOND),
                    "BSL lift",
                )?;
            }
            let (mut power, mut mark, mut jump) = (0., 0., 0.);
            let name = format!("BSL Mark {}", group.source_id);
            for op in group.operations {
                match op {
                    RequireSourceSettings { power_percent, .. } => power = power_percent,
                    SetJumpSpeed { mm_per_second } => jump = mm_per_second,
                    SetMarkSpeed { mm_per_second } => mark = mm_per_second,
                    JumpAbsolute { x_mm, y_mm } => {
                        head.line(&mut trace, absolute(x_mm, y_mm), 0., jump, "BSL Jump")?
                    }
                    MarkAbsolute { x_mm, y_mm, .. } => {
                        head.line(&mut trace, absolute(x_mm, y_mm), power, mark, &name)?
                    }
                    LongDelay { microseconds } => {
                        head.emit(&mut trace, 0., f64::from(microseconds) / 1000., "BSL Delay")?
                    }
                    MarkContour(path) => {
                        let mut first = true;
                        path.visit(|p, _| {
                            if std::mem::take(&mut first) {
                                return Ok(());
                            }
                            head.line(&mut trace, absolute(p.x, p.y), power, mark, &name)
                        })?;
                    }
                    BeginList
                    | SetLaserDelays { .. }
                    | SetScannerDelays { .. }
                    | EndList
                    | PassStart { .. } => {}
                }
            }
        }
    }
    if total != 0 {
        bsl_turn(&mut head, &mut trace, -total, turn)?;
    }
    if lift != 0 {
        head.z = 0.;
        head.emit(
            &mut trace,
            0.,
            f64::from(lift.unsigned_abs()) * 1000. / f64::from(LIFT_PULSES_PER_SECOND),
            "BSL lift return",
        )?;
    }
    Ok(trace)
}
