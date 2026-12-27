//! The stream and its driver resources stay on one capture thread. Nothing is
//! written to the still-frame cache. Stop as soon as the consumer goes away.
use super::*;
use image::RgbImage;

pub fn stream_frames(
    device: &CameraDeviceInfo,
    network_url: Option<&str>,
    resolution: Option<(u32, u32)>,
    mut consume: impl FnMut(RgbImage, bool) -> Result<bool, String>,
) -> Result<(), String> {
    match device.backend_kind {
        CameraBackendKind::MockSnapshot => {
            let image = image::DynamicImage::ImageRgba8(draw_mock_frame(device)).into_rgb8();
            while consume(image.clone(), false)? {}
            Ok(())
        }
        CameraBackendKind::NetworkHttp => {
            let url = network_url.ok_or("No configured camera URL")?;
            if network_camera_id(url)? != device.camera_id {
                return Err("Camera URL changed".into());
            }
            network_source::stream(url, consume)
        }
        CameraBackendKind::Native => {
            #[cfg(target_os = "macos")]
            {
                let mut stream = macos::Stream::open(device, resolution, false)?;
                while consume(stream.read_live()?, true)? {}
                Ok(())
            }
            #[cfg(not(target_os = "macos"))]
            {
                #[cfg(windows)]
                let _lease = claim_camera_stream()?;
                let info = native_camera_info_for_id(&device.camera_id, false)?;
                let backend = nokhwa::native_api_backend().ok_or("Camera backend unavailable")?;
                let camera = native_capture_resolution_plan(resolution)
                    .into_iter()
                    .find_map(|mode| {
                        let format = mode.map_or(
                            RequestedFormatType::AbsoluteHighestResolution,
                            |(w, h)| {
                                RequestedFormatType::HighestResolution(
                                    nokhwa::utils::Resolution::new(w, h),
                                )
                            },
                        );
                        Camera::with_backend(
                            info.index().clone(),
                            RequestedFormat::new::<RgbFormat>(format),
                            backend,
                        )
                        .ok()
                    })
                    .ok_or("Cannot open selected camera")?;
                #[cfg(target_os = "linux")]
                {
                    linux_stream(camera, |buffer| {
                        consume(
                            buffer
                                .decode_image::<RgbFormat>()
                                .map_err(|e| e.to_string())?,
                            true,
                        )
                    })
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let mut camera = camera;
                    camera.open_stream().map_err(|e| e.to_string())?;
                    loop {
                        let frame = camera.frame().map_err(|e| e.to_string())?;
                        if !consume(
                            frame
                                .decode_image::<RgbFormat>()
                                .map_err(|e| e.to_string())?,
                            true,
                        )? {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
}
