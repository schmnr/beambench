//! Simulator-only motion blocks. These omit the controller header, panel
//! images and trailer. The machine-file export path never calls this module.
use super::*;

fn um(mm: f64) -> Result<i64, String> {
    mm_to_um_i64(mm).map_err(|e| e.message)
}

fn power(percent: f64) -> Result<[u8; 2], String> {
    if !(0.0..=100.0).contains(&percent) {
        return Err("Invalid virtual layer power.".into());
    }
    Ok(encode_power14(percent / 100.))
}

fn timed_point(out: &mut WireOut, p: Point2D, ms: f64) -> Result<(), String> {
    let us = um(ms).map_err(|_| "Invalid virtual hole time.")?;
    if us <= 0 {
        return Err("Invalid virtual hole time.".into());
    }
    // LaserCAD Hole inserts a delay in microseconds after each absolute
    // move. Only the delay is powered, including at the very first point.
    out.xy(&[0x80], um(p.x)?, um(p.y)?)
        .c(&[0xC9, 0x10])
        .c(&encode_num35(us));
    Ok(())
}

fn charge(remaining: &mut usize, n: usize) -> Result<(), String> {
    *remaining = remaining
        .checked_sub(n)
        .ok_or("Virtual Trocen trace exceeds the motion limit.")?;
    Ok(())
}

fn gray_rows(
    out: &mut WireOut,
    rows: &[beambench_planner::Scanline],
    remaining: &mut usize,
) -> Result<(), String> {
    let mut from = None;
    for row in rows {
        let y = um(row.y_mm)?;
        let forward = row.direction == ScanDirection::LeftToRight;
        let mut runs: Vec<_> = row.runs.iter().collect();
        runs.sort_by(|a, b| a.start_x_mm.total_cmp(&b.start_x_mm));
        if !forward {
            runs.reverse();
        }
        for run in runs {
            let (mut start, mut end) = (run.start_x_mm, run.end_x_mm);
            if !forward {
                std::mem::swap(&mut start, &mut end);
            }
            let mut x = um(start)?;
            if from != Some((x, y)) {
                charge(remaining, 1)?;
                out.mv(from, x, y, false);
            }
            from = Some((x, y));
            let tones = if run.power_values.is_empty() {
                &[255][..]
            } else {
                &run.power_values[..]
            };
            let sample = |i: usize| tones[if forward { i } else { tones.len() - 1 - i }];
            for i in 0..tones.len() {
                let shade = sample(i);
                if i + 1 < tones.len() && shade == sample(i + 1) {
                    continue;
                }
                charge(remaining, 1)?;
                let next = um(start + (end - start) * (i + 1) as f64 / tones.len() as f64)?;
                if next == x {
                    return Err("unsupported: Tone change below file resolution.".into());
                }
                // The two shade words are normalized, separate from the
                // layer's minimum and maximum power. Never draw a gap.
                if shade != 0 {
                    let level = encode_power14(f64::from(shade) / 255.);
                    out.c(&[0xC6]).c(&level).c(&[0xC7]).c(&level);
                }
                out.mv(from, next, y, shade != 0);
                x = next;
                from = Some((x, y));
            }
        }
    }
    Ok(())
}

