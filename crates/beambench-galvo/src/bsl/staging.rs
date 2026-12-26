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
    /// Set for a laser that is not a Gweike G3. See `with_source_start`.
    pub(super) source_start_us: Option<u16>,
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
            group.validate_parameters(SourceOutputKind::MopaFiber)
        });
    }
    // Without the oscillator's start time a MOPA fiber never runs.
    groups.iter().try_for_each(|group| {
        let kind = if group.source.is_standard_fiber() {
            SourceOutputKind::StandardFiber
        } else if group.source.mode() == 0 {
            SourceOutputKind::Diode
        } else if group.source.mode() == 3 {
            if groups.iter().any(|other| other.source.mode() != 3) {
                return Err(
                    "Beam Bench cannot mix MOPA fiber and another laser source in one galvo job yet. Run each laser source separately."
                        .into(),
                );
            }
            return Err(
                "MOPA fiber marking requires saved master oscillator startup timing.".into(),
            );
        } else {
            return Err("The diode marking backend requires a PWM diode group.".into());
        };
        group.validate_parameters(kind)
    })
}

/// The signal a group drives its source with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceOutputKind {
    /// Power, frequency and pulse width, after the oscillator starts.
    MopaFiber,
    /// Power and frequency.
    StandardFiber,
    /// A PWM pulse width.
    Diode,
}

