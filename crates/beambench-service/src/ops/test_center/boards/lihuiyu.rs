use super::*;
use beambench_lihuiyu::{
    LihuiyuTransferConfig, LihuiyuTransport, M2_MILLIMETRES_PER_STEP,
    virtual_controller::LihuiyuVirtualUsbIo,
};

pub(super) fn compile(
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
) -> Result<Trace, String> {
    let job = machine::compile_lihuiyu_execution_plan(plan, project, profile)?;
    let config = LihuiyuTransferConfig {
        status_delay: std::time::Duration::ZERO,
        ..Default::default()
    };
    let mut pipe =
        LihuiyuTransport::new(LihuiyuVirtualUsbIo::m2_nano(), config).map_err(|e| e.to_string())?;
    pipe.connect().map_err(|e| e.to_string())?;
    pipe.send_job(&job).map_err(|e| e.to_string())?;
    let mut trace = Trace::new("Lihuiyu virtual M2 USB and EGV replay");
    trace.warnings.push("100% means beam enabled. Actual power is set on the panel. Speed uses the M2 timer and excludes rapid travel and acceleration.".into());
    if job.summary.binary_power_conversion_count > 0 {
        trace
            .warnings
            .push("The M2 compiler converted variable power to binary output.".into());
    }
    let steps = replay(pipe.io().controller().controller_bytes(), &mut trace)?;
    if steps != job.final_position_steps.map(i64::from) {
        return Err(format!(
            "Decoded M2 endpoint {steps:?} differs from compiler target {:?} in motor steps.",
            job.final_position_steps
        ));
    }
    Ok(trace)
}

fn digits(data: &[u8]) -> Result<i64, String> {
    std::str::from_utf8(data)
        .map_err(|e| e.to_string())?
        .parse::<i64>()
        .map_err(|e| e.to_string())
}

fn distance(data: &mut &[u8]) -> Result<i64, String> {
    let mut steps = 0;
    while let Some(rest) = data.strip_prefix(b"z") {
        steps += 255;
        *data = rest;
    }
    let (count, bytes) = match *data {
        [c @ b'a'..=b'y', ..] => (i64::from(c - b'a') + 1, 1),
        [b'|', c @ b'a'..=b'z', ..] => (i64::from(c - b'a') + 26, 2),
        [b'0'..=b'9', _, _, ..] => (digits(&data[..3])?, 3),
        _ if steps > 0 => (0, 0),
        _ => return Err("Malformed M2 travel distance.".into()),
    };
    *data = &data[bytes..];
    Ok(steps + count)
}

fn replay(mut data: &[u8], trace: &mut Trace) -> Result<[i64; 2], String> {
    let mut head = Head::default();
    let (mut x, mut y) = (0_i64, 0_i64);
    let (mut dx, mut dy) = (1, 1);
    let mut direction = b'B';
    let mut powered = false;
    let mut speed = 0.;
    while let Some((&byte, rest)) = data.split_first() {
        match data {
            [b'I', b'C', b'V', ..] if data.len() >= 20 && data[19] == b'C' => {
                // M2 vector timer = 65536 - 8 - (12120 / 12) * 25.4 / feed.
                let timer = digits(&data[3..6])? * 256 + digits(&data[6..9])?;
                speed = 1010. * 25.4 / (65528 - timer) as f64;
                data = &data[20..];
                continue;
            }
            [b'S', b'1', b'E' | b'P', tail @ ..] => {
                data = tail;
                powered = false;
                continue;
            }
            [b'F', b'N', b'S', b'E', tail @ ..] => {
                data = tail;
                powered = false;
                continue;
            }
            _ => {}
        }
        match byte {
            b'I' => {
                powered = false;
                speed = 0.;
            }
            b'N' | b'F' => {} // direction preamble or trailing packet padding
            b'B' | b'T' => {
                dx = if byte == b'B' { 1 } else { -1 };
                direction = byte;
            }
            b'R' | b'L' => {
                dy = if byte == b'R' { 1 } else { -1 };
                direction = byte;
            }
            b'M' => direction = byte,
            b'D' => powered = true,
            b'U' => powered = false,
            _ => {
                let steps = distance(&mut data)?;
                if matches!(direction, b'B' | b'T' | b'M') {
                    x += dx * steps;
                }
                if matches!(direction, b'R' | b'L' | b'M') {
                    y += dy * steps;
                }
                let point = (
                    x as f64 * M2_MILLIMETRES_PER_STEP,
                    y as f64 * M2_MILLIMETRES_PER_STEP,
                );
                let output = if powered { 100. } else { 0. };
                head.line(
                    trace,
                    point,
                    output,
                    speed,
                    &format!("EGV {} {steps}", char::from(direction)),
                )?;
                continue;
            }
        }
        data = rest;
    }
    Ok([x, y])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m2_replay_preserves_signs_when_switching_between_axis_and_diagonal() {
        let mut trace = Trace::new("test");
        let endpoint = replay(
            b"IBjRjS1PICV2490731016000027CNLBS1EDbLbBbMbLbFNSE",
            &mut trace,
        )
        .unwrap();
        assert_eq!(endpoint, [16, 4]);
        let path: Vec<_> = trace
            .motions
            .iter()
            .filter(|m| m.power > 0.)
            .map(|m| {
                (
                    (m.x / M2_MILLIMETRES_PER_STEP).round() as i64,
                    (m.y / M2_MILLIMETRES_PER_STEP).round() as i64,
                )
            })
            .collect();
        assert_eq!(path, [(12, 10), (12, 8), (14, 8), (16, 6), (16, 4)]);
    }
}
