//! The enrolled copy runs only the existing capture client, as the same user.
//! The SYSTEM service still accepts only the protected, hash-pinned executable.
use super::{FINISH, LIMIT, capture_client, command};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    os::windows::io::AsRawHandle,
    path::Path,
    process::Stdio,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::{
        Pipes::GetNamedPipeServerProcessId,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};

const CLIENT: &str = r"C:\Program Files\BeamBench Capture\BeamBench-Discovery.exe";
const ERROR: &str =
    "Laser Discovery is unavailable. Check the enrolled device and BeamBench version.";
fn digest(path: &Path) -> Option<[u8; 32]> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut hash = Sha256::new();
    std::io::copy(&mut f, &mut hash).ok()?;
    Some(hash.finalize().into())
}
fn same_build(app: &Path, client: &Path) -> bool {
    app.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("beambench-tauri.exe"))
        && digest(app).is_some_and(|hash| Some(hash) == digest(client))
}
fn recipient() -> Option<std::path::PathBuf> {
    let mut pid = 0;
    let mut buf = [0u16; 4096];
    let mut len = buf.len() as u32;
    // SAFETY: stdout remains open, the process query uses a bounded UTF-16 buffer.
    unsafe {
        if GetNamedPipeServerProcessId(std::io::stdout().as_raw_handle(), &mut pid) == 0
            || pid == 0
            || pid == std::process::id()
        {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
    }
    let path = String::from_utf16(&buf[..len as usize]).ok()?;
    if path.starts_with('\\') {
        return None;
    }
    Some(path.into())
}
fn send(values: [u32; 4]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for n in values {
        out.write_all(&n.to_le_bytes())?;
    }
    out.flush()
}
pub fn run() -> bool {
    let Some(app) = recipient() else { return false };
    if !std::env::current_exe()
        .is_ok_and(|p| p.to_string_lossy().eq_ignore_ascii_case(CLIENT) && same_build(&app, &p))
    {
        return false;
    }
    let args: Vec<_> = std::env::args().skip(2).map(|s| s.parse::<u16>()).collect();
    let [Ok(bus), Ok(address), Ok(seconds)] = args.as_slice() else {
        return false;
    };
    if !(1..=127).contains(address) || !((1..=30).contains(seconds) || *seconds == 120) {
        return false;
    }
    std::thread::spawn(|| {
        let _ = std::io::stdin().read_exact(&mut [0]);
        FINISH.store(true, Ordering::Release);
    });
    let result = capture_client::collect(*bus, *address, (*seconds).into(), |a, b, c| {
        if send([1, a as u32, b as u32, c as u32]).is_err() {
            FINISH.store(true, Ordering::Release);
        }
    });
    let Ok(Some(data)) = result else { return false };
    send([2, 0, 0, data.len() as u32]).is_ok() && std::io::stdout().write_all(&data).is_ok()
}
fn read_stream(
    mut input: impl Read,
    mut progress: impl FnMut(usize, usize, usize),
) -> std::io::Result<Vec<u8>> {
    loop {
        let mut header = [0u8; 16];
        input.read_exact(&mut header)?;
        let at = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap()) as usize;
        match at(0) {
            1 => progress(at(4), at(8), at(12)),
            2 if (25..=LIMIT).contains(&at(12)) => {
                let mut bytes = vec![0; at(12)];
                input.read_exact(&mut bytes)?;
                return Ok(bytes);
            }
            _ => return Err(std::io::ErrorKind::InvalidData.into()),
        }
    }
}
pub(super) fn collect(
    bus: u16,
    addr: u16,
    seconds: u64,
    mut progress: impl FnMut(usize, usize, usize),
) -> Result<Option<Vec<u8>>, String> {
    let app = std::env::current_exe().map_err(|_| ERROR)?;
    let client = Path::new(CLIENT);
    if app.to_string_lossy().eq_ignore_ascii_case(CLIENT) {
        return capture_client::collect(bus, addr, seconds, progress);
    }
    if !client.is_file() || !same_build(&app, client) {
        return Ok(None);
    }
    let mut child = command(CLIENT)
        .arg("--discovery-session")
        .args([bus.to_string(), addr.to_string(), seconds.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ERROR)?;
    let mut stop = child.stdin.take();
    let input = child.stdout.take().ok_or(ERROR)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        read_stream(input, |a, b, c| {
            let _ = tx.send((a, b, c));
        })
    });
    let start = Instant::now();
    let success = loop {
        for (a, b, c) in rx.try_iter() {
            progress(a, b, c);
        }
        if FINISH.load(Ordering::Acquire) {
            drop(stop.take());
        }
        if start.elapsed() > Duration::from_secs(seconds + 60) {
            break false;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(_) => break false,
        }
    };
    if !success {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ERROR.into());
    }
    let data = reader.join().map_err(|_| ERROR)?.map_err(|_| ERROR)?;
    Ok(Some(data))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_relay() {
        let mut stream = Vec::new();
        for n in [1u32, 2, 3, 44, 2, 0, 0, 25] {
            stream.extend(n.to_le_bytes())
        }
        assert!(read_stream(stream.as_slice(), |_, _, _| {}).is_err());
        stream.extend([7; 25]);
        let mut seen = false;
        assert_eq!(
            read_stream(stream.as_slice(), |a, b, c| {
                seen = (a, b, c) == (2, 3, 44)
            })
            .unwrap(),
            vec![7; 25]
        );
        assert!(seen);
        stream[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_stream(stream.as_slice(), |_, _, _| {}).is_err());
        assert!(!same_build(Path::new("other.exe"), Path::new(CLIENT)));
    }
    #[test]
    fn verify_pipe_owner() {
        if std::env::var_os("BB_TEST_RECIPIENT").is_some() {
            let parent = recipient().unwrap();
            assert_eq!(digest(&parent), digest(&std::env::current_exe().unwrap()));
            return;
        }
        let test = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("discovery_bridge::tests::verify_pipe_owner")
            .arg("--nocapture")
            .env("BB_TEST_RECIPIENT", "yes")
            .output()
            .unwrap();
        assert!(test.status.success(), "{test:?}");
    }
}
