//! Indexed LCS2 electrical port reads. Each getter reports errors separately.
use super::success;
use libloading::os::windows::Library;

type Read = unsafe extern "system" fn(u32) -> u32;

/// The library must implement the x64 LCS2 ABI for initialized card zero.
unsafe fn bind_word<'a>(
    lib: &'a Library,
    name: &'static str,
) -> Result<impl Fn() -> Result<u32, String> + 'a, String> {
    let missing = |e| format!("Incompatible LCS2 SDK: {e}");
    unsafe {
        let get = lib.get::<Read>(name.as_bytes()).map_err(missing)?;
        let last_error = lib.get::<Read>(b"n_get_last_error\0").map_err(missing)?;
        Ok(move || {
            let word = get(0);
            success(name, last_error(0))?;
            Ok(word)
        })
    }
}

pub(in crate::bsl) unsafe fn bind_inputs(
    lib: &Library,
) -> Result<impl Fn() -> Result<u32, String> + '_, String> {
    unsafe { bind_word(lib, "n_read_io_port") }
}

pub(in crate::bsl) unsafe fn bind_outputs(
    lib: &Library,
) -> Result<impl Fn() -> Result<u32, String> + '_, String> {
    unsafe { bind_word(lib, "n_get_io_status") }
}

pub(in crate::bsl) unsafe fn bind_mark_count(
    lib: &Library,
) -> Result<impl Fn() -> Result<u32, String> + '_, String> {
    unsafe { bind_word(lib, "n_get_mark_count") }
}
