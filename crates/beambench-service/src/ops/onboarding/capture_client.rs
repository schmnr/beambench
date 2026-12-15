//! Unprivileged client of the optional, demand-start BeamBench Capture service.
use super::{FINISH, LIMIT};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use std::{ptr, thread};
use uuid::Uuid;
use windows_sys::Win32::System::{Pipes::*, Services::*};

struct Service(SC_HANDLE);
impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: each Service owns one SCM handle.
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn service() -> Result<Option<Service>, String> {
    // SAFETY: local SCM and a fixed NUL-terminated service name, no user paths.
    unsafe {
        let manager = Service(OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT));
        if manager.0.is_null() {
            return Err("Cannot query Windows services.".into());
        }
        let h = OpenServiceW(
            manager.0,
            wide("BeamBenchCapture").as_ptr(),
            SERVICE_START | SERVICE_QUERY_STATUS,
        );
        if !h.is_null() {
            return Ok(Some(Service(h)));
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(1060) {
            return Ok(None);
        }
    }
    Err("The capture service is installed for a different account or is unavailable.".into())
}
fn pid(s: &Service) -> Result<u32, String> {
    // SAFETY: use the exact buffer size for SC_STATUS_PROCESS_INFO.
    unsafe {
        let mut v: SERVICE_STATUS_PROCESS = std::mem::zeroed();
        let mut used = 0;
        if QueryServiceStatusEx(
            s.0,
            SC_STATUS_PROCESS_INFO,
            (&mut v as *mut SERVICE_STATUS_PROCESS).cast(),
            std::mem::size_of_val(&v) as u32,
            &mut used,
        ) == 0
        {
            return Err("Service status unavailable.".into());
        }
        Ok(v.dwProcessId)
    }
}
pub(super) fn collect(
    bus: u16,
    addr: u16,
    seconds: u64,
    mut progress: impl FnMut(usize, usize, usize),
) -> Result<Option<Vec<u8>>, String> {
    // Only the protected enrollment copy can use this service. Normal desktop
    // installations retain the per-recording Windows approval path.
    if !std::env::current_exe().is_ok_and(|path| {
        path.to_string_lossy()
            .eq_ignore_ascii_case(r"C:\Program Files\BeamBench Capture\BeamBench-Discovery.exe")
    }) {
        return Ok(None);
    }
    let Some(s) = service()? else { return Ok(None) };
    let nonce = Uuid::new_v4().simple().to_string();
    let args = [
        wide(&nonce),
        wide(&bus.to_string()),
        wide(&addr.to_string()),
        wide(&seconds.to_string()),
    ];
    let ptrs: Vec<_> = args.iter().map(|s| s.as_ptr()).collect();
    // SAFETY: all four strings live until StartServiceW returns.
    if unsafe { StartServiceW(s.0, ptrs.len() as u32, ptrs.as_ptr()) } == 0 {
        return Err(
            "Capture service busy or disabled. Wait until the previous session ends.".into(),
        );
    }
    let start = Instant::now();
    let mut pipe = loop {
        if start.elapsed() > Duration::from_secs(10) {
            return Err("Capture service did not open a session.".into());
        }
        // SecurityIdentification prevents a spoofed endpoint from impersonating the caller.
        match OpenOptions::new()
            .read(true)
            .write(true)
            .access_mode(0x00100003) // Synchronize, read and write data only.
            .security_qos_flags(0x10000)
            .open(format!(r"\\.\pipe\BeamBenchCapture-{nonce}"))
        {
            Ok(p) => break p,
            Err(_) => thread::sleep(Duration::from_millis(60)),
        }
    };
    let mut actual = 0u32;
    // SAFETY: the pipe remains open, and actual is a valid ULONG output.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut actual) } == 0
        || actual == 0
        || actual != pid(&s)?
    {
        return Err("Capture service identity mismatch.".into());
    }
    let mut stopping = false;
    let mut data = Vec::new();
    let mut expected = None;
    let broken = "Capture service disconnected.";
    loop {
        if start.elapsed() > Duration::from_secs(seconds + 45) {
            return Err("Capture session timed out.".into());
        }
        if !stopping && FINISH.load(Ordering::Acquire) {
            pipe.write_all(&[1]).map_err(|_| broken)?;
            stopping = true;
        }
        let mut available = 0u32;
        // SAFETY: request only the byte count. No memory is read from null buffers.
        if unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut available,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(broken.into());
        }
        if let Some(size) = expected {
            let n = usize::min(available as usize, size - data.len());
            if n > 0 {
                let begin = data.len();
                data.resize(begin + n, 0);
                pipe.read_exact(&mut data[begin..]).map_err(|_| broken)?;
                if data.len() == size {
                    return Ok(Some(data));
                }
                continue;
            }
        } else if available >= 16 {
            let mut buf = [0u8; 16];
            pipe.read_exact(&mut buf).map_err(|_| broken)?;
            let v = |n: usize| u32::from_le_bytes(buf[n..n + 4].try_into().unwrap()) as usize;
            match v(0) {
                1 => progress(v(4), v(8), v(12)),
                2 if (25..=LIMIT).contains(&v(12)) => expected = Some(v(12)),
                3 => {
                    return Err(format!(
                        "USB capture declined ({}). Check the installed wizard, device and USBPcap.",
                        v(4)
                    ));
                }
                _ => return Err("Invalid capture service response.".into()),
            }
            continue;
        }
        thread::sleep(Duration::from_millis(30));
    }
}
