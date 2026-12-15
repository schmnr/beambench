//! Optional local driver evidence. Only the dedicated consented upload includes full transfers.
use beambench_service::{ServiceContext, ops::onboarding};
use serde_json::{Value, json};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    net::{Ipv4Addr, SocketAddrV4},
    process::{Command, Stdio},
    sync::Arc,
};
use tauri::{Emitter, State};
use tauri_plugin_dialog::DialogExt;

const MAX: usize = 2 * 1024 * 1024;
const BAD: &str = "Incomplete, mixed or unsupported capture. No payload attached.";
const DRIVER: &str =
    "Select the laser network adapter. Live network data needs Wireshark and Npcap for Windows.";
const EMPTY: &str =
    "No matching data recorded. Check the target and repeat after recording starts.";

fn dumpcap() -> Command {
    // Use installed tools only. Never resolve an executable in the project directory.
    #[cfg(windows)]
    let tool = std::env::var_os("ProgramFiles")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| r"C:\Program Files".into())
        .join("Wireshark/dumpcap.exe");
    #[cfg(not(windows))]
    let tool = [
        "/Applications/Wireshark.app/Contents/MacOS/dumpcap",
        "/opt/homebrew/bin/dumpcap",
        "/usr/local/bin/dumpcap",
        "/usr/bin/dumpcap",
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).is_file())
    .unwrap_or("/usr/bin/dumpcap");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(tool);
        command.creation_flags(0x08000000);
        command
    }
    #[cfg(not(windows))]
    Command::new(tool)
}
fn adapters() -> Result<Vec<(String, String)>, String> {
    let output = dumpcap().arg("-D").output().map_err(|_| DRIVER)?;
    let mut list = vec![];
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        #[cfg(unix)]
        if let Some((_, rest)) = line.split_once(". ")
            && let Some(id) = rest.split_whitespace().next()
            && id.len() <= 32
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && ["en", "eth", "wl", "usb"]
                .iter()
                .any(|prefix| id.starts_with(prefix))
        {
            list.push((id.to_owned(), rest.to_owned()));
        }
        if let Some((_, rest)) = line.split_once(". ")
            && let Some((id, label)) = rest.split_once(' ')
            && let Some(guid) = id
                .strip_prefix(r"\Device\NPF_{")
                .and_then(|s| s.strip_suffix('}'))
            && guid.len() == 36
            && guid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        {
            list.push((id.to_owned(), label.to_owned()));
        }
    }
    if list.is_empty() {
        return Err(DRIVER.into());
    }
    Ok(list)
}
#[tauri::command]
pub async fn onboarding_adapters() -> Result<Vec<(String, String)>, String> {
    tokio::task::spawn_blocking(adapters)
        .await
        .map_err(|_| DRIVER.to_owned())?
}

/// Ask for local service advertisements only on request. Never contact
/// advertised URLs, scan address ranges or include discovered hosts in reports.
#[tauri::command]
pub async fn onboarding_network_lasers(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<String>, String> {
    onboarding::ensure_no_active_job(&svc).map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(|| {
        use std::net::{UdpSocket,SocketAddr};
        use std::time::{Duration,Instant};
        let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e|e.to_string())?;
        socket.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e|e.to_string())?;
        socket.set_multicast_ttl_v4(1).map_err(|e|e.to_string())?;
        let ssdp = b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: ssdp:all\r\n\r\n";
        let _ = socket.send_to(ssdp,"239.255.255.250:1900");
        for service in ["_http","_printer","_laser","_grbl"] {
            let mut query = vec![0,1,0,0,0,1,0,0,0,0,0,0];
            query.push(service.len() as u8);
            query.extend(service.as_bytes());
            query.extend(b"\x04_tcp\x05local\x00\x00\x0c\x00\x01");
            let _ = socket.send_to(&query,"224.0.0.251:5353");
        }
        let mut addresses = std::collections::BTreeSet::new();
        let until = Instant::now()+Duration::from_millis(1600);
        let mut buf = [0u8;4096];
        while Instant::now()<until && addresses.len()<16 {
            match socket.recv_from(&mut buf) {
                Ok((n, SocketAddr::V4(addr))) if is_laser_reply(addr, &buf[..n]) => {
                    addresses.insert(addr.ip().to_string());
                }
                Err(e) if !matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => return Err(e.to_string()),
                _ => {}
            }
        }
        Ok(addresses.into_iter().collect())
    }).await.map_err(|e| e.to_string())?
}

