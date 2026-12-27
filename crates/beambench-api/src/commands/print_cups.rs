//! Optional system print service. Loading on demand keeps systems without
//! CUPS able to run the host. No command-line printing utilities are needed.
use super::Paper;
use libloading::Library;
use std::{
    ffi::{CStr, CString, c_char, c_int},
    io::Write,
    ptr,
    sync::OnceLock,
};

#[repr(C)]
struct OptionPair {
    name: *const c_char,
    value: *const c_char,
}
#[repr(C)]
struct Destination {
    name: *const c_char,
    instance: *const c_char,
    is_default: c_int,
    count: c_int,
    options: *mut OptionPair,
}
fn cups() -> Result<&'static Library, String> {
    static LIB: OnceLock<Result<Library, String>> = OnceLock::new();
    LIB.get_or_init(|| {
        let path = if cfg!(target_os = "macos") {
            "/usr/lib/libcups.2.dylib"
        } else {
            "libcups.so.2"
        };
        // SAFETY: Only load the system CUPS client and keep it alive for all calls.
        unsafe { Library::new(path) }.map_err(|e| format!("System print service unavailable: {e}"))
    })
    .as_ref()
    .map_err(Clone::clone)
}

pub(super) fn list() -> Result<Vec<String>, String> {
    type Get = unsafe extern "C" fn(*mut *mut Destination) -> c_int;
    type Free = unsafe extern "C" fn(c_int, *mut Destination);
    let lib = cups()?;
    // SAFETY: CUPS owns the array and its strings until cupsFreeDests.
    unsafe {
        let get = lib
            .get::<Get>(b"cupsGetDests\0")
            .map_err(|e| e.to_string())?;
        let free = lib
            .get::<Free>(b"cupsFreeDests\0")
            .map_err(|e| e.to_string())?;
        let mut dests = ptr::null_mut();
        let count = get(&mut dests);
        if count <= 0 || dests.is_null() {
            return Ok(Vec::new());
        }
        let names = std::slice::from_raw_parts(dests, count as usize)
            .iter()
            .filter(|d| d.instance.is_null() && !d.name.is_null())
            .map(|d| CStr::from_ptr(d.name).to_string_lossy().into_owned())
            .collect();
        free(count, dests);
        Ok(names)
    }
}

pub(super) fn submit(p: Paper<'_>, bytes: &[u8]) -> Result<i32, String> {
    type Print = unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        *const c_char,
        c_int,
        *mut OptionPair,
    ) -> c_int;
    let lib = cups()?;
    let mut file = tempfile::Builder::new()
        .suffix(if p.vector { ".pdf" } else { ".png" })
        .tempfile()
        .map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    let file_path =
        CString::new(file.path().as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    let name = CString::new(p.printer).map_err(|e| e.to_string())?;
    let copies = p.copies.to_string();
    let mut values = vec![
        ("copies", copies.as_str()),
        ("print-scaling", if p.actual { "none" } else { "fit" }),
    ];
    if p.actual && !p.vector {
        values.push(("ppi", "300"))
    }
    if !p.size.is_empty() {
        values.push(("media", p.size))
    }
    if !p.tray.is_empty() {
        values.push(("InputSlot", p.tray))
    }
    if let Some(horizontal) = p.landscape {
        values.push(("orientation-requested", if horizontal { "4" } else { "3" }))
    }
    let strings = values
        .into_iter()
        .map(|(key, value)| Ok((CString::new(key)?, CString::new(value)?)))
        .collect::<Result<Vec<_>, std::ffi::NulError>>()
        .map_err(|e| e.to_string())?;
    let mut options: Vec<_> = strings
        .iter()
        .map(|(key, value)| OptionPair {
            name: key.as_ptr(),
            value: value.as_ptr(),
        })
        .collect();
    // SAFETY: The paths, document and option strings live through this synchronous call.
    let job = unsafe {
        let print = lib
            .get::<Print>(b"cupsPrintFile\0")
            .map_err(|e| e.to_string())?;
        print(
            name.as_ptr(),
            file_path.as_ptr(),
            c"Beam Bench".as_ptr(),
            options.len() as c_int,
            options.as_mut_ptr(),
        )
    };
    if job <= 0 {
        return Err("The system print service declined the job".into());
    }
    Ok(job)
}
