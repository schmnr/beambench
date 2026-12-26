//! File-only conversion for a fiber and a diode source. The LCS2 contracts for
//! n_set_laser_pulses and n_set_laser_power are in the vendor library's
//! published header, lcsApi.h.
use beambench_core::galvo::{GalvoSource, GalvoSourceKind};
use serde::Serialize;

pub(super) const MIN_PULSE_US: f64 = 0.021;
pub(super) const MAX_PULSE_US: f64 = 1365.0;

/// File-only predictions for the factory software's Executor7 encoder and the saved source curves.
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum ControllerPower {
    Fiber { level_2_0_61: u16, level_2_0_65: u8 },
    DiodePwm { period_ticks: u32, high_ticks: u32 },
}

/// Native MOPA encoding is selected from the saved profile, never from
/// the presence of a selector or a particular machine name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MopaPowerCurve {
    #[default]
    Linear,
    HalfSlopeBelow20,
}

impl MopaPowerCurve {
    pub fn for_source(source: &GalvoSource) -> Option<Self> {
        if source.kind != GalvoSourceKind::Fiber || source.g3_laser_mode != Some(3) {
            return None;
        }
        let map = source.fiber_power_map_percent.as_ref()?;
        if map.iter().enumerate().all(|(i, &value)| {
            let input = (i * 10) as f64;
            value == input.max(10.0 + input / 2.0)
        }) {
            Some(Self::HalfSlopeBelow20)
        } else {
            is_plain_power_curve(map).then_some(Self::Linear)
        }
    }

    /// GLASER 2.0.65 uses only the high byte. A zero request must remain
    /// off even when the saved curve starts above zero.
    pub fn level(self, percent: u8) -> u8 {
        if percent > 100 {
            return 0;
        }
        let p = u16::from(percent);
        let doubled = match (self, percent) {
            (Self::HalfSlopeBelow20, 1..=19) => 20 + p,
            _ => 2 * p,
        };
        (doubled * 255 / 200) as u8
    }
}

/// Whether a direct USB job can follow this fiber power curve: true exactly
/// when it gives every whole percent from 0 to 100 unchanged.
pub fn is_plain_power_curve(map: &[f64; 11]) -> bool {
    let source = GalvoSource {
        kind: GalvoSourceKind::Fiber,
        fiber_power_map_percent: Some(*map),
        ..GalvoSource::default()
    };
    (0..=100_u8).all(|percent| {
        ControllerPower::for_source(&source, f64::from(percent), 30.0)
            .is_some_and(|power| power.is_plain_fiber_power(percent))
    })
}

impl ControllerPower {
    /// Whether this is a fiber power that gives `percent` unchanged.
    pub fn is_plain_fiber_power(&self, percent: u8) -> bool {
        matches!(
            *self,
            ControllerPower::Fiber { level_2_0_61, level_2_0_65 }
                if u32::from(level_2_0_61) == u32::from(percent) * 65535 / 100
                    && u32::from(level_2_0_65) == u32::from(percent) * 255 / 100
        )
    }