fn is_laser_reply(addr: SocketAddrV4, bytes: &[u8]) -> bool {
    if !addr.ip().is_private() && !addr.ip().is_link_local() {
        return false;
    }
    // SSDP responders may use an ephemeral port for the unicast reply.
    let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    let ssdp = text.starts_with("http/1.1 200 ") && text.lines().any(|s| s.starts_with("st:"));
    let mdns =
        addr.port() == 5353 && bytes.len() >= 12 && bytes[2] & 0x80 != 0 && bytes[6..8] != [0, 0];
    (ssdp || mdns)
        && ["laser", "grbl", "xtool", "ruida", "galvo", "gweike"]
            .iter()
            .any(|id| text.contains(id))
}

fn capture_filter(peers: &[SocketAddrV4]) -> String {
    let ip = peers[0].ip();
    let ports = |direction: &str| {
        peers
            .iter()
            .map(|p| format!("{direction} port {}", p.port()))
            .collect::<Vec<_>>()
            .join(" or ")
    };
    format!(
        "ip and (tcp or udp) and ((src host {ip} and ({})) or (dst host {ip} and ({})))",
        ports("src"),
        ports("dst")
    )
}

fn target(text: &str) -> Result<SocketAddrV4, String> {
    text.parse::<SocketAddrV4>()
        .ok()
        .filter(|v| {
            (v.ip().is_private() || v.ip().is_link_local())
                && !matches!(v.ip().octets()[3], 0 | 255)
                && v.port() != 0
        })
        .ok_or_else(|| "Enter the laser’s private IPv4 and service port.".into())
}
fn targets(text: &str) -> Result<Vec<SocketAddrV4>, String> {
    let (ip, ports) = text
        .split_once(':')
        .ok_or("Enter a private IPv4 address and port.")?;
    if ports.split(',').count() > 8 {
        return Err("Select up to eight ports.".into());
    }
    ports
        .split(',')
        .map(|port| target(&format!("{ip}:{}", port.trim())))
        .collect()
}

fn packet(data: &[u8], peers: &[SocketAddrV4]) -> Result<Option<Value>, String> {
    let word = |s: &[u8], i: usize| u16::from_be_bytes([s[i], s[i + 1]]);
    if data.len() < 34 {
        return Err(BAD.into());
    }
    let offset = match word(data, 12) {
        0x0800 => 14,
        0x8100 if data.len() >= 38 && word(data, 16) == 0x0800 => 18,
        _ => return Err(BAD.into()),
    };
    let ip = &data[offset..];
    let h = usize::from(ip[0] & 15) * 4;
    let end = usize::from(word(ip, 2));
    if ip[0] >> 4 != 4 || h < 20 || h + 8 > end || end > ip.len() || word(ip, 6) & 0x3fff != 0 {
        return Err(BAD.into());
    }
    let p = &ip[h..end];
    let addr = |i| Ipv4Addr::new(ip[i], ip[i + 1], ip[i + 2], ip[i + 3]);
    let remote = |i, j| peers.contains(&SocketAddrV4::new(addr(i), word(p, j)));
    let inbound = remote(12, 0);
    let outbound = remote(16, 2);
    if inbound == outbound {
        return Err(BAD.into());
    }
    let (header, proto, seq) = match ip[9] {
        6 if p.len() >= 20 && p[12] >> 4 >= 5 => (
            usize::from(p[12] >> 4) * 4,
            "TCP",
            Some(u32::from_be_bytes(p[4..8].try_into().unwrap())),
        ),
        17 if usize::from(word(p, 4)) == p.len() => (8, "UDP", None),
        _ => return Err(BAD.into()),
    };
    let payload = p.get(header..).ok_or(BAD)?;
    if payload.is_empty() {
        return Ok(None);
    }
    let mut hex = String::with_capacity(payload.len() * 2);
    use std::fmt::Write;
    for b in payload {
        write!(hex, "{b:02x}").unwrap();
    }
    Ok(Some(
        json!({"direction":if inbound{"in"}else{"out"},"protocol":proto,"seq":seq,
        "stream":word(p,if inbound{2}else{0}),"servicePort":word(p,if inbound{0}else{2}),"hex":hex}),
    ))
}

fn parse(mut raw: &[u8], peers: &[SocketAddrV4]) -> Result<Value, String> {
    let le = |b: &[u8]| u32::from_le_bytes(b[..4].try_into().unwrap());
    if raw.len() < 24 || le(raw) != 0xa1b2c3d4 || le(&raw[20..]) != 1 {
        return Err(BAD.into());
    }
    raw = &raw[24..];
    let mut frames = Vec::new();
    let mut start = None;
    let mut streams = Vec::new();
    while !raw.is_empty() {
        if raw.len() < 16 || le(&raw[4..]) >= 1_000_000 {
            return Err(BAD.into());
        }
        let stamp = u64::from(le(raw)) * 1_000_000 + u64::from(le(&raw[4..]));
        let len = le(&raw[8..]) as usize;
        if len > raw.len() - 16 || len != le(&raw[12..]) as usize {
            return Err(BAD.into());
        }
        if let Some(mut f) = packet(&raw[16..16 + len], peers)? {
            if frames.len() >= 8192 {
                return Err(BAD.into());
            }
            let key = (
                f["protocol"].clone(),
                f["stream"].clone(),
                f["servicePort"].clone(),
            );
            let index = streams.iter().position(|s| *s == key).unwrap_or_else(|| {
                streams.push(key);
                streams.len() - 1
            });
            f["stream"] = json!(index + 1);
            f["us"] = json!(stamp.checked_sub(*start.get_or_insert(stamp)).ok_or(BAD)?);
            frames.push(f);
        }
        raw = &raw[16 + len..];
    }
    if frames.is_empty() {
        return Err(EMPTY.into());
    }
    Ok(json!(frames))
}

