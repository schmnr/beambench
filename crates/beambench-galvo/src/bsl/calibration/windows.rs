//! Bind the G3's verified static correction file to card zero.
use super::GridCorrection;
use crate::bsl::sdk::success;
use libloading::os::windows::Library;

/// # Safety
/// The library must implement the LCS2 Windows x64 ABI. The closure may only
/// run with exclusive access to initialized, acquired card zero.
#[expect(
    clippy::type_complexity,
    reason = "The bound callbacks retain the lifetime of the loaded SDK."
)]
pub(in crate::bsl) unsafe fn prepare_grid<'a>(
    lib: &'a Library,
    grid: &GridCorrection,
) -> Result<impl Fn(&dyn Fn() -> Result<(), String>) -> Result<(), String> + use<'a>, String> {
    type Scan = unsafe extern "system" fn(u32, f64, bool, bool, bool, f64, f64, f64) -> u32;
    type Load = unsafe extern "system" fn(u32, *const std::ffi::c_char, i32) -> u32;
    type Select = unsafe extern "system" fn(u32, bool, bool) -> u32;
    let missing = |e: libloading::Error| format!("Incompatible LCS2 SDK: {e}");
    unsafe {
        let scan = lib
            .get::<Scan>(b"n_set_scanahead_params\0")
            .map_err(missing)?;
        let load = lib
            .get::<Load>(b"n_load_correction_file\0")
            .map_err(missing)?;
        let select = lib
            .get::<Select>(b"n_select_cor_table\0")
            .map_err(missing)?;
        let (file, path) = grid.sdk_file()?;
        let s = grid.scanner;
        Ok(move |check: &dyn Fn() -> Result<(), String>| {
            let _keep_file = &file;
            check()?;
            success(
                "n_load_correction_file",
                load(0, path.as_ptr(), GridCorrection::SDK_FILE_TYPE),
            )?;
            // The static reader sets scanner defaults. Apply this source's geometry afterward.
            check()?;
            success(
                "n_set_scanahead_params",
                scan(
                    0,
                    s.galvo_size_mm,
                    s.swap_xy,
                    s.reverse_x,
                    s.reverse_y,
                    s.rotation_deg,
                    s.offset_x_mm,
                    s.offset_y_mm,
                ),
            )?;
            check()?;
            success("n_select_cor_table", select(0, true, false))
        })
    }
}