    pub fn for_source(source: &GalvoSource, percent: f64, frequency_khz: f64) -> Option<Self> {
        let map = match source.kind {
            GalvoSourceKind::Fiber => source.fiber_power_map_percent.as_ref()?,
            GalvoSourceKind::Diode | GalvoSourceKind::Uv | GalvoSourceKind::Co2 => {
                source.pwm_duty_map_percent.as_ref()?
            }
        };
        if !(0.0..=100.0).contains(&percent) {
            return None;
        }

        // Both factory encoders interpolate floats from the interval ending at a
        // knot. Preserve their operation order at half-tick and byte boundaries.
        let request = percent as f32;
        let upper = ((request / 10.0).ceil() as usize).clamp(1, 10);
        let lower = upper - 1;
        let start = map[lower] as f32;
        let slope = (map[upper] as f32 - start) / 10.0;
        let mapped = start + (request - (10 * lower) as f32) * slope;
        if source.kind == GalvoSourceKind::Fiber {
            return Some(Self::Fiber {
                level_2_0_61: (mapped * 65_535.0 / 100.0) as u16,
                level_2_0_65: (mapped * 255.0 / 100.0) as u8,
            });
        }

        let frequency = frequency_khz as f32;
        let period_us = 1000.0_f32 / frequency;
        if !(MIN_PULSE_US..=MAX_PULSE_US).contains(&(1000.0 / frequency_khz)) {
            return None;
        }
        let high_us = f64::from(period_us) * (f64::from(mapped) / 100.0);
        if !(0.0..=100.).contains(&mapped) {
            return None;
        }
        let period_ticks = (48_000.0 / f64::from(frequency)).round() as u32;
        let high_ticks = (48.0 * high_us).round() as u32;
        Some(Self::DiodePwm {
            period_ticks,
            high_ticks: high_ticks.min(period_ticks),
        })
    }

    pub fn is_zero_in_2_0_65(&self) -> bool {
        matches!(
            self,
            Self::Fiber {
                level_2_0_65: 0,
                ..
            } | Self::DiodePwm { high_ticks: 0, .. }
        )
    }
}

/// File-only electrical estimate from the machine's saved PWM map.
/// Linear interpolation between recorded points is a model of the requested
/// waveform. It is not an SDK argument or a measurement of optical output.
#[derive(Debug, PartialEq, Serialize)]
pub struct PwmEstimate {
    pub duty_percent: f64,
    pub high_time_us: f64,
}

impl PwmEstimate {
    pub fn below_sdk_minimum(&self) -> bool {
        self.high_time_us > 0.0 && self.high_time_us < MIN_PULSE_US
    }
}

/// The two PWM timing arguments to the pinned LCS2 n_set_laser_pulses API,
/// selected offline to reproduce the saved factory Executor7 tick counts.
#[derive(Debug, PartialEq, Serialize)]
pub struct Lcs2PwmTiming {
    pub period_us: f64,
    pub pulse_length_us: f64,
}

// The SDK stores a float frequency derived from a float period in its list.
// Executor7 converts that frequency and the stored float high time to 48 MHz ticks.
pub(super) fn sdk_period_ticks(period_us: f64) -> u32 {
    let frequency_khz = (1000.0 / f64::from(period_us as f32)) as f32;
    (48_000.0 / f64::from(frequency_khz)).round() as u32
}

pub(super) fn sdk_high_ticks(high_us: f64) -> u32 {
    (48.0 * f64::from(high_us as f32)).round() as u32
}

/// Prefer the requested duration, then the adjacent SDK float in the required
/// direction. The tick center also covers boundaries shared by period and high.
fn time_candidates(us: f64, current_ticks: u32, target: u32) -> [f64; 3] {
    let adjacent = if current_ticks < target {
        (us as f32).next_up()
    } else {
        (us as f32).next_down()
    };
    [us, f64::from(adjacent), f64::from(target) / 48.0]
}

impl Lcs2PwmTiming {
    pub fn for_waveform(
        signal: &SourceSignal,
        estimate: &PwmEstimate,
        target: &ControllerPower,
    ) -> Option<Self> {
        let (
            SourceSignal::DiodePwm { period_us },
            ControllerPower::DiodePwm {
                period_ticks,
                high_ticks,
            },
        ) = (signal, target)
        else {
            return None;
        };
        let valid = MIN_PULSE_US..=MAX_PULSE_US;
        if !valid.contains(period_us)
            || !valid.contains(&estimate.high_time_us)
            || *high_ticks == 0
            || high_ticks > period_ticks
        {
            return None;
        }
        for period in time_candidates(*period_us, sdk_period_ticks(*period_us), *period_ticks) {
            if !valid.contains(&period) || sdk_period_ticks(period) != *period_ticks {
                continue;
            }
            let high = estimate.high_time_us.min(period);
            for width in time_candidates(high, sdk_high_ticks(high), *high_ticks) {
                if (MIN_PULSE_US..=period).contains(&width) && sdk_high_ticks(width) == *high_ticks
                {
                    return Some(Self {
                        period_us: period,
                        pulse_length_us: width,
                    });
                }
            }
        }
        None
    }
}

