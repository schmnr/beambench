//! Passive, single-device Windows USB capture. No device handle or controller commands.
use super::*;
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;

#[cfg(windows)]
#[path = "capture_client.rs"]
mod capture_client;
#[cfg(windows)]
#[path = "discovery_bridge.rs"]
mod discovery_bridge;
#[cfg(windows)]
pub use discovery_bridge::run as discovery_session;

const LIMIT: usize = 2 * 1024 * 1024;
const CAP: &str = r"C:\Program Files\USBPcap\USBPcapCMD.exe";
static ACTIVE: AtomicBool = AtomicBool::new(false);
static FINISH: AtomicBool = AtomicBool::new(false);

/// Stop only the passive reader. Never signal the controller or the vendor application.
pub fn finish_recording() -> bool {
    if !ACTIVE.load(Ordering::Acquire) {
        return false;
    }
    FINISH.store(true, Ordering::Release);
    true
}

struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

fn selected(ctx: &ServiceContext, vid: u16, pid: u16) -> Result<(Uuid, UsbInstance), String> {
    ensure_no_active_job(ctx).map_err(|e| e.to_string())?;
    let guard = ctx
        .onboarding_session
        .lock()
        .map_err(|_| "Session unavailable")?;
    let s = guard.as_ref().ok_or("Scan the device first.")?;
    let t = s.triage.as_ref().ok_or("Repeat the attached scan.")?;
    let [d] = t.diff.usb_devices.as_slice() else {
        return Err("Select only the laser USB device.".into());
    };
    let permitted = |class: u8| matches!(class, 2 | 7 | 10 | 255);
    if (d.vendor_id, d.product_id) != (vid, pid)
        || !(permitted(d.device_class) || matches!(d.device_class, 0 | 239))
        || d.interfaces.iter().any(|i| !permitted(i.class))
        || (d.interfaces.is_empty() && !permitted(d.device_class) && d.device_class != 0)
    {
        return Err("Unsupported or mixed USB class. Use manual evidence.".into());
    }
    let mut candidates = s
        .usb_instances
        .iter()
        .filter(|i| (i.vendor, i.product) == (vid, pid));
    let one = candidates.next().ok_or("Device missing.")?;
    if candidates.next().is_some() {
        return Err("Disconnect duplicate devices and repeat the scan.".into());
    }
    Ok((s.revision, one.clone()))
}

/// Status uses the enrolled SID and exact Windows USB instance. No capture occurs.
#[cfg(windows)]
pub fn laser_discovery(
    ctx: &ServiceContext,
    vid: u16,
    pid: u16,
    enable: bool,
    update: bool,
) -> Result<&'static str, String> {
    use std::os::windows::fs::OpenOptionsExt;
    let target = selected(ctx, vid, pid)?;
    if ACTIVE.swap(true, Ordering::AcqRel) {
        return Err("A USB operation is already running.".into());
    }
    let _lease = Lease;
    let app = std::env::current_exe().map_err(|_| "Missing desktop application.")?;
    let setup = app.with_file_name("BeamBench-Discovery-Setup.exe");
    if !setup.is_file() {
        return Ok("missing");
    }
    // Hold a read-only share through validation and exit. Caller paths and options
    // are never accepted from the webview.
    let _lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&setup)
        .map_err(|_| "Close any other setup window and retry.")?;
    let valid = command(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        .env("BB_DISCOVERY_SETUP", &setup)
        .env("BB_DISCOVERY_DESKTOP", &app)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"
        $ErrorActionPreference='Stop'
        $a=Get-AuthenticodeSignature -LiteralPath $env:BB_DISCOVERY_DESKTOP
        $s=Get-AuthenticodeSignature -LiteralPath $env:BB_DISCOVERY_SETUP
        if($a.Status -ne 'Valid' -or $s.Status -ne 'Valid' -or
           $a.SignerCertificate.Subject -cne $s.SignerCertificate.Subject){exit 1}
        exit 0"#,
        ])
        .status()
        .is_ok_and(|s| s.success());
    if !valid {
        return Ok("unsigned");
    }
    if selected(ctx, vid, pid)? != target {
        return Err("Selection changed. Scan again.".into());
    }
    let code = command(setup.to_str().ok_or("Invalid application folder.")?)
        .arg(if enable && update {
            "update"
        } else if enable {
            "enable"
        } else {
            "probe"
        })
        .arg(format!("{vid:04X}:{pid:04X}"))
        .status()
        .map_err(|_| "Discovery setup could not start.")?
        .code();
    Ok(match code {
        Some(0) => "ready",
        Some(10) => "driver",
        Some(11) => "version",
        Some(12) => "service",
        Some(13) => "previous",
        Some(14) => "different",
        Some(15) => "restart",
        Some(16) => "cancelled",
        Some(17) => "manager",
        Some(18) => "driverFailed",
        Some(19) => "update",
        _ => "failed",
    })
}

