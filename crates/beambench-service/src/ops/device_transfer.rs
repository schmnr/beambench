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

const WAIT: Duration = Duration::from_secs(6);
const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(serde::Deserialize)]
pub struct TransferRequest {
    profile_id: String,
    project_id: String,
    preset: String,
    address: Option<String>,
    reviewed: Option<String>,
    options: planning::SessionJobOptions,
}

#[derive(serde::Serialize)]
pub struct TransferSummary {
    bytes: usize,
    revision: String,
}

/// No arbitrary file or command can be supplied by the frontend.
pub fn send(ctx: &ServiceContext, req: TransferRequest) -> Result<TransferSummary, String> {
    send_with(ctx, req, |transfer| match transfer {
        FileTransfer::Usb(bytes, bed) => topwisdom::stage(bytes, bed).map(|_| ()),
        FileTransfer::Wifi(bytes, address) => Lumos::new(address)?.transfer(bytes),
    })
}

enum FileTransfer<'a> {
    Usb(&'a [u8], [f64; 2]),
    Wifi(&'a [u8], Ipv4Addr),
}

fn send_with(
    ctx: &ServiceContext,
    req: TransferRequest,
    deliver: impl FnOnce(FileTransfer<'_>) -> Result<(), String>,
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
        || ctx.job.try_lock().map_err(|_| "Job busy.")?.is_some()
    {
        return Err("Disconnect the controller and confirm that the laser is idle.".into());
    }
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
        || profile.rotary_enabled
        || profile.enable_laser_offset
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
    let submit = |file: FileTransfer<'_>| {
        let data = match file {
            FileTransfer::Usb(data, _) | FileTransfer::Wifi(data, _) => data,
        };
        let mut digest = sha2::Sha256::new();
        digest.update(
            serde_json::to_vec(&(&req.profile_id, &req.project_id, &req.preset, &req.address))
                .map_err(|e| e.to_string())?,
        );
        digest.update(data);
        let revision = format!("{:x}", digest.finalize());
        if let Some(expected) = &req.reviewed {
            if expected != &revision {
                return Err("File or destination changed. Review again before sending.".to_owned());
            }
            deliver(file)?;
        }
        Ok(TransferSummary {
            bytes: data.len(),
            revision,
        })
    };
    match req.preset.as_str() {
        "monport_reno45_pro" | "monport_reno65_pro"
            if req.address.is_none() && profile.origin == WorkspaceOrigin::TopRight =>
        {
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
            submit(FileTransfer::Usb(
                &data,
                [profile.bed_width_mm, profile.bed_height_mm],
            ))
        }
        "wecreat_lumos_fiber_50w" | "wecreat_lumos_diode_10w" => {
            let address = req
                .address
                .as_deref()
                .and_then(|a| a.parse::<Ipv4Addr>().ok())
                .filter(Ipv4Addr::is_private)
                .ok_or("Use the Lumos private IPv4 address on your trusted local network.")?;
            let mut config = output::build_gcode_config(&project.optimization, &profile);
            if config.lumos_head.is_none() {
                return Err("Unknown Lumos head.".into());
            }
            output::apply_project_gcode_metadata(&mut config, &project);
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
                "\nM5\nG90\nG0X{}Y{}\nM9\nG1S0\nM5\nM6\n",
                width / 2.,
                height / 2.
            )
            .map_err(|e| e.to_string())?;
            if data.len() as u64 > MAX_BYTES {
                return Err("Lumos transfer exceeds 32 MiB.".into());
            }
            submit(FileTransfer::Wifi(&data, address))
        }
        _ => Err("Unsupported controller for this transfer.".into()),
    }
}

struct Lumos {
    address: Ipv4Addr,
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
            http_port: 8080,
            ftp_port: 21,
        })
    }
    fn request(&self, path: &str, body: Option<Value>) -> Result<Value, String> {
        let url = format!("http://{}:{}{path}", self.address, self.http_port);
        let mut request = if path == "/device/info" {
            self.client.get(url)
        } else {
            self.client.post(url)
        };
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
        Ok(message)
    }
    fn idle(&self) -> Result<Value, String> {
        let identity = self.request("/device/info", None)?;
        if identity["dev_type"] != "PL2650"
            || identity["app_version"].as_str().is_none_or(str::is_empty)
        {
            return Err("Unrecognized Lumos identity. No job submitted.".into());
        }
        if self.request("/process/status", None)?["status"] != 4
            || self.request("/error/get_error_status", None)?["status"] != 0
        {
            return Err("Lumos is not idle or reports an error. Check the machine.".into());
        }
        Ok(json!([
            identity["dev_type"],
            identity["app_version"],
            identity["name"],
            identity["sn"],
            identity["mac"],
            identity["id"]
        ]))
    }
    fn transfer(&self, data: &[u8]) -> Result<(), String> {
        let identity = self.idle()?;
        let checksum = Md5::digest(data)
            .iter()
            .fold(String::with_capacity(32), |mut s, b| {
                use std::fmt::Write as _;
                write!(&mut s, "{b:02X}").unwrap();
                s
            });
        store(self.address, self.ftp_port, data)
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
        let ack = self
            .request(
                "/process/fileupload_via_ftp",
                Some(json!({
                    "filepath": "/mnt/SDCARD/data/printing/gcode.gc",
                    "md5": checksum,
                    "action_type": 1
                })),
            )
            .map_err(|_| "Job receipt uncertain. Check the machine before sending again.")?;
        if ack.get("result").map_or(ack["code"] != 0, |v| v != "ok") {
            return Err("Job receipt uncertain. Check the machine before sending again.".into());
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

fn store(ip: Ipv4Addr, port: u16, data: &[u8]) -> Result<(), String> {
    let mut control = BufReader::new(socket(ip, port)?);
    exchange(&mut control, "", &[220])?;
    if exchange(&mut control, "USER mbtc", &[230, 331])?.starts_with("331") {
        exchange(&mut control, "PASS mbtc", &[230])?;
    }
    exchange(&mut control, "TYPE I", &[200])?;
    for dir in ["data", "printing"] {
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
            let size = send_with(&ctx, request(Some(preview.revision)), |file| {
                match file {
                    FileTransfer::Usb(data, bed) => {
                        assert!(!wifi);
                        assert!(bed[0] >= 400.);
                        assert!(data.len() > 100);
                    }
                    FileTransfer::Wifi(data, _) => {
                        assert!(wifi);
                        let text = String::from_utf8_lossy(data);
                        assert!(text.starts_with(";wecreat"));
                        assert_eq!(text.contains("M38F48"), preset.contains("fiber"));
                        assert!(text.ends_with("M5\nM6\n"));
                    }
                }
                Ok(())
            })
            .unwrap_or_else(|e| panic!("{preset}: {e}"));
            assert!(size.bytes > 100);
            assert_eq!(size.bytes, preview.bytes);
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
        let http = listener();
        let ftp = listener();
        let mut device = Lumos::new(Ipv4Addr::LOCALHOST).unwrap();
        device.http_port = http.local_addr().unwrap().port();
        device.ftp_port = ftp.local_addr().unwrap().port();
        let worker = std::thread::spawn(move || device.transfer(b"abc"));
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
                json!({"dev_type":"PL2650","app_version":"1","id":changed && pass==1}),
            );
            reply("POST /process/status ", json!({"status":status}));
            if status != 4 {
                break;
            }
            reply("POST /error/get_error_status ", json!({"status":0}));
            if pass == 1 {
                if !changed {
                    reply("POST /process/fileupload_via_ftp ", ack.clone());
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
                ("MKD printing", "257"),
                ("CWD printing", "250"),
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