fn network(
    window: &tauri::Window,
    endpoint: &str,
    adapter: &str,
    seconds: u64,
) -> Result<Value, String> {
    let peers = targets(endpoint)?;
    if adapter == "offline" {
        let Some(fp) = window
            .dialog()
            .file()
            .add_filter("Classic Ethernet pcap", &["pcap", "cap"])
            .blocking_pick_file()
        else {
            return Ok(Value::Null);
        };
        let mut buf = Vec::new();
        std::fs::File::open(fp.into_path().map_err(|_| BAD)?)
            .map_err(|_| BAD)?
            .take(MAX as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|_| BAD)?;
        if buf.len() > MAX {
            return Err(BAD.into());
        }
        return parse(&buf, &peers);
    }
    if !adapters()?.iter().any(|(id, _)| id == adapter) {
        return Err(DRIVER.into());
    }
    let filter = capture_filter(&peers);
    let mut child = dumpcap()
        .args([
            "-i",
            adapter,
            "-p",
            "-P",
            "-f",
            &filter,
            "-a",
            &format!("duration:{seconds}"),
            "-w",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|_| DRIVER)?;
    let mut pipe = child.stdout.take().ok_or(DRIVER)?;
    let mut buf = vec![0; 24];
    let result = (|| -> Result<(), String> {
        pipe.read_exact(&mut buf).map_err(|_| DRIVER)?;
        let _ = window.emit("onboarding-recorder-ready", seconds);
        pipe.take(MAX as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|_| BAD)?;
        if buf.len() > MAX {
            return Err("Too much traffic. Try a shorter recording.".into());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|_| DRIVER)?;
    result?;
    if !status.success() {
        return Err(BAD.into());
    }
    parse(&buf, &peers)
}

fn tail(window: &tauri::Window, seconds: u64) -> Result<Value, String> {
    let Some(path) = window
        .dialog()
        .file()
        .add_filter("Single laser hex log", &["log", "csv", "txt"])
        .blocking_pick_file()
    else {
        return Ok(Value::Null);
    };
    let path = path.into_path().map_err(|_| BAD)?;
    if !path.is_file() {
        return Err(BAD.into());
    }
    let mut file = std::fs::File::open(path).map_err(|_| BAD)?;
    file.seek(SeekFrom::End(0)).map_err(|_| BAD)?;
    let _ = window.emit("onboarding-recorder-ready", seconds);
    std::thread::sleep(std::time::Duration::from_secs(seconds));
    let mut data = String::new();
    file.take(MAX as u64 + 1)
        .read_to_string(&mut data)
        .map_err(|_| BAD)?;
    if data.len() > MAX {
        return Err(BAD.into());
    }
    if data.trim().is_empty() {
        return Err(EMPTY.into());
    }
    Ok(Value::String(data))
}

#[tauri::command]
pub async fn onboarding_payload(
    svc: State<'_, Arc<ServiceContext>>,
    window: tauri::Window,
    seconds: u64,
    endpoint: Option<String>,
    adapter: Option<String>,
) -> Result<Value, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.try_lock().map_err(|_| "Recorder busy.")?;
        if !(1..=12).contains(&seconds) {
            return Err(BAD.into());
        }
        onboarding::ensure_no_active_job(&svc).map_err(|e| e.to_string())?;
        match (endpoint, adapter) {
            (Some(ep), Some(id)) => network(&window, &ep, &id, seconds),
            (None, None) => tail(&window, seconds),
            _ => Err(BAD.into()),
        }
    })
    .await
    .map_err(|_| BAD.to_owned())?
}

