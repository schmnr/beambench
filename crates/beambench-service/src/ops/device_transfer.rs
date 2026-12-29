//! Local, operator-requested transfers for controllers without a streaming session.
use super::{offline_exporters as dsp, output, planning, topwisdom};
use crate::ServiceContext;
use beambench_common::StartFromMode;
use beambench_core::WorkspaceOrigin;
use beambench_grbl::GcodeSpool;
use md5::{Digest, Md5};
use serde_json::{Value, json};
use sha2::Digest as _;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream},
    time::Duration,
};

mod monitor;
pub(crate) use monitor::Monitor;
pub use monitor::{MonitorRequest, MonitorView, monitor_lumos};

const WAIT: Duration = Duration::from_secs(6);
const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(serde::Deserialize)]
pub struct TransferRequest {
    profile_id: String,
    project_id: String,
    preset: String,
    address: Option<String>,
    reviewed: Option<String>,
    #[serde(default)]
    frame: bool,
    options: planning::SessionJobOptions,
}

#[derive(serde::Serialize)]
pub struct TransferSummary {
    bytes: usize,
    revision: String,
    monitor: Option<MonitorView>,
    bounds_mm: [f64; 4],
}

pub(super) fn require_no_monitor(ctx: &ServiceContext) -> crate::error::ServiceResult<()> {
    if ctx
        .lumos_monitor
        .try_lock()
        .map_err(|_| crate::error::ServiceError::conflict("Lumos monitor busy."))?
        .is_some()
    {
        return Err(crate::error::ServiceError::conflict(
            "Check the Lumos and close its Wi-Fi monitor before connecting or transferring another job.",
        ));
    }
    Ok(())
}

/// No arbitrary file or command can be supplied by the frontend.
pub fn send(ctx: &ServiceContext, req: TransferRequest) -> Result<TransferSummary, String> {
    send_with(ctx, req, |transfer| match transfer {
        FileTransfer::Usb(bytes, bed) => topwisdom::stage(bytes, bed).map(|_| None),
        FileTransfer::Wifi(bytes, address, frame, fiber) => {
            let mut active = ctx
                .lumos_monitor
                .try_lock()
                .map_err(|_| "Lumos monitor busy.")?;
            if active.is_some() {
                return Err("Finish monitoring the previous Lumos operation first.".into());
            }
            let device = Lumos::new(address)?;
            if let Err(error) = device.transfer(bytes, frame, |identity| {
                *active = Some(Monitor::new(address, identity, frame, fiber));
            }) {
                if let Some(session) = active.as_mut() {
                    session.receipt_error(error.clone());
                }
                return Err(error);
            }
            let session = active.as_mut().ok_or("Missing Lumos monitor.")?;
            session.confirm();
            Ok(Some(session.view()))
        }
    })
}