/// Known arguments only. The controller's PWM pulse length is separate from
/// the MOPA width. Its source-specific mapping is still unverified on a Gweike G3.
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum SourceSignal {
    Fiber {
        period_us: f64,
        mopa_width_ns: Option<u16>,
        /// None when the requested percentage cannot be encoded exactly.
        power_percent_u8: Option<u8>,
    },
    DiodePwm {
        period_us: f64,
    },
}

impl SourceSignal {
    pub fn from_request(
        source: GalvoSourceKind,
        frequency_khz: f64,
        pulse_width_ns: Option<u32>,
        power_percent: f64,
    ) -> Result<Self, String> {
        let period_us = 1000.0 / frequency_khz;
        if !(MIN_PULSE_US..=MAX_PULSE_US).contains(&period_us) {
            return Err(format!(
                "The requested {frequency_khz} kHz is outside the BSL SDK pulse-period range (0.021 to 1365 µs)."
            ));
        }
        if !(0.0..=100.0).contains(&power_percent) {
            return Err("The requested power must be between 0 and 100 percent.".into());
        }
        match source {
            GalvoSourceKind::Fiber => {
                let mopa_width_ns = pulse_width_ns.map(|width| {
                    u16::try_from(width).ok().filter(|value| *value != 0)
                        .ok_or_else(|| format!("The requested MOPA pulse width of {width} ns is outside the BSL SDK range (1 to 65535 ns)."))
                }).transpose()?;
                Ok(Self::Fiber {
                    period_us,
                    mopa_width_ns,
                    power_percent_u8: (power_percent.fract() == 0.0).then_some(power_percent as u8),
                })
            }
            GalvoSourceKind::Diode | GalvoSourceKind::Uv | GalvoSourceKind::Co2 => {
                Ok(Self::DiodePwm { period_us })
            }
        }
    }

