//! Check the commands excluded from ordinary XY replay. A P3 focus
//! file has one setup, a lift before each vector pass and a final park.
use super::near;

const HEAD: &str = "# P100 VECTOR HEAD\nG04 P00.10\nG90\nM32X1960Y0500\nM0540X350000Y200000\n";

fn position(line: Option<&str>, expected: f64) -> Result<f64, String> {
    let v = line
        .and_then(|s| s.strip_prefix("G00 V"))
        .and_then(|s| s.strip_suffix(" F2400"))
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| near(*v, expected))
        .ok_or("Invalid P3 lifting platform position or speed.")?;
    Ok(v)
}

pub(super) fn header(text: &str, expected: f64) -> Result<f64, String> {
    let setup = text.strip_suffix(HEAD).ok_or("Missing P3 vector setup.")?;
    let mut commands = setup.lines().filter(|s| !s.starts_with('#'));
    let before = [
        "G90",
        "G00 F3000",
        "M2518S02",
        "M9064 B04",
        "G0198 P70 \"M9064 B04\"",
        "G0198 P78 \"M9064 B04\"",
        "M9039 C02",
        "G0198 P69 \"M9039 C02\"",
        "G0198 P76 \"M9039 V50\"",
        "G0198 P76 \"M9043 H05 I05 J05 K0194 L05 M05\"",
        "M32X1960Y0500",
    ];
    if !setup
        .lines()
        .any(|l| l == "# WorkingInfo={\"mode\":\"LIFTING_PLATFORM_PROCESS\"}")
        || !commands.by_ref().take(before.len()).eq(before)
    {
        return Err("Unexpected P3 lifting platform setup.".into());
    }
    let base = position(commands.next(), expected)?;
    if !commands.eq([
        "G04 P01",
        "G00 F030000",
        "G00 X00 Y00",
        "G00 U00",
        "M04 S00",
        "G01 F1000",
        "M19 S01",
        "M18 S00",
        "M0541 S01",
    ]) {
        return Err("Unexpected initial P3 motion.".into());
    }
    Ok(base)
}

pub(super) fn pass(
    code: &str,
    gap: &str,
    expected: f64,
    previous: f64,
    last: bool,
) -> Result<f64, String> {
    if gap != if last { "" } else { HEAD } {
        return Err("Unexpected instructions between P3 passes.".into());
    }
    let code = code
        .strip_suffix("# P100 VECTOR TAIL\n")
        .ok_or("Missing P3 vector tail.")?;
    let mut lines = code.lines().peekable();
    if !lines
        .next()
        .is_some_and(|s| s.starts_with("# blockConfig=") && s.contains("\"isVector\":true"))
        || lines.next() != Some("M2519S01T00")
        || lines.next() != Some("M2627 S01")
    {
        return Err("Invalid P3 vector block.".into());
    }
    let off = lines.next_if_eq(&"G00 S00").is_some();
    let v = position(lines.next(), expected)?;
    if !off && !near(v, previous) {
        return Err("Missing power off before P3 platform change.".into());
    }
    if !lines
        .by_ref()
        .take(3)
        .eq(["G00 F030000", "M32X1960Y1000", "M0540X200000Y200000"])
        || !lines
            .next()
            .and_then(|l| l.strip_prefix("M15 S"))
            .and_then(|s| s.parse::<u16>().ok())
            .is_some_and(|s| s <= 1000)
        || lines.next() != Some("M2509 B01")
    {
        return Err("Invalid P3 speed or air setup after lift.".into());
    }
    // The first rapid locates the head. The lens remains at Z40 for
    // the entire marking pass. XY words are verified in the main replay.
    let rapid = |s: &str| s.starts_with("G00X") && !s.contains(['Z', 'V', 'S']);
    if !lines.next().is_some_and(rapid)
        || lines.next() != Some("G00Z40")
        || !lines.all(|s| rapid(s) || (s.starts_with("G01X") && !s.contains(['Z', 'V'])))
    {
        return Err("Unexpected P3 lens or marking sequence.".into());
    }
    Ok(v)
}

pub(super) fn shutdown(text: &str, base: f64, raised: bool) -> Result<(), String> {
    let mut lines = text.lines();
    if !lines
        .by_ref()
        .take(5)
        .eq(["# P100 TAIL", "G04 P00.10", "G90", "G00 S00", "M03 S00"])
    {
        return Err("Missing P3 power off.".into());
    }
    if raised {
        position(lines.next(), base)?;
        if lines.next() != Some("G00 F030000") {
            return Err("Missing travel speed after P3 return.".into());
        }
    }
    if !lines.eq([
        "G00 Z00",
        "G00 X00 Y00 F030000",
        "G00 U00 F012000",
        "G00 F010000",
        "G01 F010000",
        "M0109 S00",
        "M06 P01",
    ]) {
        return Err("Invalid P3 shutdown or park.".into());
    }
    Ok(())
}
