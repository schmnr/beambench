//! Prepare one marking group with the grid and scanner settings used by its planner.
use super::{
    calibration::{CorrectionSetup, GridCorrection},
    mark_list::ListCall,
    mirror::MIRROR_SLOT,
    source::SourceSetup,
};
use serde::Serialize;

/// Arguments to LCS2 n_set_delay_mode. A zero distance limit disables its
/// variable jump delay. Explicit list waits implement the project's threshold.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct BslDelayMode {
    pub variable_polygon_delay: bool,
    pub min_jump_delay_us: u16,
    pub max_jump_delay_us: u16,
    pub jump_length_limit_mm: f64,
}

pub struct CalibratedList<'a> {
    pub(super) source: SourceSetup,
    pub(super) grid: &'a GridCorrection,
    pub(super) delay: BslDelayMode,
    pub(super) calls: &'a [ListCall],
    /// Where the focus lift stands while this list runs, in pulses from
    /// where it stood when the job started.
    pub(super) lift_pulses: i32,
}

/// The recorded oscillator lifecycle applies to one MOPA group. A diode sequence
/// never uses that lifecycle. Validate all groups before selecting any source.
pub fn validate_marking_job(
    groups: &[CalibratedList<'_>],
    fiber_start_us: Option<u16>,
) -> Result<(), String> {
    if groups.is_empty() {
        return Err("The galvo job has no marking groups.".into());
    }
    if fiber_start_us.is_some() {
        // More than one list only where the focus lift moves between them.
        // Each is then the whole recorded lifecycle, run one after another.
        if groups
            .windows(2)
            .any(|pair| pair[0].lift_pulses == pair[1].lift_pulses)
        {
            return Err("Fiber marking requires one calibrated fiber group.".into());
        }
        let first = groups[0].source;
        return groups.iter().try_for_each(|group| {
            if group.source.mode() != 3 || group.source.output() != first.output() {
                return Err("The fiber job requires the saved MOPA mode.".into());
            }
            group.validate_parameters(true)
        });
    }
    groups
        .iter()
        .try_for_each(CalibratedList::validate_diode_marking)
}

impl<'a> CalibratedList<'a> {
    pub fn validate_diode_marking(&self) -> Result<(), String> {
        if self.source.mode() != 0 {
            return Err("The diode marking backend requires a PWM diode group.".into());
        }
        self.validate_parameters(false)
    }

    fn validate_parameters(&self, fiber: bool) -> Result<(), String> {
        let (mut pulses, mut speed, mut power) = (false, false, false);
        for call in self.calls {
            match *call {
                ListCall::NSetLaserPulses {
                    period_us,
                    pulse_length_us,
                    mopa_width_ns,
                } => {
                    if !(super::pulses::MIN_PULSE_US..=super::pulses::MAX_PULSE_US)
                        .contains(&period_us)
                        || !(super::pulses::MIN_PULSE_US..=period_us).contains(&pulse_length_us)
                        || (fiber && mopa_width_ns == 0)
                    {
                        return Err("Invalid source pulse timing.".into());
                    }
                    pulses = true;
                }
                ListCall::NSetMarkSpeed { mm_per_second } => {
                    if !mm_per_second.is_finite() || mm_per_second <= 0. {
                        return Err("Invalid marking speed.".into());
                    }
                    speed = true;
                }
                ListCall::NSetLaserPower { percent } if fiber && percent <= 100 => power = true,
                ListCall::NSetLaserPower { .. } => {
                    return Err("Invalid power command for the selected source.".into());
                }
                ListCall::NMarkAbs { .. } if !(speed && pulses && (!fiber || power)) => {
                    return Err(
                        "The mark is missing explicit source settings or marking speed.".into(),
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn new(
        source: SourceSetup,
        expected: &CorrectionSetup,
        grid: &'a GridCorrection,
        delay: BslDelayMode,
        calls: &'a [ListCall],
    ) -> Result<Self, String> {
        if *expected != grid.setup() {
            return Err(
                "The selected correction grid or scanner settings differ from the prepared group."
                    .into(),
            );
        }
        if !delay.jump_length_limit_mm.is_finite()
            || delay.jump_length_limit_mm < 0.
            || delay.min_jump_delay_us > delay.max_jump_delay_us
        {
            return Err("Invalid controller jump delay settings.".into());
        }
        let [
            ListCall::NSetStartList { slot: MIRROR_SLOT },
            body @ ..,
            ListCall::NSetEndOfList,
        ] = calls
        else {
            return Err("The group requires a complete marking list in slot 1.".into());
        };
        let limit = grid.work_area_mm() / 2.;
        let mut has_mark = false;
        for call in body {
            match *call {
                ListCall::NMarkAbs { x_mm, y_mm } | ListCall::NJumpAbs { x_mm, y_mm } => {
                    if !(-limit..=limit).contains(&x_mm) || !(-limit..=limit).contains(&y_mm) {
                        return Err(
                            "A marking list destination is outside the calibrated field.".into(),
                        );
                    }
                    has_mark |= matches!(call, ListCall::NMarkAbs { .. });
                }
                ListCall::NSetStartList { .. } | ListCall::NSetEndOfList => {
                    return Err("Unexpected marking list boundary.".into());
                }
                _ => {}
            }
        }
        if !has_mark {
            return Err("The selected group contains no marking segments.".into());
        }
        Ok(Self {
            source,
            grid,
            delay,
            calls,
            lift_pulses: 0,
        })
    }

    /// The same list, run with the focus lift `pulses` from where it stood
    /// when the job started.
    pub fn with_lift(mut self, pulses: i32) -> Self {
        self.lift_pulses = pulses;
        self
    }
}