impl<'a> CalibratedList<'a> {
    fn validate_parameters(&self, kind: SourceOutputKind) -> Result<(), String> {
        let fiber = kind != SourceOutputKind::Diode;
        let mut positioned = false;
        let (mut pulses, mut speed, mut power) = (false, false, false);
        for call in self.calls {
            match *call {
                ListCall::NSetLaserPulses {
                    period_us,
                    pulse_length_us,
                    mopa_width_ns,
                } => {
                    let range = super::pulses::MIN_PULSE_US..=super::pulses::MAX_PULSE_US;
                    let fits = match kind {
                        SourceOutputKind::MopaFiber => beambench_core::galvo::bsl_mopa_width_fits(
                            u32::from(mopa_width_ns),
                            1000.0 / period_us,
                        ),
                        SourceOutputKind::StandardFiber | SourceOutputKind::Diode => {
                            pulse_length_us <= period_us
                        }
                    };
                    if !range.contains(&period_us) || !range.contains(&pulse_length_us) || !fits {
                        return Err("Invalid source pulse timing.".into());
                    }
                    pulses = true;
                }
                ListCall::NSetLaserDelays { on_us, off_us }
                    if u16::try_from(on_us).is_err() || u16::try_from(off_us).is_err() =>
                {
                    return Err("Invalid laser delay. BSL requires 0 to 65535 microseconds.".into());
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
                ListCall::NJumpAbs { .. } => positioned = true,
                ListCall::Contour(_) | ListCall::NMarkAbs { .. } if !positioned => {
                    return Err("The first mark must follow an explicit positioning jump.".into());
                }
                ListCall::Contour(_) | ListCall::NMarkAbs { .. }
                    if !(speed && pulses && (!fiber || power)) =>
                {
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
                ListCall::Contour(ref path) => {
                    if !path.fits_work_area(grid.work_area_mm()) {
                        return Err(
                            "A marking list destination is outside the calibrated field.".into(),
                        );
                    }
                    has_mark = true;
                }
                ListCall::NMarkAbs { x_mm, y_mm, .. } | ListCall::NJumpAbs { x_mm, y_mm } => {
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
            source_start_us: None,
        })
    }

    /// The same list, run with the focus lift `pulses` from where it stood
    /// when the job started.
    pub fn with_lift(mut self, pulses: i32) -> Self {
        self.lift_pulses = pulses;
        self
    }

    /// The same list for a laser that is not a Gweike G3. It opens by
    /// switching the source on, `start_us` before anything else runs, and
    /// the source is switched off again after it.
    pub fn with_source_start(mut self, start_us: Option<u16>) -> Self {
        self.source_start_us = start_us;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::{calibration::GridCorrection, source::BslSourceOutput};
    use beambench_core::galvo::GalvoSourceKind;

    fn fiber(mode: u32) -> SourceSetup {
        SourceSetup::new(
            GalvoSourceKind::Fiber,
            Some(mode),
            Some(BslSourceOutput::unswitched()),
        )
        .unwrap()
    }

    fn calls(mopa_width_ns: u16, power: bool) -> Vec<ListCall> {
        let mut calls = vec![
            ListCall::NSetStartList { slot: MIRROR_SLOT },
            ListCall::NSetMarkSpeed {
                mm_per_second: 200.0,
            },
            ListCall::NSetLaserPulses {
                period_us: 33.0,
                pulse_length_us: 16.0,
                mopa_width_ns,
            },
        ];
        if power {
            calls.push(ListCall::NSetLaserPower { percent: 50 });
        }
        calls.extend([
            ListCall::NJumpAbs {
                x_mm: 0.0,
                y_mm: 0.0,
            },
            ListCall::NMarkAbs {
                x_mm: 1.0,
                y_mm: 0.0,
                smooth: false,
            },
            ListCall::NSetEndOfList,
        ]);
        calls
    }

    #[test]
    fn an_unpositioned_mark_or_negative_laser_delay_cannot_be_staged() {
        let mut list = calls(5, true);
        list.retain(|call| !matches!(call, ListCall::NJumpAbs { .. }));
        assert!(
            check(fiber(3), &list, Some(8000))
                .unwrap_err()
                .contains("positioning")
        );
        let mut list = calls(5, true);
        list.insert(
            1,
            ListCall::NSetLaserDelays {
                on_us: -1,
                off_us: 100,
            },
        );
        assert!(
            check(fiber(3), &list, Some(8000))
                .unwrap_err()
                .contains("delay")
        );
    }

    fn check(source: SourceSetup, calls: &[ListCall], start: Option<u16>) -> Result<(), String> {
        let grid = GridCorrection::for_test(None, 40.0);
        let group = CalibratedList {
            source,
            grid: &grid,
            delay: BslDelayMode::default(),
            calls,
            lift_pulses: 0,
            source_start_us: None,
        };
        validate_marking_job(&[group], start)
    }

    #[test]
    fn a_standard_fiber_needs_power_but_no_mopa_width() {
        assert!(fiber(5).is_standard_fiber());
        assert!(!fiber(3).is_standard_fiber());
        check(fiber(5), &calls(0, true), None).unwrap();
        let error = check(fiber(5), &calls(0, false), None).unwrap_err();
        assert!(
            error.contains("missing explicit source settings"),
            "{error}"
        );
    }

    #[test]
    fn a_mopa_fiber_still_needs_its_width() {
        check(fiber(3), &calls(100, true), Some(500)).unwrap();
        let error = check(fiber(3), &calls(0, true), Some(500)).unwrap_err();
        assert_eq!(error, "Invalid source pulse timing.");
    }

    #[test]
    fn only_mopa_uses_the_nanosecond_width_in_place_of_pwm() {
        let mut list = calls(5, true);
        for (width, allowed) in [(5, true), (249, true), (250, false), (0, false)] {
            list[2] = ListCall::NSetLaserPulses {
                period_us: 0.25,
                pulse_length_us: 1.0,
                mopa_width_ns: width,
            };
            assert_eq!(check(fiber(3), &list, Some(8000)).is_ok(), allowed);
            assert!(check(fiber(5), &list, None).is_err());
        }
    }

    #[test]
    fn a_mopa_fiber_without_its_oscillator_is_still_refused() {
        let error = check(fiber(3), &calls(100, true), None).unwrap_err();
        assert!(error.contains("master oscillator"), "{error}");
        assert!(!error.contains("diode"), "{error}");
    }

    #[test]
    fn mixing_mopa_fiber_and_diode_explains_why_in_either_order() {
        let grid = GridCorrection::for_test(None, 40.0);
        let diode = SourceSetup::new(
            GalvoSourceKind::Diode,
            Some(0),
            Some(BslSourceOutput::unswitched()),
        )
        .unwrap();
        let fiber_calls = calls(100, true);
        let diode_calls = calls(0, false);
        let mopa_group = || CalibratedList {
            source: fiber(3),
            grid: &grid,
            delay: BslDelayMode::default(),
            calls: &fiber_calls,
            lift_pulses: 0,
            source_start_us: None,
        };
        let diode_group = || CalibratedList {
            source: diode,
            grid: &grid,
            delay: BslDelayMode::default(),
            calls: &diode_calls,
            lift_pulses: 0,
            source_start_us: None,
        };
        for pair in [[mopa_group(), diode_group()], [diode_group(), mopa_group()]] {
            let error = validate_marking_job(&pair, None).unwrap_err();
            assert!(error.contains("cannot mix MOPA fiber"), "{error}");
            assert!(!error.contains("PWM diode group"), "{error}");
        }
    }
}
