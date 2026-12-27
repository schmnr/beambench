use super::super::Integrations;
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use beambench_service::ops::camera::{CameraCaptureAgentInput, capture_camera_agent};

#[derive(Default)]
pub struct State {
    watching: bool,
}

fn thumbnail(path: &str, exposure: f64, shadows: f64) -> Result<String, String> {
    let mut frame = image::open(path)
        .map_err(|e| e.to_string())?
        .thumbnail(960, 720)
        .to_rgb8();
    let mut lookup = [0u8; 256];
    for (i, l) in lookup.iter_mut().enumerate() {
        *l = ((i as f64 / 255.).powf(1. / (1. + 2.5 * shadows)) * 2f64.powf(2. * exposure) * 255.)
            .round() as u8;
    }
    for byte in frame.as_mut() {
        *byte = lookup[*byte as usize]
    }
    let mut data = std::io::Cursor::new(vec![]);
    frame
        .write_to(&mut data, image::ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    Ok(STANDARD.encode(data.into_inner()))
}
/// Only capture on an authorized poll. A forgotten watch cannot keep
/// collecting images once its client goes away.
pub fn run(
    svc: Arc<ServiceContext>,
    services: &Integrations,
    watch: Option<bool>,
    exposure: Option<f64>,
    shadows: Option<f64>,
) -> Result<Value, String> {
    let mut state = services.session.camera.lock().map_err(|e| e.to_string())?;
    let (exposure, shadows) = settings::storage(|data| {
        let old = &data["values"]["tone"];
        let e = exposure
            .or_else(|| old["exposure"].as_f64())
            .unwrap_or_default()
            .clamp(-1., 1.);
        let s = shadows
            .or_else(|| old["shadows"].as_f64())
            .unwrap_or_default()
            .clamp(0., 1.);
        if exposure.is_some() || shadows.is_some() {
            settings::save(data, "tone", json!({"exposure":e,"shadows":s}))
        }
        Ok((e, s))
    })?;
    let watching = watch.unwrap_or(state.watching);
    let mut result = json!({"tone":{"exposure":exposure,"shadows":shadows},"live":{"watching":watching,"mode":"poll"}});
    state.watching = false;
    if watching {
        let captured = tokio::runtime::Handle::current().block_on(capture_camera_agent(
            svc,
            CameraCaptureAgentInput {
                camera_id: None,
                output_path: None,
            },
        ))?;
        let frame = captured.frame.ok_or("Camera did not return a frame")?;
        result["live"]["jpeg_base64"] = json!(thumbnail(&frame.file_path, exposure, shadows)?);
        result["live"]["frame"] = json!(frame);
        state.watching = true;
    }
    Ok(result)
}
