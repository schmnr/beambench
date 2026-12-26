use super::*;
use beambench_galvo::bsl::{mark_list::ListCall, mirror::MIRROR_SLOT};

impl BslJobPlan {
    /// Translate every group before returning a trace. Controller settings in
    /// the group header are prerequisites outside the list.
    pub fn into_sdk_calls(self) -> ServiceResult<BslJobPlan<ListCall>> {
        let mut remaining = GalvoCompileConfig::default().max_commands;
        let groups = self
            .groups
            .into_iter()
            .map(|group| group.into_sdk_calls(&mut remaining))
            .collect::<ServiceResult<_>>()?;
        Ok(BslJobPlan {
            groups,
            fiber_oscillator: self.fiber_oscillator,
            warnings: self.warnings,
        })
    }
}

impl BslJobGroup {
    fn into_sdk_calls(self, remaining: &mut usize) -> ServiceResult<BslJobGroup<ListCall>> {
        use BslJobStep::*;
        use ListCall::*;
        if self.calibration.is_none() {
            return Err(ServiceError::invalid_state(
                "Uncalibrated virtual lists cannot be staged.",
            ));
        }
        charge_commands(remaining, self.operations.len())?;
        let mut calls = Vec::with_capacity(self.operations.len());
        for step in self.operations {
            let call = match step {
                BeginList => NSetStartList { slot: MIRROR_SLOT },
                EndList => NSetEndOfList,
                RequireSourceSettings {
                    lcs2,
                    controller_power,
                    lcs2_pwm_timing,
                    power_percent,
                    frequency_khz,
                    ..
                } => {
                    let invalid = |reason: &str| {
                        ServiceError::invalid_input(format!(
                            "Cannot prepare native list settings for {} at {power_percent}% and {frequency_khz} kHz: {reason}.",
                            self.source_id
                        ))
                    };
                    let saved = self.pen_pulses.ok_or_else(|| {
                        invalid("the profile lacks this source's saved factory pen pulse fields")
                    })?;
                    match lcs2 {
                        SourceSignal::Fiber {
                            period_us,
                            mopa_width_ns,
                            power_percent_u8,
                        } => {
                            if self.g3_laser_mode != Some(3) && saved.pulse_width_us > period_us {
                                return Err(invalid(&format!(
                                    "the saved fiber pulse timing limits this source to {} kHz",
                                    1000.0 / saved.pulse_width_us
                                )));
                            }
                            let percent = power_percent_u8.ok_or_else(|| {
                                invalid("the fiber SDK command requires whole percentages")
                            })?;
                            // A fiber whose pulse width cannot be changed has
                            // none to choose: it marks with its saved width.
                            let width = mopa_width_ns.unwrap_or(saved.mopa_width_ns);
                            let Some(power @ ControllerPower::Fiber { level_2_0_65, .. }) =
                                controller_power
                            else {
                                return Err(invalid("the saved fiber power curve is missing"));
                            };
                            // Setup checks the whole curve the same way.
                            if self.g3_laser_mode == Some(3) {
                                if !beambench_core::galvo::bsl_mopa_width_fits(
                                    u32::from(width),
                                    frequency_khz,
                                ) {
                                    return Err(invalid(
                                        "the MOPA pulse must be shorter than the repetition period",
                                    ));
                                }
                                let curve = self.mopa_curve.ok_or_else(|| {
                                    invalid("native fiber power for this saved curve has not been verified")
                                })?;
                                if percent != 0 && curve.level(percent) != level_2_0_65 {
                                    return Err(invalid(
                                        "the saved MOPA curve disagrees with the planned power",
                                    ));
                                }
                            } else if !power.is_plain_fiber_power(percent) {
                                return Err(invalid(
                                    "native fiber power for this saved curve has not been verified",
                                ));
                            }
                            charge_commands(remaining, 1)?;
                            calls.push(NSetLaserPulses {
                                period_us,
                                pulse_length_us: saved.pulse_width_us,
                                mopa_width_ns: width,
                            });
                            NSetLaserPower { percent }
                        }
                        SourceSignal::DiodePwm { .. } => {
                            let timing = lcs2_pwm_timing.ok_or_else(|| invalid("no supported pulse timing matches the saved factory PWM waveform"))?;
                            NSetLaserPulses {
                                period_us: timing.period_us,
                                pulse_length_us: timing.pulse_length_us,
                                mopa_width_ns: saved.mopa_width_ns,
                            }
                        }
                    }
                }
                SetJumpSpeed { mm_per_second } => NSetJumpSpeed { mm_per_second },
                SetMarkSpeed { mm_per_second } => NSetMarkSpeed { mm_per_second },
                SetLaserDelays { on_us, off_us } => NSetLaserDelays {
                    on_us: on_us.into(),
                    off_us: off_us.into(),
                },
                SetScannerDelays {
                    mark_us,
                    polygon_us,
                } => NSetScannerDelays {
                    mark_us: mark_us.into(),
                    polygon_us: polygon_us.into(),
                },
                JumpAbsolute { x_mm, y_mm } => NJumpAbs { x_mm, y_mm },
                LongDelay { microseconds } => NLongDelay { microseconds },
                MarkContour(path) => Contour(path),
                MarkAbsolute { x_mm, y_mm, smooth } => NMarkAbs { x_mm, y_mm, smooth },
                BslJobStep::PassStart { pass, total, round } => {
                    ListCall::PassStart { pass, total, round }
                }
            };
            calls.push(call);
        }
        Ok(BslJobGroup {
            lift_pulses: self.lift_pulses,
            source_id: self.source_id,
            source_kind: self.source_kind,
            focus: self.focus,
            calibration: self.calibration,
            source_output: self.source_output,
            delay_mode: self.delay_mode,
            pen_pulses: self.pen_pulses,
            mopa_curve: self.mopa_curve,
            g3_laser_mode: self.g3_laser_mode,
            g3_mo_timing: self.g3_mo_timing,
            source_start_us: self.source_start_us,
            operations: calls,
        })
    }
}
