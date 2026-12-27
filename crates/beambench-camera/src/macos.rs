//! Native frames for the lightweight server. Use the same persistent device
//! identifiers as camera discovery, including duplicate USB camera suffixes.
use super::*;
use std::ffi::{CStr, CString, c_char, c_void};

unsafe extern "C" {
    fn bb_camera_open(
        id: *const c_char,
        width: u32,
        height: u32,
        strict: bool,
        error: *mut *const c_char,
    ) -> *mut c_void;
    fn bb_camera_read(handle: *mut c_void, width: *mut u32, height: *mut u32) -> *const u8;
    fn bb_camera_close(handle: *mut c_void);
}

pub(super) fn unique_id(data: &serde_json::Value, device: &CameraDeviceInfo) -> Option<String> {
    let devices = parse_macos_system_profiler_cameras(data)?;
    let mut records = data["SPCameraDataType"]
        .as_array()?
        .iter()
        .filter(|v| v["_name"].as_str().is_some_and(|s| !s.trim().is_empty()));
    let i = devices
        .iter()
        .position(|d| d.camera_id == device.camera_id && d.display_name == device.display_name)?;
    records.nth(i)?["spcamera_unique-id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub struct Stream {
    handle: std::ptr::NonNull<c_void>,
    _lease: std::sync::MutexGuard<'static, ()>,
    focus: bool,
}
impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: Each successful open transfers one retained session to us.
        unsafe { bb_camera_close(self.handle.as_ptr()) }
    }
}
impl Stream {
    pub(super) fn open(
        camera: &CameraDeviceInfo,
        preferred: Option<(u32, u32)>,
        focus: bool,
    ) -> Result<Self, String> {
        let lease = claim_camera_stream()?;
        let id = query_macos_camera_data()
            .and_then(|data| unique_id(&data, camera))
            .ok_or("Could not identify the selected camera. Refresh camera devices.")?;
        let id = CString::new(id).map_err(|e| e.to_string())?;
        let (width, height) = preferred.unwrap_or_default();
        let mut error = std::ptr::null();
        // SAFETY: id remains alive through open. Error strings are static literals.
        let handle = unsafe { bb_camera_open(id.as_ptr(), width, height, focus, &mut error) };
        let handle = std::ptr::NonNull::new(handle).ok_or_else(|| {
            if error.is_null() {
                "Cannot open camera".into()
            } else {
                // SAFETY: Non-null errors are NUL-terminated literals in capture.m.
                unsafe { CStr::from_ptr(error) }
                    .to_string_lossy()
                    .into_owned()
            }
        })?;
        Ok(Self {
            handle,
            focus,
            _lease: lease,
        })
    }
    pub fn focus(id: &str) -> Result<Self, String> {
        let devices = query_macos_native_devices().ok_or("Cannot refresh the camera list")?;
        let camera =
            match_camera_device(id, None, true, &devices).ok_or("Factory camera unavailable")?;
        if camera.backend_kind != CameraBackendKind::Native
            || camera.display_name != BSL_FOCUS_CAMERA
        {
            return Err("Select the laser's factory camera to autofocus.".into());
        }
        Self::open(camera, Some(BSL_FOCUS_SIZE), true)
    }
    pub fn read(&mut self) -> Result<image::RgbImage, String> {
        // Wait for the same six fresh exposures as the window focus bridge.
        self.read_frames(if self.focus { 6 } else { 2 })
    }
    pub(super) fn read_live(&mut self) -> Result<image::RgbImage, String> {
        self.read_frames(1)
    }
    fn read_frames(&mut self, count: usize) -> Result<image::RgbImage, String> {
        let (mut width, mut height) = (0, 0);
        for n in (0..count).rev() {
            // SAFETY: We own the stream and provide two valid output pointers.
            let pixels = unsafe { bb_camera_read(self.handle.as_ptr(), &mut width, &mut height) };
            if pixels.is_null() {
                return Err("Camera frame timed out".into());
            }
            if self.focus && (width, height) != BSL_FOCUS_SIZE {
                return Err("Camera did not provide the calibrated sensor mode".into());
            }
            if n != 0 {
                continue;
            }
            let size = (width as usize) * (height as usize) * 4;
            // SAFETY: capture.m returns a tightly packed BGRA buffer with
            // width * height pixels, valid until the next read or close.
            let data = unsafe { std::slice::from_raw_parts(pixels, size) };
            let mut rgb = Vec::with_capacity(size / 4 * 3);
            for p in data.as_chunks::<4>().0 {
                rgb.extend_from_slice(&[p[2], p[1], p[0]])
            }
            return image::RgbImage::from_raw(width, height, rgb)
                .ok_or_else(|| "Invalid camera frame".into());
        }
        Err("Camera returned no frames".into())
    }
}
pub(super) fn snapshot(
    camera: &CameraDeviceInfo,
    resolution: Option<(u32, u32)>,
) -> Result<image::RgbImage, String> {
    Stream::open(camera, resolution, false)?.read()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choose_exact_device_even_with_duplicate_names() {
        let data = serde_json::json!({"SPCameraDataType":[{"_name":""},{"_name":"USB","spcamera_unique-id":"0x1422200c45636d"},{"_name":"USB","spcamera_unique-id":"0x11422200c45636d"}]});
        let mut list = parse_macos_system_profiler_cameras(&data).unwrap();
        assert_eq!(
            unique_id(&data, &list[1]).as_deref(),
            Some("0x11422200c45636d")
        );
        list[1].display_name = "Another".into();
        assert_eq!(unique_id(&data, &list[1]), None);
    }
}