#[tauri::command]
pub async fn onboarding_settings(
    svc: State<'_, Arc<ServiceContext>>,
    window: tauri::Window,
    suggest: bool,
    unknown: Option<bool>,
) -> Result<Option<Value>, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        let mut picker = window
            .dialog()
            .file()
            .set_title("Choose the laser software or settings folder");
        if let Some(dir) = onboarding::software::suggest() {
            picker = picker.set_directory(dir);
        } else if suggest
            && !unknown.unwrap_or(false)
            && let Ok(found) = beambench_service::ops::bsl_setup::discover_bsl_setup(&svc)
            && let Some(item) = found.parameter_roots.first()
        {
            picker = picker.set_directory(&item.dir);
        }
        let Some(folder) = picker.blocking_pick_folder() else {
            return Ok(None);
        };
        let path = folder.into_path().map_err(|_| "Choose a local folder.")?;
        if unknown.unwrap_or(false) {
            onboarding::configuration::inspect_unknown(&path).map(Some)
        } else {
            onboarding::configuration::inspect(&path).map(Some)
        }
    })
    .await
    .map_err(|_| "Could not read these settings.".to_owned())?
}

#[tauri::command]
pub async fn onboarding_save_payload(window: tauri::Window, trace: Value) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        let data = serde_json::to_vec_pretty(&trace).map_err(|_| BAD)?;
        if data.len() > 24 * 1024 * 1024 || trace["schema"] != "beam-bench-transfers-v1" {
            return Err(BAD.to_owned());
        }
        let Some(fp) = window
            .dialog()
            .file()
            .set_file_name("laser-transfers.json")
            .add_filter("Private laser recording", &["json"])
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = fp.into_path().map_err(|_| BAD)?;
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            return Err("Choose a new .json file.".into());
        }
        let mut file =
            std::fs::File::create_new(path).map_err(|_| "Choose a new writable file name.")?;
        file.write_all(&data)
            .and_then(|_| file.sync_all())
            .map_err(|_| "Could not finish saving the recording.")?;
        Ok(true)
    })
    .await
    .map_err(|_| BAD.to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(incoming: bool, tcp: bool) -> Vec<u8> {
        let mut raw = vec![0; 24];
        raw[..4].copy_from_slice(&0xa1b2c3d4u32.to_le_bytes());
        raw[20] = 1;
        let h = if tcp { 20 } else { 8 };
        let n = 34 + h + 3;
        let mut rec = vec![0u8; 16 + n];
        rec[8] = n as u8;
        rec[12] = n as u8;
        rec[28] = 8;
        let ip = &mut rec[30..];
        ip[0] = 0x45;
        ip[3] = (20 + h + 3) as u8;
        ip[9] = if tcp { 6 } else { 17 };
        let i = if incoming { 12 } else { 16 };
        ip[i..i + 4].copy_from_slice(&[192, 168, 1, 21]);
        ip[if incoming { 21 } else { 23 }] = 99;
        if tcp {
            ip[32] = 0x50;
            ip[27] = 14;
        } else {
            ip[25] = 11;
        }
        ip[20 + h..].copy_from_slice(&[0, 127, 255]);
        raw.extend(rec);
        raw
    }
    #[test]
    fn discovery_needs_a_local_advertisement_but_not_a_fixed_ssdp_port() {
        let local = target("192.168.1.21:49153").unwrap();
        let reply = b"HTTP/1.1 200 OK\r\nST: urn:laser:1\r\n\r\n";
        assert!(is_laser_reply(local, reply));
        assert!(!is_laser_reply(local, b"laser"));
        assert!(!is_laser_reply("8.8.8.8:1900".parse().unwrap(), reply));
        assert!(is_laser_reply(
            target("192.168.1.21:5353").unwrap(),
            b"\0\0\x84\0\0\0\0\x01\0\0\0\0_laser"
        ));
    }

    #[test]
    fn capture_ports_must_belong_to_the_laser_in_each_direction() {
        assert_eq!(
            capture_filter(&targets("192.168.1.21:99,100").unwrap()),
            "ip and (tcp or udp) and ((src host 192.168.1.21 and (src port 99 or src port 100)) or (dst host 192.168.1.21 and (dst port 99 or dst port 100)))"
        );
    }

    #[test]
    fn directions_protocol_and_binary() {
        let peer = target("192.168.1.21:99").unwrap();
        for incoming in [true, false] {
            for tcp in [true, false] {
                let raw = fixture(incoming, tcp);
                let f = &parse(&raw, &[peer]).unwrap()[0];
                assert_eq!(f["hex"], "007fff");
                assert_eq!(f["direction"], if incoming { "in" } else { "out" });
                assert_eq!(f["protocol"], if tcp { "TCP" } else { "UDP" });
                if tcp {
                    assert_eq!(f["seq"], 14);
                }
                assert!(parse(&raw[..raw.len() - 1], &[peer]).is_err());
                assert!(parse(&raw, &targets("192.168.1.22:99").unwrap()).is_err());
            }
        }
        assert!(
            parse(
                &fixture(true, true),
                &targets("192.168.1.21:88,99").unwrap()
            )
            .is_ok()
        );
        assert!(targets("192.168.1.21:99,0").is_err());
        assert!(target("8.8.8.8:53").is_err());
        assert!(target("192.168.1.21:0").is_err());
    }
}