enum FileTransfer<'a> {
    Usb(&'a [u8], [f64; 2]),
    Wifi(&'a [u8], Ipv4Addr, bool, bool),
}

fn send_with(
    ctx: &ServiceContext,
    req: TransferRequest,
    deliver: impl FnOnce(FileTransfer<'_>) -> Result<Option<MonitorView>, String>,
) -> Result<TransferSummary, String> {
    let _gate = ctx
        .controller_connection_gate
        .try_lock()
        .map_err(|_| "A controller operation is in progress.")?;
    if ctx
        .session
        .try_lock()
        .map_err(|_| "Controller busy.")?
        .is_some()
        || ctx
            .pending_controller_connection
            .try_lock()
            .map_err(|_| "Controller busy.")?
            .is_some()
        || ctx.job.try_lock().map_err(|_| "Job busy.")?.is_some()
    {
        return Err("Disconnect the controller and confirm that the laser is idle.".into());
    }
    require_no_monitor(ctx)?;
    let (plan, project, profile) = planning::prepare_job_snapshot(ctx, &req.options)?;
    if profile.id.to_string() != req.profile_id
        || plan.project_id.to_string() != req.project_id
        || profile.preset_id.as_deref() != Some(req.preset.as_str())
    {
        return Err("Selected machine or document changed. Review the job again.".into());
    }
    if project.start_from != StartFromMode::AbsoluteCoords
        || req.options.use_selection_origin
        || req.options.pause_between_layers
        || profile.swap_xy
        || profile.rotary_enabled
        || profile.enable_laser_offset
        || profile.enable_scanning_offset
        || profile.supports_z_moves
        || profile
            .custom_gcode_dialect
            .as_ref()
            .is_some_and(|d| d.enabled)
        || profile.galvo.is_some()
        || !profile.gcode_sources.is_empty()
        || project.workspace.origin != profile.origin
        || project.workspace.bed_width_mm != profile.bed_width_mm
        || project.workspace.bed_height_mm != profile.bed_height_mm
    {
        return Err("Use a matching stock workspace, Absolute Coordinates and a flat job without offsets, Z motion, custom dialects or rotary.".into());
    }
    if !plan.failed_entries.is_empty()
        || plan.segments.is_empty()
        || beambench_streamer::check_tool_layers(&project).is_some()
    {
        return Err("Check layers, selection and job errors before sending.".into());
    }
    output::require_planar_output(&plan, &project.layers, "File transfer")?;
    beambench_planner::validate::validate_job_bounds(
        &plan.segments,
        profile.bed_width_mm,
        profile.bed_height_mm,
    )
    .map_err(|e| e.to_string())?;
    if let Some(check) = beambench_streamer::check_raster_motion_bounds(&plan, &profile)
        && !check.passed
    {
        return Err(check.message);
    }
    let stock = super::profiles::profile_presets()
        .into_iter()
        .find(|p| p.id == req.preset)
        .ok_or("Missing machine preset.")?;
    if profile.firmware_type != stock.firmware_type
        || profile.bed_width_mm != stock.bed_width_mm
        || profile.bed_height_mm != stock.bed_height_mm
        || profile.origin != stock.origin
        || profile.job_header_gcode != stock.job_header_gcode
        || profile.job_footer_gcode != stock.job_footer_gcode
        || profile.air_assist_on_gcode != stock.air_assist_on_gcode
        || profile.air_assist_off_gcode != stock.air_assist_off_gcode
        || profile.s_value_max != stock.s_value_max
    {
        return Err("Restore stock preset dimensions, origin, power scale, controller and job commands before sending.".into());
    }
    // The first call only compiles. Confirming cannot change the destination,
    // power or geometry the operator was asked to review.
    let b = beambench_planner::calculate_work_bounds(&plan.segments);
    let bounds_mm = [b.min.x, b.min.y, b.max.x, b.max.y];
    if !bounds_mm.iter().all(|v| v.is_finite())
        || b.min.x > b.max.x
        || b.min.y > b.max.y
        || b.min.x < 0.
        || b.min.y < 0.
        || b.max.x > profile.bed_width_mm
        || b.max.y > profile.bed_height_mm
    {
        return Err("Job bounds outside the selected work area.".into());
    }
    let submit = |file: FileTransfer<'_>, bounds_mm| {
        let data = match file {
            FileTransfer::Usb(data, _) | FileTransfer::Wifi(data, ..) => data,
        };
        let mut digest = sha2::Sha256::new();
        digest.update(
            serde_json::to_vec(&(
                &req.profile_id,
                &req.project_id,
                &req.preset,
                &req.address,
                req.frame,
            ))
            .map_err(|e| e.to_string())?,
        );
        digest.update(data);
        let revision = format!("{:x}", digest.finalize());
        let monitor = if let Some(expected) = &req.reviewed {
            if expected != &revision {
                return Err("File or destination changed. Review again before sending.".to_owned());
            }
            deliver(file)?
        } else {
            None
        };
        Ok(TransferSummary {
            bytes: data.len(),
            revision,
            monitor,
            bounds_mm,
        })
    };
    match req.preset.as_str() {
        "monport_reno45_pro" | "monport_reno65_pro"
            if req.address.is_none() && profile.origin == WorkspaceOrigin::TopRight =>
        {
            if req.frame {
                return Err("USB frame unavailable.".into());
            }
            if profile.max_speed_mm_min != stock.max_speed_mm_min
                || profile.max_power_percent != stock.max_power_percent
            {
                return Err(
                    "Restore the TopWisdom preset speed and power limits before sending.".into(),
                );
            }
            let (parts, warnings) = dsp::extract_offline_parts(
                &plan,
                &profile,
                dsp::OfflineMachineFileFormat::TopwisdomOut,
                &dsp::OfflineExportMetadata::from_project(&project),
            )?;
            if warnings != [dsp::OfflineMachineFileFormat::TopwisdomOut.export_warning()] {
                return Err(warnings.join(" "));
            }
            let data = dsp::encode_topwisdom(&parts, &profile, true)?;
            if data.len() as u64 > MAX_BYTES {
                return Err("TopWisdom transfer exceeds 32 MiB.".into());
            }
            let bed = [profile.bed_width_mm, profile.bed_height_mm];
            let placement = dsp::topwisdom_usb_bounds(&data, bed)?;
            submit(FileTransfer::Usb(&data, bed), placement)
        }
        "wecreat_lumos_fiber_50w" | "wecreat_lumos_diode_10w" => {
            let address = req
                .address
                .as_deref()
                .and_then(|a| a.parse::<Ipv4Addr>().ok())
                .filter(Ipv4Addr::is_private)
                .ok_or("Use the Lumos private IPv4 address on your trusted local network.")?;
            let mut config = output::build_gcode_config(&project.optimization, &profile);
            if profile.bed_width_mm != 116.
                || profile.bed_height_mm != 116.
                || profile.origin != WorkspaceOrigin::TopLeft
                || config.lumos_head.is_none()
            {
                return Err("Unknown Lumos head.".into());
            }
            let fiber = req.preset == "wecreat_lumos_fiber_50w";
            if profile.use_constant_power != stock.use_constant_power
                || profile.max_speed_mm_min > stock.max_speed_mm_min
            {
                return Err(
                    "Restore the Lumos preset power mode and speed limit before sending.".into(),
                );
            }
            if req.frame {
                if !fiber {
                    return Err("Wi-Fi framing requires the 50 W fiber head.".into());
                }
                let frame = fiber_frame(&plan)?;
                return submit(FileTransfer::Wifi(&frame, address, true, true), bounds_mm);
            }
            output::apply_project_gcode_metadata(&mut config, &project);
            // Explicit rapid feed and inline power avoid inheriting modal values
            // from a previous file. Keep travel at the slower outline rate.
            config.gcode_prefix = format!("G0F15000\n{}", config.gcode_prefix);
            config.emit_s_every_g1 = true;
            config.use_g0_for_overscan = false;
            let mut spool =
                GcodeSpool::generate_for_file(&plan, &config).map_err(|e| e.to_string())?;
            if spool.bytes() > MAX_BYTES {
                return Err("Lumos transfer exceeds 32 MiB.".into());
            }
            let (width, height) = (profile.bed_width_mm, profile.bed_height_mm);
            let mut data =
                format!(";wecreat 3.0.8\n;canvas border: 0 0 {width} {height}\n").into_bytes();
            spool.copy_to(&mut data).map_err(|e| e.to_string())?;
            write!(
                data,
                "\nM5\nG90\nG0X{}Y{}S0F15000\nM9\nG1S0\nM5\nG90\nM6\n",
                width / 2.,
                height / 2.
            )
            .map_err(|e| e.to_string())?;
            if data.len() as u64 > MAX_BYTES {
                return Err("Lumos transfer exceeds 32 MiB.".into());
            }
            validate_lumos_job(&data, fiber)?;
            submit(FileTransfer::Wifi(&data, address, false, fiber), bounds_mm)
        }
        _ => Err("Unsupported controller for this transfer.".into()),
    }
}

// Check the actual spool before review and again before delivery. The
// controller identifies the chassis but cannot confirm the installed source.
fn validate_lumos_job(data: &[u8], fiber: bool) -> Result<(), String> {
    const INVALID: &str =
        "Lumos file does not match the selected head. Restore the preset and review the job.";
    let text = std::str::from_utf8(data).map_err(|_| INVALID)?;
    let header = if fiber {
        super::profiles::WECREAT_LUMOS_FIBER_HEADER
    } else {
        super::profiles::WECREAT_LUMOS_DIODE_HEADER
    };
    let Some((before, after)) = text.split_once(header) else {
        return Err(INVALID.into());
    };
    if !before.ends_with('\n') || !after.starts_with('\n') || !after.ends_with("M5\nG90\nM6\n") {
        return Err(INVALID.into());
    }
    // Scan every M word, including compact and numbered blocks. Only the
    // stock header selects a head. Fiber jobs can repeat the frequency.
    for (section, setup) in [(before, true), (after, false)] {
        for line in section.lines() {
            let code = line.split(';').next().unwrap_or_default().trim();
            for word in code.split(['m', 'M']).skip(1) {
                let word = word.trim_start();
                let digits = word.bytes().take_while(u8::is_ascii_digit).count();
                match word[..digits].trim_start_matches('0') {
                    "18" | "59" => return Err(INVALID.into()),
                    "3" | "4" if setup => return Err(INVALID.into()),
                    "38" if setup || !fiber || code != "M38F48" => return Err(INVALID.into()),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

// Planner coordinates already include the machine origin. This file goes only
// to the pointer preview endpoint, never to the job queue.
fn fiber_frame(plan: &beambench_planner::ExecutionPlan) -> Result<Vec<u8>, String> {
    let bounds = beambench_planner::calculate_work_bounds(&plan.segments);
    let (x, y, right, bottom) = (bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y);
    if ![x, y, right, bottom]
        .iter()
        .all(|n| (0.0..=116.).contains(n))
        || x > right
        || y > bottom
        || (right - x).max(bottom - y) < 0.001
    {
        return Err("No valid Lumos frame inside the 116 mm field.".into());
    }
    let mut file = b";wecreat 3.0.8\n;canvas border: 0 0 116 116\nM5\nM15S0\nM107X-58Y-58\nM19S1\nM18S0\nM11S0.2\nG90\n#headed\n".to_vec();
    for (i, (px, py)) in [(x, y), (right, y), (right, bottom), (x, bottom), (x, y)]
        .into_iter()
        .enumerate()
    {
        let motion = if i == 0 { "G0" } else { "G1" };
        writeln!(file, "{motion}X{px:.3}Y{py:.3}S0F15000").map_err(|e| e.to_string())?;
    }
    Ok(file)
}

fn body_is_command(path: &str) -> bool {
    !matches!(
        path,
        "/device/info" | "/process/status" | "/error/get_error_status"
    )
}

fn identified(identity: &Value) -> bool {
    ["sn", "mac", "id"].iter().any(|key| {
        let v = &identity[*key];
        v.as_u64().is_some_and(|n| n > 0)
            || v.as_str().is_some_and(|s| {
                !matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "" | "0" | "unknown" | "null" | "00:00:00:00:00:00"
                )
            })
    })
}

struct Lumos {
    address: Ipv4Addr,
    monitoring: bool,
    http_port: u16,
    ftp_port: u16,
    client: reqwest::blocking::Client,
}
impl Lumos {
    fn new(address: Ipv4Addr) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(WAIT)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            address,
            client,
            monitoring: false,
            http_port: 8080,
            ftp_port: 21,
        })
    }
    fn request(&self, path: &str, body: Option<Value>) -> Result<Value, String> {
        let url = format!("http://{}:{}{path}", self.address, self.http_port);
        let mut request = if matches!(path, "/device/info" | "/lumos/dev/framing_preview_stop") {
            self.client.get(url)
        } else {
            self.client.post(url)
        };
        if self.monitoring {
            // Bound an outstanding write ahead of Stop on the local network.
            let ms = if matches!(
                path,
                "/process/control?action=0" | "/process/control?action=3"
            ) {
                500
            } else {
                1500
            };
            request = request.timeout(Duration::from_millis(ms));
        }
        if let Some(body) = body {
            request = request
                .header("Content-Type", "application/json")
                .body(body.to_string());
        }
        let response = request.send().map_err(|_| "No response from the Lumos.")?;
        if response.status().as_u16() != 200 {
            return Err("Lumos request refused.".into());
        }
        let mut data = vec![];
        response
            .take(16385)
            .read_to_end(&mut data)
            .map_err(|_| "Incomplete Lumos response.")?;
        if data.len() > 16384 {
            return Err("Oversized Lumos response.".into());
        }
        let message: Value =
            serde_json::from_slice(&data).map_err(|_| "Invalid Lumos response.")?;
        if let Some(code) = message.get("code")
            && code.as_i64() != Some(0)
        {
            return Err("Lumos reported an error.".into());
        }
        if body_is_command(path) && message.get("result").is_some_and(|r| r != "ok") {
            return Err("Lumos receipt uncertain. Check the laser.".into());
        }
        Ok(message)
    }
    fn identity(&self) -> Result<Value, String> {
        let identity = self.request("/device/info", None)?;
        if identity["dev_type"] != "PL2650"
            || identity["app_version"].as_str().is_none_or(str::is_empty)
        {
            return Err("Unrecognized Lumos identity. No job submitted.".into());
        }
        Ok(
            json!({"dev_type":identity["dev_type"],"app_version":identity["app_version"],
                  "name":identity["name"],"sn":identity["sn"],"mac":identity["mac"],"id":identity["id"]}),
        )
    }
    fn idle(&self) -> Result<Value, String> {
        let identity = self.identity()?;
        if self.request("/process/status", None)?["status"] != 4
            || self.request("/error/get_error_status", None)?["status"] != 0
        {
            return Err("Lumos is not idle or reports an error. Check the machine.".into());
        }
        Ok(identity)
    }
    fn transfer(&self, data: &[u8], frame: bool, track: impl FnOnce(Value)) -> Result<(), String> {
        let identity = self.idle()?;
        if frame && !identified(&identity) {
            return Err(
                "Lumos framing requires a stable hardware ID. Confirm the device at the laser."
                    .into(),
            );
        }
        let checksum = Md5::digest(data)
            .iter()
            .fold(String::with_capacity(32), |mut s, b| {
                use std::fmt::Write as _;
                write!(&mut s, "{b:02X}").unwrap();
                s
            });
        store(self.address, self.ftp_port, data, frame, || {
            track(identity.clone())
        })
        .map_err(|err| format!("{err} The pending file may be incomplete. Do not start it."))?;
        if self
            .idle()
            .map_err(|e| format!("{e} Pending file replaced. Do not start it."))?
            != identity
        {
            return Err(
                "Lumos identity changed during upload. Do not start the pending file.".into(),
            );
        }
        let (route, body) = if frame {
            (
                "/lumos/dev/framing_preview_start",
                json!({"framing_file":"/mnt/SDCARD/data/framing/gcode.gc","md5":checksum}),
            )
        } else {
            (
                "/process/fileupload_via_ftp",
                json!({"filepath":"/mnt/SDCARD/data/printing/gcode.gc","md5":checksum,"action_type":1}),
            )
        };
        let ack = self.request(route, Some(body))
            .map_err(|_| "Receipt uncertain. Check the machine immediately. Use its physical stop if moving.")?;
        if ack["result"] != "ok" && ack["code"] != 0 {
            return Err("Receipt uncertain. Check the machine immediately. Use its physical stop if moving.".into());
        }
        Ok(())
    }
}

fn socket(ip: Ipv4Addr, port: u16) -> Result<TcpStream, String> {
    let socket = TcpStream::connect_timeout(&SocketAddr::from((ip, port)), WAIT)
        .map_err(|_| "Cannot open Lumos file connection.")?;
    socket
        .set_read_timeout(Some(WAIT))
        .map_err(|e| e.to_string())?;
    socket
        .set_write_timeout(Some(WAIT))
        .map_err(|e| e.to_string())?;
    Ok(socket)
}

// The passive port belongs to the same controller. Never follow a host
// supplied in a server response or replay a partially written file.
fn exchange(
    control: &mut BufReader<TcpStream>,
    command: &str,
    codes: &[u16],
) -> Result<String, String> {
    if !command.is_empty() {
        write!(control.get_mut(), "{command}\r\n").map_err(|_| "Lumos file command failed.")?;
    }
    let mut first = None;
    for _ in 0..16 {
        let mut line = String::new();
        control
            .by_ref()
            .take(1024)
            .read_line(&mut line)
            .map_err(|_| "Invalid Lumos file response.")?;
        if !line.ends_with('\n') {
            return Err("Incomplete Lumos file response.".into());
        }
        let code = line.get(..3).and_then(|s| s.parse::<u16>().ok());
        if let Some(expected) = first
            && code != Some(expected)
        {
            continue;
        }
        let code = code.ok_or("Invalid file response code.")?;
        if line.as_bytes().get(3) == Some(&b'-') {
            first = Some(code);
            continue;
        }
        if codes.contains(&code) && line.as_bytes().get(3) == Some(&b' ') {
            return Ok(line);
        }
        return Err(format!("Lumos file transfer refused ({code})."));
    }
    Err("Too many lines in Lumos response.".into())
}

fn store(
    ip: Ipv4Addr,
    port: u16,
    data: &[u8],
    frame: bool,
    before_write: impl FnOnce(),
) -> Result<(), String> {
    let mut control = BufReader::new(socket(ip, port)?);
    exchange(&mut control, "", &[220])?;
    if exchange(&mut control, "USER mbtc", &[230, 331])?.starts_with("331") {
        exchange(&mut control, "PASS mbtc", &[230])?;
    }
    exchange(&mut control, "TYPE I", &[200])?;
    for dir in ["data", if frame { "framing" } else { "printing" }] {
        exchange(&mut control, &format!("MKD {dir}"), &[257, 250, 550, 521])?;
        exchange(&mut control, &format!("CWD {dir}"), &[250])?;
    }
    let response = exchange(&mut control, "EPSV", &[229])?;
    let port = response
        .split_once("(|||")
        .and_then(|(_, s)| s.split_once("|)"))
        .and_then(|(p, _)| p.parse::<u16>().ok())
        .filter(|p| *p >= 1024)
        .ok_or("Invalid passive data port.")?;
    let mut stream = socket(ip, port)?;
    // A failed STOR may still truncate or replace the pending file.
    before_write();
    exchange(&mut control, "STOR gcode.gc", &[125, 150])?;
    stream
        .write_all(data)
        .map_err(|_| "Lumos file transfer interrupted.")?;
    stream
        .shutdown(Shutdown::Write)
        .map_err(|_| "Lumos file transfer incomplete.")?;
    control
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    exchange(&mut control, "", &[226, 250])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn transfer_requires_review_and_compiles_stock_project_before_any_io() {
        use beambench_common::geometry::{Bounds, Point2D};
        use beambench_core::{
            AppSettings, Project,
            layer::{Layer, OperationType},
            object::{ObjectData, ProjectObject, ShapeKind},
        };
        for preset in [
            "monport_reno45_pro",
            "monport_reno65_pro",
            "wecreat_lumos_fiber_50w",
            "wecreat_lumos_diode_10w",
        ] {
            let profile = crate::ops::profiles::profile_from_preset_for_test(preset);
            let mut project = Project::new("File transfer");
            project.workspace.bed_width_mm = profile.bed_width_mm;
            project.workspace.bed_height_mm = profile.bed_height_mm;
            project.workspace.origin = profile.origin;
            project.start_from = StartFromMode::AbsoluteCoords;
            let layer = Layer::new("Line", OperationType::Line);
            let id = layer.id;
            project.layers.push(layer);
            project.add_object(ProjectObject::new(
                "Box",
                id,
                Bounds::new(Point2D::new(20., 20.), Point2D::new(60., 50.)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 40.,
                    height: 30.,
                    corner_radius: 0.,
                },
            ));
            let profile_id = profile.id.to_string();
            let project_id = project.metadata.project_id.to_string();
            let wifi = preset.starts_with("wecreat");
            let request = |reviewed| TransferRequest {
                profile_id: profile_id.clone(),
                project_id: project_id.clone(),
                preset: preset.to_owned(),
                address: wifi.then(|| "192.168.2.2".to_owned()),
                reviewed,
                frame: false,
                options: Default::default(),
            };
            let ctx = ServiceContext::with_settings(AppSettings {
                active_profile_id: Some(profile.id),
                machine_profiles: vec![profile],
                ..Default::default()
            });
            *ctx.project.lock().unwrap() = Some(project);
            let preview = send_with(&ctx, request(None), |_| panic!()).unwrap();
            assert!(send_with(&ctx, request(Some("stale".into())), |_| panic!()).is_err());
            let mut stale = request(None);
            stale.project_id.clear();
            assert!(send_with(&ctx, stale, |_| panic!()).is_err());
            if wifi {
                let mut changed = request(Some(preview.revision.clone()));
                changed.address = Some("192.168.2.3".into());
                assert!(send_with(&ctx, changed, |_| panic!()).is_err());
                let mut public = request(None);
                public.address = Some("203.0.113.1".into());
                assert!(send_with(&ctx, public, |_| panic!()).is_err());
            }
            let mut frame = request(None);
            frame.frame = true;
            if preset == "wecreat_lumos_fiber_50w" {
                let check = send_with(&ctx, request(None), |_| panic!()).unwrap();
                let frame_preview = send_with(&ctx, frame, |_| panic!()).unwrap();
                assert_ne!(frame_preview.revision, check.revision);
                let mut frame = request(Some(frame_preview.revision));
                frame.frame = true;
                send_with(&ctx, frame, |file| {
                    let FileTransfer::Wifi(file, _, true, true) = file else {
                        panic!()
                    };
                    let text = std::str::from_utf8(file).unwrap();
                    assert!(!text.contains("M3") && !text.contains("M4"));
                    let moves: Vec<_> = text
                        .lines()
                        .filter(|l| l.starts_with("G0") || l.starts_with("G1"))
                        .collect();
                    assert_eq!(moves.len(), 5);
                    assert!(moves.iter().all(|l| l.ends_with("S0F15000")));
                    assert_eq!(&moves[0][2..], &moves[4][2..]);
                    Ok(None)
                })
                .unwrap();
            } else {
                assert!(send_with(&ctx, frame, |_| panic!()).is_err());
            }
            let size = send_with(&ctx, request(Some(preview.revision)), |file| {
                match file {
                    FileTransfer::Usb(data, bed) => {
                        assert!(!wifi);
                        assert!(bed[0] >= 400.);
                        assert!(data.len() > 100);
                        assert_eq!(preview.bounds_mm, [bed[0] - 60., 20., bed[0] - 20., 50.]);
                        let mut broken = data.to_vec();
                        // Paired high bits can turn data into apparent commands.
                        broken[211 + 5] ^= 0x80;
                        broken[211 + 6] ^= 0x80;
                        assert!(dsp::topwisdom_usb_bounds(&broken, bed).is_err());
                        broken.copy_from_slice(data);
                        // A matching XOR checksum alone cannot validate accessory values.
                        let air = 211 + 3 + 24 + 4 * 4;
                        assert_eq!(broken[air + 1] ^ 0x63, 4);
                        broken[air + 2] ^= 2;
                        broken[air + 3] ^= 2;
                        assert!(dsp::topwisdom_usb_bounds(&broken, bed).is_err());
                        broken.copy_from_slice(data);
                        // Keep the checksum intact while corrupting a move coordinate.
                        let first = 211 + 59;
                        assert_eq!(broken[first] ^ 0x63, 0x80);
                        broken[first + 1] ^= 1;
                        broken[first + 2] ^= 1;
                        assert!(dsp::topwisdom_usb_bounds(&broken, bed).is_err());
                        broken.copy_from_slice(data);

                        broken[72] ^= 1;
                        broken[135] ^= 1;
                        assert!(dsp::topwisdom_usb_bounds(&broken, bed).is_err());
                        broken.copy_from_slice(data);
                        broken[210] ^= 1;
                        assert!(dsp::topwisdom_usb_bounds(&broken, bed).is_err());
                        assert!(dsp::topwisdom_usb_bounds(&data[..200], bed).is_err());
                        assert!(dsp::topwisdom_usb_bounds(data, [100., 100.]).is_err());
                    }
                    FileTransfer::Wifi(data, _, false, fiber) => {
                        assert_eq!(fiber, preset.contains("fiber"));
                        assert!(wifi);
                        let text = String::from_utf8_lossy(data);
                        assert!(text.starts_with(";wecreat"));
                        assert!(validate_lumos_job(data, !fiber).is_err());
                        assert!(validate_lumos_job(&data[..data.len() - 3], fiber).is_err());
                        for line in [
                            "M18S0",
                            "M18S1",
                            "M38F50",
                            "M59A0B0C230",
                            "N10 m018S1",
                            "G90 M18S0",
                            "G0X0 M38F50",
                        ] {
                            let altered =
                                text.replace("G0X58Y58S0", &format!("{line}\nG0X58Y58S0"));
                            assert!(validate_lumos_job(altered.as_bytes(), fiber).is_err());
                        }
                        assert_eq!(text.contains("M38F48"), preset.contains("fiber"));
                        assert!(text.ends_with("M5\nG90\nM6\n"));
                        assert!(text.contains("G0X58Y58S0F15000"));
                        assert!(text.contains("G0F15000"));
                        assert_eq!(text.contains("M18S0"), fiber);
                        assert_eq!(text.contains("M18S1"), !fiber);
                        assert!(text.contains("M1S1"));
                        assert!(text.lines().any(|line| line.starts_with("M3 ")));
                        assert!(
                            text.lines()
                                .any(|line| line.starts_with("G1 ") && line.contains('S'))
                        );
                    }
                    _ => panic!(),
                }
                Ok(None)
            })
            .unwrap_or_else(|e| panic!("{preset}: {e}"));
            assert!(size.bytes > 100);
            assert_eq!(size.bytes, preview.bytes);
            if wifi {
                let layer = Layer::new("Fill", OperationType::Fill);
                let id = layer.id;
                {
                    let mut lock = ctx.project.lock().unwrap();
                    let project = lock.as_mut().unwrap();
                    project.layers.push(layer);
                    project.add_object(ProjectObject::new(
                        "Fill box",
                        id,
                        Bounds::new(Point2D::new(70., 70.), Point2D::new(75., 75.)),
                        ObjectData::Shape {
                            kind: ShapeKind::Rectangle,
                            width: 5.,
                            height: 5.,
                            corner_radius: 0.,
                        },
                    ));
                }
                let mixed = send_with(&ctx, request(None), |_| panic!()).unwrap();
                send_with(&ctx, request(Some(mixed.revision)), |file| {
                    let FileTransfer::Wifi(bytes, _, false, fiber) = file else {
                        panic!()
                    };
                    let gcode = std::str::from_utf8(bytes).unwrap();
                    assert!(gcode.contains("M1S1") && gcode.contains("M1S0"));
                    assert!(gcode.lines().any(|l| l.starts_with("M4 ")));
                    assert_eq!(gcode.contains("M38F48"), fiber);
                    Ok(None)
                })
                .unwrap();
            }
        }
    }

    fn listener() -> TcpListener {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()
    }

    fn mock_transfer(
        status: i32,
        changed: bool,
        final_status: u16,
        ack: Value,
    ) -> Result<(), String> {
        mock_upload(status, changed, final_status, ack, false)
    }

    fn mock_upload(
        status: i32,
        changed: bool,
        final_status: u16,
        ack: Value,
        frame: bool,
    ) -> Result<(), String> {
        let http = listener();
        let ftp = listener();
        let mut device = Lumos::new(Ipv4Addr::LOCALHOST).unwrap();
        device.http_port = http.local_addr().unwrap().port();
        device.ftp_port = ftp.local_addr().unwrap().port();
        let worker = std::thread::spawn(move || device.transfer(b"abc", frame, |_| {}));
        let reply = |route: &str, body: Value| {
            let mut stream = BufReader::new(http.accept().unwrap().0);
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            assert!(line.starts_with(route));
            let mut size = 0;
            loop {
                line.clear();
                assert_ne!(stream.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(len) = line.to_lowercase().strip_prefix("content-length:") {
                    size = len.trim().parse::<usize>().unwrap();
                }
            }
            let mut payload = vec![0; size];
            stream.read_exact(&mut payload).unwrap();
            if route.contains("framing_preview_start") {
                let v: Value = serde_json::from_slice(&payload).unwrap();
                assert_eq!(v["framing_file"], "/mnt/SDCARD/data/framing/gcode.gc");
                assert_eq!(v["md5"], "900150983CD24FB0D6963F7D28E17F72");
                assert!(v.get("action_type").is_none());
            }
            if route.contains("fileupload") {
                let v: Value = serde_json::from_slice(&payload).unwrap();
                assert_eq!(v["md5"], "900150983CD24FB0D6963F7D28E17F72");
                assert_eq!(v["action_type"], 1);
                assert_eq!(v["filepath"], "/mnt/SDCARD/data/printing/gcode.gc");
            }
            write!(
                stream.get_mut(),
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                body.to_string().len(),
                body
            )
            .unwrap();
        };
        for pass in 0..2 {
            reply(
                "GET /device/info ",
                json!({"dev_type":"PL2650","app_version":"1","id":if changed && pass==1 {2} else {1}}),
            );
            reply("POST /process/status ", json!({"status":status}));
            if status != 4 {
                break;
            }
            reply("POST /error/get_error_status ", json!({"status":0}));
            if pass == 1 {
                if !changed {
                    reply(
                        if frame {
                            "POST /lumos/dev/framing_preview_start "
                        } else {
                            "POST /process/fileupload_via_ftp "
                        },
                        ack.clone(),
                    );
                }
                break;
            }
            let mut ctrl = BufReader::new(ftp.accept().unwrap().0);
            let data = listener();
            write!(ctrl.get_mut(), "220 ready\r\n").unwrap();
            for (cmd, response) in [
                ("USER ", "331"),
                ("PASS ", "230"),
                ("TYPE I", "200"),
                ("MKD data", "550"),
                ("CWD data", "250"),
                (if frame { "MKD framing" } else { "MKD printing" }, "257"),
                (if frame { "CWD framing" } else { "CWD printing" }, "250"),
                ("EPSV", "229"),
                ("STOR gcode.gc", "150"),
            ] {
                let mut line = String::new();
                ctrl.read_line(&mut line).unwrap();
                assert!(line.starts_with(cmd));
                write!(
                    ctrl.get_mut(),
                    "{response} (|||{}|)\r\n",
                    data.local_addr().unwrap().port()
                )
                .unwrap();
            }
            let mut file = Vec::new();
            data.accept().unwrap().0.read_to_end(&mut file).unwrap();
            assert_eq!(file, b"abc");
            write!(ctrl.get_mut(), "{final_status} done\r\n").unwrap();
            if final_status != 226 {
                break;
            }
        }
        drop(http);
        drop(ftp);
        worker.join().unwrap()
    }

    #[test]
    fn lumos_requires_idle_complete_file_same_device_and_positive_receipt() {
        assert!(mock_upload(4, false, 226, json!({"result":"ok"}), true).is_ok());
        assert!(mock_transfer(4, false, 226, json!({"code":0})).is_ok());
        assert!(mock_transfer(4, false, 226, json!({"result":"ok"})).is_ok());
        assert!(
            mock_transfer(3, false, 226, json!({}))
                .unwrap_err()
                .contains("idle")
        );
        assert!(
            mock_transfer(4, false, 426, json!({}))
                .unwrap_err()
                .contains("incomplete")
        );
        assert!(
            mock_transfer(4, true, 226, json!({}))
                .unwrap_err()
                .contains("identity")
        );
        assert!(
            mock_transfer(4, false, 226, json!({"code":0,"result":"error"}))
                .unwrap_err()
                .contains("uncertain")
        );
    }
}