#[cfg(not(windows))]
fn command(path: &str) -> Command {
    Command::new(path)
}

#[cfg(windows)]
fn command(path: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(path);
    cmd.creation_flags(0x08000000);
    // PowerShell 7 parents can export incompatible security and PnP modules.
    if path.eq_ignore_ascii_case(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe") {
        cmd.env(
            "PSModulePath",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\Modules",
        );
    }
    cmd
}

fn listing(path: &str, args: &[&str]) -> Result<String, String> {
    let out = command(path)
        .args(args)
        .output()
        .map_err(|_| "Windows USBPcap is unavailable. Import a recording or continue manually.")?;
    if !out.status.success() {
        return Err("Cannot establish a unique USB mapping. Use manual evidence.".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn verify_selection<T: PartialEq>(
    expected: &T,
    mut current: impl Iterator<Item = T>,
) -> Result<(), String> {
    if current.next().as_ref() != Some(expected) || current.next().is_some() {
        return Err("Device changed. Scan again.".into());
    }
    Ok(())
}

fn resolve(expected: &UsbInstance) -> Result<(u16, u16), String> {
    let devices = nusb::list_devices()
        .wait()
        .map_err(|_| "USB enumeration failed")?;
    let current = devices
        .filter(|i| i.vendor_id() == expected.vendor && i.product_id() == expected.product)
        .map(|i| UsbInstance::from_info(&i));
    verify_selection(expected, current)?;
    let script = format!(
        r#"$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.Encoding]::UTF8
$all=@(Get-PnpDevice -PresentOnly)
$g=@($all | Where-Object InstanceId -like 'USB\VID_{:04X}&PID_{:04X}\*')
if($g.Count -ne 1 -or $g[0].Status -ne 'OK'){{exit 1}}
$name=$g[0].FriendlyName
if(!$name){{exit 1}}
$ids=(Get-PnpDeviceProperty -InstanceId $g[0].InstanceId -KeyName DEVPKEY_Device_CompatibleIds).Data
if(!($ids -match '^USB\\Class_(02|07|0A|FF)(&|$)')){{exit 1}}
$name"#,
        expected.vendor, expected.product
    );
    let name = listing(
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", &script],
    )?;
    capture_target(&name, |args| listing(CAP, args))
}

fn capture_target(
    name: &str,
    mut list: impl FnMut(&[&str]) -> Result<String, String>,
) -> Result<(u16, u16), String> {
    if name.is_empty() || name.contains(['{', '}', '\n', '\r', '�']) {
        return Err("Device name unavailable.".into());
    }
    let hubs = list(&["--extcap-interfaces"])?;
    let mut matches = vec![];
    for line in hubs.lines() {
        let Some((value, _)) = line
            .strip_prefix(r"interface {value=\\.\USBPcap")
            .and_then(|s| s.split_once('}'))
        else {
            continue;
        };
        let Ok(bus) = value.parse::<u16>() else {
            continue;
        };
        let iface = format!(r"\\.\USBPcap{bus}");
        let config = list(&["--extcap-interface", &iface, "--extcap-config"])?;
        for row in config.lines() {
            let Some((val, _)) = row
                .strip_prefix("value {arg=99}{value=")
                .and_then(|s| s.split_once('}'))
            else {
                continue;
            };
            if let Ok(addr @ 1..=127) = val.parse::<u16>()
                && row.contains(&format!("{{display=[{addr}] {name}}}{{enabled=true}}"))
            {
                matches.push((bus, addr));
            }
        }
    }
    match matches.as_slice() {
        [one] => Ok(*one),
        _ => Err("No unique USBPcap target. Import a recording instead.".into()),
    }
}

fn collect(
    bus: u16,
    addr: u16,
    seconds: u64,
    mut progress: impl FnMut(usize, usize, usize),
) -> Result<Vec<u8>, String> {
    let mut child = command(CAP)
        .args([
            "-d",
            &format!(r"\\.\USBPcap{bus}"),
            "--devices",
            &addr.to_string(),
            "-o",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "USBPcap failed to start.")?;
    let mut pipe = child.stdout.take().expect("piped output");
    let (tx, rx) = mpsc::sync_channel(8);
    thread::spawn(move || {
        let mut buf = [0; 16384];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut data = Vec::new();
    let mut pos = 24usize;
    let (mut sent, mut received) = (0usize, 0usize);
    let mut reported = None;
    // Allow time to review Windows elevation. The capture clock starts with data.
    let mut until = Instant::now() + Duration::from_secs(180);
    let result = 'capture: loop {
        let now = Instant::now();
        if now >= until || FINISH.load(Ordering::Acquire) {
            break Ok(());
        }
        match rx.recv_timeout((until - now).min(Duration::from_millis(200))) {
            Ok(chunk) => {
                if data.len() <= 24 && data.len() + chunk.len() > 24 {
                    until = Instant::now() + Duration::from_secs(seconds);
                }
                let room = LIMIT - data.len();
                data.extend(chunk.into_iter().take(room));
                while data.len() >= pos + 16 {
                    let size =
                        u32::from_le_bytes(data[pos + 8..pos + 12].try_into().unwrap()) as usize;
                    let begin = pos + 16;
                    if !(27..=LIMIT).contains(&size) {
                        break 'capture Err("Invalid USB capture record length.");
                    }
                    if begin + size > data.len() {
                        break;
                    }
                    let p = &data[begin..begin + size];
                    let header = u16::from_le_bytes([p[0], p[1]]) as usize;
                    if matches!(p[22], 1..=3) && header < size {
                        if p[21] & 128 == 0 {
                            sent += 1;
                        } else {
                            received += 1;
                        }
                    }
                    pos = begin + size;
                    if sent + received >= 8192 {
                        break;
                    }
                }
                if data.len() == LIMIT || sent + received >= 8192 {
                    break Ok(());
                }
                if reported.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(450)) {
                    progress(sent, received, data.len());
                    reported = Some(Instant::now());
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break Err("USBPcap ended early. Check access and try again."),
        }
    };
    drop(rx);
    drop(child.stdin.take());
    let _ = child.kill();
    let _ = child.wait();
    result?;
    finish_live_capture(data, pos)
}

fn finish_live_capture(mut data: Vec<u8>, pos: usize) -> Result<Vec<u8>, String> {
    // Stop, timeout and the byte cap can all split the final pipe read.
    // Only live capture may discard a partial tail. Imports stay strict.
    data.truncate(pos);
    if data.len() <= 24 {
        return Err("No USB traffic arrived. Check Windows approval and the connection.".into());
    }
    Ok(data)
}

#[cfg(test)]
fn decode(raw: &[u8], bus: u16, addr: u16, full: bool) -> Result<Value, String> {
    parse_usb(raw, bus, addr, full, false)
}
fn parse_usb(raw: &[u8], bus: u16, addr: u16, full: bool, unknown: bool) -> Result<Value, String> {
    let invalid = "Incomplete or mixed USB capture. No sample attached.";
    if raw.len() < 24 || raw[..4] != [212, 195, 178, 161] || raw[20..24] != 249u32.to_le_bytes() {
        return Err(invalid.into());
    }
    let mut rest = &raw[24..];
    let mut start = None;
    let mut elapsed = 0;
    let mut rows = Vec::new();
    let mut frames = Vec::new();
    let mut previous: Option<&[u8]> = None;
    let mut states = std::collections::BTreeMap::new();
    let mut observed_shapes = std::collections::BTreeMap::new();
    let mut classic = beambench_galvo::bsl::classic::Replay::default();
    let mut count = 0;
    let mut total = 0;
    let mut inbound = 0;
    let mut data_out = 0;
    let mut data_in = 0;
    let mut seen = HashSet::new();
    while !rest.is_empty() {
        if rest.len() < 16 {
            return Err(invalid.into());
        }
        let word = |i| u32::from_le_bytes(rest[i..i + 4].try_into().unwrap());
        let size = word(8) as usize;
        let stamp = word(0) as u64 * 1_000_000 + word(4) as u64;
        if size < 27 || size != word(12) as usize || size > rest.len() - 16 {
            return Err(invalid.into());
        }
        let p = &rest[16..16 + size];
        rest = &rest[16 + size..];
        let short = |i| u16::from_le_bytes([p[i], p[i + 1]]);
        let h = short(0) as usize;
        if h < 27
            || h > size
            || short(17) != bus
            || short(19) != addr
            || u32::from_le_bytes(p[23..27].try_into().unwrap()) as usize != size - h
        {
            return Err(invalid.into());
        }
        // Accept interrupt and bulk data, and vendor-specific control setup
        // requests. Standard USB setup can expose device identifiers.
        let control = p[22] == 2;
        if control && (h < 28 || p[27] != 0 || size - h < 8 || p[h] & 0x60 != 0x40) {
            continue;
        }
        if !matches!(p[22], 1..=3) || size == h {
            continue;
        }
        let ep = if control { 0 } else { p[21] };
        if p[10..14] != [0; 4] || p[16] != ep >> 7 || (!control && ep & 0x0f == 0) || ep & 0x70 != 0
        {
            return Err(invalid.into());
        }
        let ms = stamp
            .checked_sub(*start.get_or_insert(stamp))
            .ok_or(invalid)?
            / 1000;
        if ms < elapsed {
            return Err(invalid.into());
        }
        elapsed = ms;
        count += 1;
        total += size - h;
        inbound += usize::from(ep >> 7);
        if ep == 0x02 {
            data_out += 1;
        } else if ep == 0x84 {
            data_in += 1;
        }
        if full {
            use std::fmt::Write;
            if !unknown {
                classic.observe(stamp, ep, &p[h..]);
            }
            if !unknown
                && ep == 0x88
                && let Some(request) = previous.take()
            {
                if let Some(state) = beambench_galvo::bsl::native::recorded_status(request, &p[h..])
                {
                    *states.entry(state).or_insert(0usize) += 1;
                } else if let Some(shape) =
                    beambench_galvo::bsl::native::observed_control_shape(Some(request), &p[h..])
                {
                    *observed_shapes.entry(shape).or_insert(0usize) += 1;
                    if shape == "classic_12b_status_0101"
                        && request[2..].iter().all(|&b| b == 0)
                        && let Some(pattern) =
                            beambench_galvo::bsl::native::short_status_shape(&p[h..])
                    {
                        *observed_shapes.entry(pattern).or_insert(0usize) += 1;
                    }
                }
            }
            previous = (ep == 6).then_some(&p[h..]);
            if frames.len() >= 8192 {
                return Err("Too many transfers. Try a shorter recording.".into());
            }
            let mut hex = String::with_capacity((size - h) * 2);
            for b in &p[h..] {
                write!(hex, "{b:02x}").unwrap();
            }
            frames.push(json!({"us": stamp-start.unwrap(), "endpoint":ep,
                "direction": if ep & 128 == 0 {"out"} else {"in"}, "hex":hex}));
        }
        if rows.len() < 16 && (rows.len() < 6 || seen.insert((ep, size - h))) {
            let preview = p[h..size.min(h + 32)]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            rows.push(json!({"ms":ms,"endpoint":ep,"length":size-h,"preview":preview}));
        }
    }
    if count == 0 {
        return Err("No supported USB data observed. Use the manual or import option.".into());
    }
    let mut result = json!({
        "count": count,
        "inbound": inbound,
        "bytes": total,
        "elapsed": elapsed,
        "dataOut": data_out,
        "dataIn": data_in,
        "samples": rows
    });
    if full {
        result["localOriginUs"] = json!(start);
        result["frames"] = Value::Array(frames);
        if !states.is_empty() {
            let accepted: usize = states
                .iter()
                .filter(|(state, _)| !matches!(**state, "unrecognized" | "unknown"))
                .map(|(_, count)| *count)
                .sum();
            result["offlineCheck"] = json!({"reader":"bsl","accepted":accepted,"states":states,"version":beambench_buildinfo::APP_VERSION});
        }
        let report = classic.finish();
        if observed_shapes.contains_key("classic_12b_status_0101")
            || observed_shapes.contains_key("classic_12b_version_0110")
            || report.observations.contains_key("list_receipts_paired")
            || report.observations.contains_key("stop_unpaired_reply")
            || report.observations.contains_key("framed_request_refused")
            || report.stop == beambench_galvo::bsl::classic::StopState::Unconfirmed
        {
            observed_shapes.extend(report.observations);
            if let Some(&count) = observed_shapes.get("stop_requests") {
                observed_shapes.insert("stop_unconfirmed", count);
            }
        }
        if !observed_shapes.is_empty() {
            // Traffic shapes observed on the wire; never implies verified hardware support.
            result["observedShapes"] = json!(observed_shapes);
        }
    }
    Ok(result)
}

/// Explicit local installation check. No fallback, file output or device commands.
#[cfg(windows)]
pub fn verify_capture_service(vendor: u16, product: u16) -> Result<(usize, usize), String> {
    let (devices, instances) = enumerate_usb_devices().map_err(|_| "Cannot list USB devices.")?;
    let valid = |class: u8| matches!(class, 2 | 7 | 10 | 255);
    if !devices.iter().any(|d| {
        d.vendor_id == vendor
            && d.product_id == product
            && d.interfaces.iter().all(|i| valid(i.class))
    }) {
        return Err("Device unavailable.".into());
    }
    let expected = instances
        .iter()
        .find(|d| d.vendor == vendor && d.product == product)
        .ok_or("Device not found.")?;
    let target = resolve(expected)?;
    let raw = capture_client::collect(target.0, target.1, 6, |_, _, _| {})?
        .ok_or("Service is not installed.")?;
    if resolve(expected)? != target {
        return Err("USB mapping changed.".into());
    }
    let data = parse_usb(&raw, target.0, target.1, true, true)?;
    let incoming = data["inbound"].as_u64().ok_or("Bad count")? as usize;
    let count = data["count"].as_u64().ok_or("Bad count")? as usize;
    Ok((count - incoming, incoming))
}

pub fn capture(
    ctx: &ServiceContext,
    vid: u16,
    pid: u16,
    seconds: u64,
    full: bool,
    unknown: bool,
    progress: impl FnMut(usize, usize, usize),
) -> Result<Value, String> {
    if !cfg!(windows) || !((1..=30).contains(&seconds) || (full && seconds == 120)) {
        return Err("Live capture requires Windows and USBPcap.".into());
    }
    if ACTIVE.swap(true, Ordering::AcqRel) {
        return Err("Another USB check is running.".into());
    }
    let _lease = Lease;
    FINISH.store(false, Ordering::Release);
    let target = selected(ctx, vid, pid)?;
    let (bus, addr) = resolve(&target.1)?;
    #[cfg(windows)]
    let mut progress = progress;
    #[cfg(windows)]
    let data = match discovery_bridge::collect(bus, addr, seconds, &mut progress)? {
        Some(data) => data,
        None => collect(bus, addr, seconds, progress)?,
    };
    #[cfg(not(windows))]
    let data = collect(bus, addr, seconds, progress)?;
    if selected(ctx, vid, pid)? != target || resolve(&target.1)? != (bus, addr) {
        return Err("The scan or mapping changed. Recording discarded.".into());
    }
    parse_usb(&data, bus, addr, full, unknown)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        let mut input = vec![0; 24];
        input[..4].copy_from_slice(&[212, 195, 178, 161]);
        input[20] = 249;
        for i in 0..30 {
            let mut p = vec![0; 16 + 27 + 48];
            p[0] = i;
            p[8] = 75;
            p[12] = 75;
            p[16] = 27;
            p[33] = 4;
            p[35] = 7;
            p[37] = 2;
            p[38] = 3;
            p[39] = 48;
            input.extend(p);
        }
        input
    }
    #[test]
    fn live_stop_keeps_complete_records_but_imports_stay_strict() {
        let mut bytes = fixture();
        let end = bytes.len() - 91;
        bytes.pop();
        assert!(decode(&bytes, 4, 7, false).is_err());
        let live = finish_live_capture(bytes, end).unwrap();
        assert_eq!(decode(&live, 4, 7, false).unwrap()["count"], 29);
        assert!(finish_live_capture(fixture(), 24).is_err());
    }

    fn virtual_target(name: &str, entries: &str) -> Result<(u16, u16), String> {
        capture_target(name, |args| match args {
            ["--extcap-interfaces"] => Ok(r"interface {value=\\.\USBPcap4}".into()),
            ["--extcap-interface", r"\\.\USBPcap4", "--extcap-config"] => Ok(entries.into()),
            _ => panic!("Unexpected enumeration request {args:?}"),
        })
    }

    #[test]
    fn resolve_a_generated_listing_and_decode_only_the_selected_device() {
        let entries = "value {arg=99}{value=7}{display=[7] Machine}{enabled=true}\nvalue {arg=99}{value=8}{display=[8] Other}{enabled=true}";
        let (bus, addr) = virtual_target("Machine", entries).unwrap();
        assert_eq!((bus, addr), (4, 7));
        let sample = parse_usb(&fixture(), bus, addr, true, true).unwrap();
        assert_eq!(sample["frames"].as_array().unwrap().len(), 30);
        assert!(sample.get("offlineCheck").is_none());
        let (bus, addr) = virtual_target("Other", entries).unwrap();
        assert!(parse_usb(&fixture(), bus, addr, true, true).is_err());
    }

    #[test]
    fn require_a_stable_unique_device_and_an_enabled_capture_address() {
        let selected = (4, 7);
        verify_selection(&selected, [selected].into_iter()).unwrap();
        for current in [vec![], vec![(4, 8)], vec![selected, (4, 8)]] {
            assert!(verify_selection(&selected, current.into_iter()).is_err());
        }
        let entry = "value {arg=99}{value=7}{display=[7] Machine}{enabled=true}";
        assert!(virtual_target("Machine", &entry.replace("true", "false")).is_err());
        for address in ["0", "128"] {
            assert!(virtual_target("Machine", &entry.replace('7', address)).is_err());
        }
        let duplicate = format!("{entry}\n{}", entry.replace('7', "8"));
        assert!(virtual_target("Machine", &duplicate).is_err());
        for name in ["", "Machine\n", "{Machine}"] {
            assert!(capture_target(name, |_| panic!("Invalid name reached listing")).is_err());
        }
    }

    #[test]
    fn bounded_samples() {
        let sample = decode(&fixture(), 4, 7, false).unwrap();
        assert_eq!(sample["count"], 30);
        assert_eq!(sample["bytes"], 1440);
        assert_eq!(sample["samples"][0]["preview"].as_str().unwrap().len(), 64);
        assert!(sample["samples"].as_array().unwrap().len() <= 16);
    }
    #[test]
    fn full_transfers_are_opt_in_and_preserve_direction_and_tail() {
        let mut data = fixture();
        let base = 24 + 16;
        data[base + 16] = 1;
        data[base + 21] = 130;
        data[base + 74] = 0xab;
        assert!(decode(&data, 4, 7, false).unwrap().get("frames").is_none());
        let result = decode(&data, 4, 7, true).unwrap();
        let frames = result["frames"].as_array().unwrap();
        assert_eq!(frames.len(), 30);
        assert_eq!(frames[0]["direction"], "in");
        assert_eq!(frames[1]["direction"], "out");
        assert_eq!(frames[1]["us"], 1_000_000);
        let hex = frames[0]["hex"].as_str().unwrap();
        assert_eq!(hex.len(), 96);
        assert!(hex.ends_with("ab"));
    }
    #[test]
    fn interrupt_and_vendor_setup_are_retained_but_standard_setup_is_private() {
        let mut data = fixture();
        let base = 40;
        data[base + 22] = 1;
        for index in [1, 2] {
            let h = base + index * 91;
            data[h] = 28;
            data[h + 22] = 2;
            data[h + 23] = 47;
            data[h + 28] = if index == 1 { 0x40 } else { 0 };
        }
        let result = decode(&data, 4, 7, true).unwrap();
        assert_eq!(result["count"], 29);
        assert_eq!(result["frames"][1]["endpoint"], 0);
    }

    #[test]
    fn rejects_foreign_and_cut_packets() {
        let mut data = fixture();
        assert!(decode(&data, 4, 8, false).is_err());
        data.pop();
        assert!(decode(&data, 4, 7, false).is_err());
    }
    #[test]
    fn rejects_bad_header_lengths_and_status() {
        for index in [0, 20, 32, 36, 40, 50, 63] {
            let mut data = fixture();
            data[index] ^= 1;
            assert!(decode(&data, 4, 7, false).is_err());
        }
    }

    #[test]
    fn classic_and_numbered_bsl_traffic_shapes_are_counted_without_claiming_verification() {
        let mut pcap = Vec::new();
        pcap.extend([
            212, 195, 178, 161, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 0, 0,
        ]);
        pcap.extend(249u32.to_le_bytes());
        let push_pkt = |out: &mut Vec<u8>, sec: u32, ep: u8, payload: &[u8]| {
            let len = (27 + payload.len()) as u32;
            out.extend(sec.to_le_bytes());
            out.extend(0u32.to_le_bytes());
            out.extend(len.to_le_bytes());
            out.extend(len.to_le_bytes());
            let mut hdr = [0u8; 27];
            hdr[0..2].copy_from_slice(&27u16.to_le_bytes());
            hdr[16] = ep >> 7;
            hdr[17..19].copy_from_slice(&4u16.to_le_bytes());
            hdr[19..21].copy_from_slice(&7u16.to_le_bytes());
            hdr[21] = ep;
            hdr[22] = 3;
            hdr[23..27].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend(hdr);
            out.extend(payload);
        };
        let mut ga = pcap.clone();
        push_pkt(&mut ga, 1, 6, &[1, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        push_pkt(&mut ga, 1, 0x88, &[1, 16, 5, 18, 8, 13, 0, 0, 0, 0, 0, 0]);
        push_pkt(&mut ga, 1, 2, &[2, 0x43, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        push_pkt(&mut ga, 1, 0x84, &[0, 3, 0, 6, 0, 15, 189, 0, 12, 0, 0, 0]);
        push_pkt(&mut ga, 1, 6, &[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        push_pkt(
            &mut ga,
            1,
            0x88,
            &[1, 1, 14, 0, 0x43, 15, 189, 0, 12, 0, 0, 0],
        );
        let sample = decode(&ga, 4, 7, true).unwrap();
        assert!(sample.get("offlineCheck").is_none());
        for key in [
            "ga60_version_status_match",
            "list_receipts_paired",
            "busy_mark_capacity_189",
        ] {
            assert_eq!(sample["observedShapes"][key], 1);
        }
        assert!(
            parse_usb(&ga, 4, 7, true, true)
                .unwrap()
                .get("observedShapes")
                .is_none()
        );
        // Classic 12-byte status exchange on 0x06 / 0x88
        push_pkt(
            &mut pcap,
            1,
            0x06,
            &[0x01, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        );
        push_pkt(
            &mut pcap,
            2,
            0x88,
            &[0x01, 0x01, 0x26, 0, 0x12, 0x34, 0x5a, 0, 0, 0, 0, 0],
        );
        // Numbered framed status exchange on 0x06 / 0x88
        let mut n_req = [0u8; 20];
        n_req[..10].copy_from_slice(&[0xfe, 0xff, 0, 20, 0x81, 0, 0xaa, 0x05, 0, 0x1c]);
        n_req[19] = 0xaf;
        let mut n_rep = [0u8; 40];
        n_rep[..8].copy_from_slice(&[0xfe, 0xff, 0, 40, 0x81, 1, 0xaa, 0x05]);
        push_pkt(&mut pcap, 3, 0x06, &n_req);
        push_pkt(&mut pcap, 4, 0x88, &n_rep);
        // Data-pipe frames on 0x02 / 0x84
        push_pkt(
            &mut pcap,
            5,
            0x02,
            &[0x02, 0x41, 0, 1, 0x80, 0, 0x80, 0, 0, 0, 0, 0],
        );
        push_pkt(&mut pcap, 6, 0x84, &[0xfe, 0xff, 0, 20, 1, 1, 0xfa, 1]);

        for (index, flags) in [0x4e, 0x66, 0x6e].into_iter().enumerate() {
            let id = 7 + index as u32 * 2;
            push_pkt(&mut pcap, id, 0x06, &[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            push_pkt(
                &mut pcap,
                id + 1,
                0x88,
                &[1, 1, flags, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            );
        }
        let stop = [1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        push_pkt(&mut pcap, 13, 6, &stop);
        push_pkt(&mut pcap, 13, 0x88, &stop);
        assert!(
            parse_usb(&pcap, 4, 7, true, true)
                .unwrap()
                .get("observedShapes")
                .is_none()
        );
        assert!(
            decode(&pcap, 4, 7, false)
                .unwrap()
                .get("observedShapes")
                .is_none()
        );
        let result = decode(&pcap, 4, 7, true).unwrap();
        assert!(result.get("offlineCheck").is_none());
        assert_eq!(result["observedShapes"]["classic_12b_status_0101"], 4);
        assert_eq!(result["observedShapes"]["stop_exact_echo"], 1);
        assert_eq!(result["observedShapes"]["stop_unconfirmed"], 1);
        for flags in ["4e", "66", "6e"] {
            assert_eq!(
                result["observedShapes"][format!("short_12b_m4_pattern_{flags}")],
                1
            );
        }
        assert_eq!(result["observedShapes"]["short_12b_idle_pattern"], 1);
        assert_eq!(result["observedShapes"]["numbered_framed_status"], 1);
        assert_eq!(result["dataOut"], 1);
        assert_eq!(result["dataIn"], 1);
    }
    #[test]
    #[ignore = "requires a selected local USB device and explicit live-test setup"]
    fn fresh_usb() {
        let id = std::env::var("BB_LOCAL_USB").unwrap();
        let out = std::path::PathBuf::from(std::env::var("BB_OUT").unwrap());
        let (devices, instances) = enumerate_usb_devices().unwrap();
        let dev = devices
            .iter()
            .find(|d| format!("{:04x}:{:04x}", d.vendor_id, d.product_id) == id)
            .unwrap();
        std::fs::write(out.join("device.json"), serde_json::to_vec(dev).unwrap()).unwrap();
        let expected = instances
            .iter()
            .find(|d| format!("{:04x}:{:04x}", d.vendor, d.product) == id)
            .unwrap();
        let target = resolve(expected).unwrap();
        if std::env::var_os("BB_LOCAL_RECORD").is_some() {
            let seconds = if std::env::var_os("BB_NORMAL_USE").is_some() {
                120
            } else if std::env::var_os("BB_SESSION").is_some() {
                30
            } else {
                12
            };
            let raw = collect(target.0, target.1, seconds, |_, _, _| {}).unwrap();
            assert_eq!(resolve(expected).unwrap(), target);
            let mut sample = parse_usb(&raw, target.0, target.1, true, true).unwrap();
            if let Ok(folder) = std::env::var("BB_SELECTED") {
                super::super::actions::annotate(&mut sample, std::path::Path::new(&folder));
            }
            sample.as_object_mut().unwrap().remove("localOriginUs");
            assert!(sample.get("offlineCheck").is_none());
            std::fs::write(out.join("live.json"), serde_json::to_vec(&sample).unwrap()).unwrap();
        }
    }
    #[test]
    #[ignore = "requires a selected local USB device and explicit live-test setup"]
    fn local_device() {
        let id = std::env::var("BB_LOCAL_USB").unwrap();
        let info = nusb::list_devices()
            .wait()
            .unwrap()
            .find(|d| format!("{:04x}:{:04x}", d.vendor_id(), d.product_id()) == id)
            .unwrap();
        let expected = UsbInstance::from_info(&info);
        let target = resolve(&expected).unwrap();
        if std::env::var_os("BB_LOCAL_RECORD").is_some() {
            let raw = collect(target.0, target.1, 6, |_, _, _| {}).unwrap();
            assert_eq!(resolve(&expected).unwrap(), target);
            let sample = decode(&raw, target.0, target.1, true).unwrap();
            let frames = sample["frames"].as_array().unwrap();
            assert_eq!(frames.len(), sample["count"].as_u64().unwrap() as usize);
            assert_eq!(
                frames
                    .iter()
                    .map(|f| f["hex"].as_str().unwrap().len() / 2)
                    .sum::<usize>(),
                sample["bytes"].as_u64().unwrap() as usize
            );
            println!(
                "Transfers {} inbound {} bytes {}",
                sample["count"], sample["inbound"], sample["bytes"]
            );
        }
    }
}