    pub fn estimate_pwm(&self, requested_percent: f64, map: &[f64; 11]) -> Option<PwmEstimate> {
        let Self::DiodePwm { period_us } = self else {
            return None;
        };
        if !(0.0..=100.0).contains(&requested_percent) {
            return None;
        }
        let lower = (requested_percent / 10.0) as usize;
        let upper = (lower + 1).min(10);
        let offset = requested_percent - (lower * 10) as f64;
        let slope = (map[upper] - map[lower]) / 10.0;
        let duty_percent = map[lower] + offset * slope;
        Some(PwmEstimate {
            duty_percent,
            high_time_us: period_us * duty_percent / 100.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check a direct USB job makes for one whole percent.
    fn native_check(map: &[f64; 11], percent: u8) -> bool {
        let source = GalvoSource {
            kind: GalvoSourceKind::Fiber,
            fiber_power_map_percent: Some(*map),
            ..GalvoSource::default()
        };
        matches!(
            ControllerPower::for_source(&source, f64::from(percent), 30.0),
            Some(ControllerPower::Fiber { level_2_0_61, level_2_0_65 })
                if u32::from(level_2_0_61) == u32::from(percent) * 65535 / 100
                    && u32::from(level_2_0_65) == u32::from(percent) * 255 / 100
        )
    }

    #[test]
    fn is_plain_power_curve_matches_the_native_check() {
        let identity: [f64; 11] = std::array::from_fn(|i| (i * 10) as f64);
        let bent: [f64; 11] = std::array::from_fn(|i| ((i * 10) as f64).powf(1.1).min(100.0));
        let mut nudged = identity;
        nudged[5] = 50.5;
        for map in [identity, bent, nudged] {
            let every = (0..=100).all(|percent| native_check(&map, percent));
            assert_eq!(is_plain_power_curve(&map), every, "{map:?}");
        }
        assert!(is_plain_power_curve(&identity));
        assert!(!is_plain_power_curve(&bent));
        assert!(!is_plain_power_curve(&nudged));
    }

    #[test]
    fn uv_and_co2_pulses_follow_the_standard_power_curve() {
        for kind in [GalvoSourceKind::Uv, GalvoSourceKind::Co2] {
            let mut source = GalvoSource {
                kind,
                ..GalvoSource::default()
            };
            source.fill_standard_bsl_values();
            // 20 kHz is 2400 ticks of the controller's clock.
            for (percent, high) in [(1.0, 252), (50.0, 840), (100.0, 1440)] {
                let power = ControllerPower::for_source(&source, percent, 20.0).unwrap();
                assert_eq!(
                    power,
                    ControllerPower::DiodePwm {
                        period_ticks: 2400,
                        high_ticks: high
                    }
                );
                let signal = SourceSignal::from_request(kind, 20.0, None, percent).unwrap();
                let estimate = signal
                    .estimate_pwm(percent, &source.pwm_duty_map_percent.unwrap())
                    .unwrap();
                assert!(Lcs2PwmTiming::for_waveform(&signal, &estimate, &power).is_some());
            }
        }
    }

    #[test]
    fn bsl_pulse_units_preserve_fractional_frequency_and_distinct_source_fields() {
        for (khz, period) in [(1.0, 1000.0), (30.1, 1000.0 / 30.1), (4000.0, 0.25)] {
            assert_eq!(
                SourceSignal::from_request(GalvoSourceKind::Fiber, khz, Some(200), 1.0),
                Ok(SourceSignal::Fiber {
                    period_us: period,
                    mopa_width_ns: Some(200),
                    power_percent_u8: Some(1)
                })
            );
        }
        assert_eq!(
            SourceSignal::from_request(GalvoSourceKind::Fiber, 50., None, 0.84),
            Ok(SourceSignal::Fiber {
                period_us: 20.,
                mopa_width_ns: None,
                power_percent_u8: None
            })
        );
        assert_eq!(
            SourceSignal::from_request(GalvoSourceKind::Diode, 50., Some(200), 0.84),
            Ok(SourceSignal::DiodePwm { period_us: 20. })
        );
    }

    #[test]
    fn pwm_estimate_uses_the_machine_table_and_keeps_short_pulses() {
        let signal = SourceSignal::from_request(GalvoSourceKind::Diode, 200., None, 15.).unwrap();
        let mut map = std::array::from_fn(|i| (i * 10) as f64);
        let threshold = signal.estimate_pwm(0.42, &map).unwrap();
        assert_eq!(threshold.high_time_us, MIN_PULSE_US);
        assert!(!threshold.below_sdk_minimum());
        map[1] = 5.;
        for (power, expected) in [(0., 0.), (10., 5.), (15., 12.5), (100., 100.)] {
            let modeled = signal.estimate_pwm(power, &map).unwrap();
            assert_eq!(modeled.duty_percent, expected);
            assert_eq!(modeled.high_time_us, 5. * (expected / 100.));
            assert!(!modeled.below_sdk_minimum());
        }
        let short = signal.estimate_pwm(0.4, &map).unwrap();
        assert!((short.high_time_us - 0.01).abs() < 1e-12);
        assert!(short.below_sdk_minimum());
        let fiber =
            SourceSignal::from_request(GalvoSourceKind::Fiber, 200., Some(100), 15.).unwrap();
        assert!(fiber.estimate_pwm(15., &map).is_none());
    }

    #[test]
    fn factory_power_encoding_respects_each_curve_and_controller_resolution() {
        let identity = std::array::from_fn(|i| (i * 10) as f64);
        let mut source = GalvoSource::default();
        assert_eq!(ControllerPower::for_source(&source, 50.0, 30.0), None);
        source.fiber_power_map_percent = Some(identity);
        for (percent, level_2_0_61, level_2_0_65) in [
            (0.39, 255, 0),
            (0.4, 262, 1),
            (50., 32767, 127),
            (60., 39321, 153),
            (100., 65535, 255),
        ] {
            assert_eq!(
                ControllerPower::for_source(&source, percent, 30.0),
                Some(ControllerPower::Fiber {
                    level_2_0_61,
                    level_2_0_65
                })
            );
        }
        source.kind = GalvoSourceKind::Diode;
        assert_eq!(ControllerPower::for_source(&source, 50.0, 30.0), None);
        let mut map = identity;
        map[1] = 5.;
        source.pwm_duty_map_percent = Some(map);
        for (percent, high_ticks) in [(0.25, 0), (1.25, 2), (10., 12), (15., 30), (100., 240)] {
            assert_eq!(
                ControllerPower::for_source(&source, percent, 200.0),
                Some(ControllerPower::DiodePwm {
                    period_ticks: 240,
                    high_ticks
                })
            );
        }
    }

    #[test]
    fn native_pwm_timing_reproduces_factory_ticks_across_float_boundaries() {
        let identity = std::array::from_fn(|i| (i * 10) as f64);
        let source = GalvoSource {
            kind: GalvoSourceKind::Diode,
            pwm_duty_map_percent: Some(identity),
            ..Default::default()
        };
        for (freq, power, expected_period, expected_high, naive_period, naive_high, available) in [
            (30., 60., 1600, 960, 1600, 960, true),
            (199.58420041407152, 15., 241, 36, 240, 36, true),
            (190.09901065385748, 60., 252, 151, 252, 152, true),
            (198.7577647981688, 100., 241, 241, 241, 242, true),
            (200., 0.4, 240, 1, 240, 1, false), // 0.020 µs is below the SDK minimum.
            (200., 0.42, 240, 1, 240, 1, true),
            (200., 0., 240, 0, 240, 0, false),
            (200., 100., 240, 240, 240, 240, true),
        ] {
            let signal = SourceSignal::from_request(source.kind, freq, None, power).unwrap();
            let estimate = signal.estimate_pwm(power, &identity).unwrap();
            let target = ControllerPower::for_source(&source, power, freq).unwrap();
            assert_eq!(
                target,
                ControllerPower::DiodePwm {
                    period_ticks: expected_period,
                    high_ticks: expected_high
                }
            );
            assert_eq!(sdk_period_ticks(1000. / freq), naive_period);
            assert_eq!(sdk_high_ticks(estimate.high_time_us), naive_high);
            let result = Lcs2PwmTiming::for_waveform(&signal, &estimate, &target);
            assert_eq!(result.is_some(), available);
            if let Some(timing) = result {
                assert_eq!(sdk_period_ticks(timing.period_us), expected_period);
                assert_eq!(sdk_high_ticks(timing.pulse_length_us), expected_high);
                assert!(timing.pulse_length_us <= timing.period_us);
                if naive_period == expected_period && naive_high == expected_high {
                    assert_eq!(timing.period_us, 1000. / freq);
                    assert_eq!(timing.pulse_length_us, estimate.high_time_us);
                }
            }
        }
    }

    #[test]
    fn pulse_requests_must_fit_the_sdk_argument_ranges() {
        for freq in [0., -30., 0.7, 50_000., f64::INFINITY, f64::NAN] {
            assert!(SourceSignal::from_request(GalvoSourceKind::Fiber, freq, None, 1.).is_err());
        }
        for width in [0, 65536, u32::MAX] {
            assert!(
                SourceSignal::from_request(GalvoSourceKind::Fiber, 30., Some(width), 1.).is_err()
            );
        }
        for width in [1, 65535] {
            assert!(
                SourceSignal::from_request(GalvoSourceKind::Fiber, 30., Some(width), 1.).is_ok()
            );
        }
        for power in [-0.01, 100.01, f64::NAN] {
            assert!(SourceSignal::from_request(GalvoSourceKind::Fiber, 30., None, power).is_err());
        }
    }
}