pub(in crate::ops) fn trocen(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    metadata: &OfflineExportMetadata,
    mut remaining: usize,
) -> Result<Option<Vec<u8>>, String> {
    if profile.rotary_enabled
        || plan.has_depth_passes()
        || plan.has_pierce_pauses()
        || metadata.material_height_mm.is_some()
        || !metadata.focus_step_layer_ids.is_empty()
        || !metadata.z_offset_cut_entry_ids.is_empty()
        || !metadata.z_step_cut_entry_ids.is_empty()
    {
        return Ok(None);
    }
    // Decide before expanding any pixels. Mixed projects with a cut or
    // unsupported raster settings must follow the normal export checks.
    let mut has_marks = false;
    for segment in &plan.segments {
        match segment {
            PlanSegment::Travel { .. } => continue,
            PlanSegment::Dot { .. } => {}
            PlanSegment::Raster {
                power_mode: PowerMode::Grayscale,
                scan_axis: ScanAxis::Horizontal,
                scan_angle_deg,
                ramp_length_mm,
                ..
            } if *scan_angle_deg == 0. && *ramp_length_mm == 0. => {}
            _ => return Ok(None),
        }
        has_marks = true;
    }
    if !has_marks {
        return Ok(None);
    }
    let mut out = WireOut::with_capacity(1024, [0x80, 0xA0]);
    out.c(&[0xE8, 0x61])
        .c(&encode_num35(TROCEN_IDLE_SPEED_UM_S));
    for segment in &plan.segments {
        let (mode, min, max, speed) = match segment {
            PlanSegment::Travel { .. } => continue,
            PlanSegment::Dot {
                power_percent,
                speed_mm_min,
                ..
            } => (0, *power_percent, *power_percent, *speed_mm_min),
            PlanSegment::Raster {
                power_min_percent,
                power_max_percent,
                speed_mm_min,
                direction_mode,
                ..
            } => (
                if *direction_mode == DirectionMode::Bidirectional {
                    1
                } else {
                    2
                },
                *power_min_percent,
                *power_max_percent,
                *speed_mm_min,
            ),
            _ => unreachable!(),
        };
        let speed = um(speed / 60.).map_err(|_| "Invalid virtual layer speed.")?;
        if speed <= 0 || min > max || power(max)? == [0, 0] {
            return Err("Invalid virtual layer speed or power range.".into());
        }
        out.c(&[0xCB, 1, mode])
            .c(&[0xC8, 2])
            .c(&encode_num35(speed))
            .c(&[0xC9, 1])
            .c(&power(min)?)
            .c(&[0xC9, 2])
            .c(&power(max)?);
        match segment {
            PlanSegment::Dot {
                points,
                dot_time_ms,
                ..
            } => {
                for &p in points {
                    charge(&mut remaining, 2)?;
                    timed_point(&mut out, p, *dot_time_ms)?;
                }
            }
            PlanSegment::Raster { scanlines, .. } => {
                gray_rows(&mut out, scanlines, &mut remaining)?
            }
            _ => unreachable!(),
        }
    }
    Ok(Some(out.buf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_planner::{ScanRun, Scanline};

    #[test]
    fn laser_cad_hole_duration_changes_only_the_timed_command() {
        for (ms, data) in [(20., [1, 28, 32]), (40., [2, 56, 64])] {
            let mut o = WireOut::with_capacity(32, [0x80, 0xa0]);
            timed_point(&mut o, Point2D::new(16., 16.), ms).unwrap();
            assert_eq!(
                &o.buf[..15],
                &[0x80, 0, 0, 0, 125, 0, 0, 0, 0, 125, 0, 0xc9, 0x10, 0, 0]
            );
            assert_eq!(o.buf[15..], data);
        }
    }

    #[test]
    fn laser_cad_gray_engrave_matches_eight_shades_in_both_directions() {
        let run = ScanRun {
            start_x_mm: 0.,
            end_x_mm: 6.4,
            power_values: vec![31, 63, 95, 127, 159, 191, 223, 255],
        };
        let rows = [
            Scanline {
                y_mm: 0.,
                runs: vec![run.clone()].into(),
                direction: ScanDirection::LeftToRight,
            },
            Scanline {
                y_mm: 0.1,
                runs: vec![run].into(),
                direction: ScanDirection::RightToLeft,
            },
        ];
        let mut o = WireOut::with_capacity(192, [0x80, 0xa0]);
        let mut budget = 18;
        gray_rows(&mut o, &rows, &mut budget).unwrap();
        assert_eq!(budget, 0);
        // Independent 14-bit levels from an eight-band LaserCAD 8.19.2 ramp.
        let levels = [
            [15, 71],
            [31, 79],
            [47, 87],
            [63, 95],
            [79, 103],
            [95, 111],
            [111, 119],
            [127, 127],
        ];
        let mut expected = vec![0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        for [hi, lo] in levels {
            expected.extend([0xc6, hi, lo, 0xc7, hi, lo, 0xa2, 6, 32]);
        }
        expected.extend([0x83, 0, 100]);
        for [hi, lo] in levels.into_iter().rev() {
            expected.extend([0xc6, hi, lo, 0xc7, hi, lo, 0xa2, 121, 96]);
        }
        assert_eq!(o.buf, expected);
    }

    #[test]
    fn clear_pixels_are_travel_and_the_budget_includes_positioning() {
        let row = Scanline {
            y_mm: 0.,
            direction: ScanDirection::LeftToRight,
            runs: vec![ScanRun {
                start_x_mm: 0.,
                end_x_mm: 3.,
                power_values: vec![255, 0, 255],
            }]
            .into(),
        };
        let mut o = WireOut::with_capacity(64, [0x80, 0xa0]);
        assert!(gray_rows(&mut o, std::slice::from_ref(&row), &mut 3).is_err());
        o.buf.clear();
        gray_rows(&mut o, &[row], &mut 4).unwrap();
        assert_eq!(
            o.buf.into_iter().filter(|&b| b >= 0x80).collect::<Vec<_>>(),
            [0x80, 0xc6, 0xc7, 0xa2, 0x82, 0xc6, 0xc7, 0xa2]
        );
    }
}
